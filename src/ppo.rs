//! PPO：玩一批 → 看哪些動作比預期好 → 讓那些動作更常出現 → 再玩一批。
use crate::life::{ALL, NOW};
use crate::net::{Net, PARAMS};
use crate::rng::Rng;
use crate::task::{self, Near, Obs, TASKS};
use crate::world::{Sim, World, GOALS};
use std::thread;

const ENVS: usize = 128;
const HORIZON: usize = 128;
const EPOCHS: usize = 4;
const BATCH: usize = 2048;
/// 晚一 tick 拿到的獎勵值幾成。裝備齊了以後的事比較慢，要看遠一點
const GAMMA: [f32; 2] = [0.99975, 0.9999];
const LAMBDA: f32 = 0.95;
const CLIP: f32 = 0.2;
const LR: f32 = 5e-4;
const LOG: usize = 5;
/// 訓練的世界從這裡開始編號；評估用小編號，兩邊不會重複
const TRAIN_SEED: u64 = 1 << 32;

/// 選一次任務。keep 是做完之後的獎勵還剩幾成：任務花越多步，後面的獎勵折越多
struct Step { obs: Obs, legal: u16, act: u8, logp: f32, v: f32, r: f32, keep: f32, done: bool, adv: f32, ret: f32 }
struct Env { sim: Sim, rng: Rng, next_seed: u64 }

pub fn sample(p: &[f32; TASKS], legal: u16, rng: &mut Rng) -> usize {
    let mut u = rng.f32();
    let mut last = 0;
    for k in 0..TASKS {
        if legal >> k & 1 == 0 { continue; }
        last = k;
        u -= p[k];
        if u < 0.0 { break; }
    }
    last
}

/// 把一個任務做到完成、做不下去或做滿步數。each 每做一個動作叫一次
pub fn run(s: &mut Sim, t: usize, mut each: impl FnMut(&Sim, usize, f32)) {
    for _ in 0..task::limit(t) {
        let Some((a, last)) = task::next(&s.w, &Near::of(&s.w, t), s.w.legal(), t) else { return };
        let t0 = s.w.ticks;
        let r = s.step(a);
        if t == task::COW { s.w.seek(s.w.ticks - t0); }
        each(s, a, r);
        if last || s.done { return; }
    }
}

/// 看一次現在的狀況：AI 的輸入和可以選的任務
fn see(w: &World, obs: &mut Obs) -> u16 {
    let near = Near::new(w);
    task::observe(w, &near, obs);
    task::legal(w, &near, w.legal())
}

/// 訓練的世界。一半是裝備齊了以後，其中一半什麼都蓋好了；另一半，兩個有一個帶著上一場的東西開始，真的玩常常這樣
fn fresh(seed: u64) -> Sim {
    let s = Sim::new(seed);
    match seed % 4 { 0 => s.packed(), 1 => s, 2 => s.settled(seed, 0), _ => s.settled(seed, ALL) }
}

/// 回傳每次選任務的紀錄，和總共走了幾步
fn rollout(net: &Net, e: &mut Env, ended: &mut Vec<(usize, u32)>) -> (Vec<Step>, u64) {
    let mut s = Vec::with_capacity(HORIZON);
    let mut steps = 0;
    for _ in 0..HORIZON {
        let mut obs = Vec::with_capacity(60);
        let legal = see(&e.sim.w, &mut obs);
        let a = net.forward(&obs, legal);
        let act = sample(&a.p, legal, &mut e.rng);
        let (mut r, mut keep) = (0.0, 1.0);
        let (t0, gamma) = (e.sim.w.ticks, GAMMA[e.sim.w.life.is_some() as usize]);
        run(&mut e.sim, act, |s, _, x| { keep = gamma.powi((s.w.ticks - t0) as i32); r += keep * x; steps += 1; });
        let done = e.sim.done;
        if done {
            // 裝備齊了的那些，里程碑一開始就都有了，不算進去
            if e.sim.w.life.is_none() { ended.push((e.sim.w.goals.iter().filter(|&&g| g).count(), e.sim.w.ticks / 20)); }
            e.sim = fresh(e.next_seed);
            e.next_seed += ENVS as u64;
        }
        s.push(Step { obs, legal, act: act as u8, logp: a.logp[act], v: a.v, r, keep, done, adv: 0.0, ret: 0.0 });
    }
    let mut obs = vec![];
    let legal = see(&e.sim.w, &mut obs);
    let mut next = net.forward(&obs, legal).v;
    let mut adv = 0.0;
    for t in s.iter_mut().rev() {
        let live = if t.done { 0.0 } else { 1.0 };
        adv = t.r + t.keep * next * live - t.v + t.keep * LAMBDA * live * adv;
        t.adv = adv;
        t.ret = adv + t.v;
        next = t.v;
    }
    (s, steps)
}

fn grad(net: &Net, data: &[Step], idx: &[u32], mean: f32, std: f32, ent: f32, n: f32) -> Vec<f32> {
    let mut g = vec![0f32; PARAMS];
    for &i in idx {
        let s = &data[i as usize];
        let a = net.forward(&s.obs, s.legal);
        let act = s.act as usize;
        let adv = (s.adv - mean) / std;
        let ratio = (a.logp[act] - s.logp).exp();
        let clipped = (adv > 0.0 && ratio > 1.0 + CLIP) || (adv < 0.0 && ratio < 1.0 - CLIP);
        let pg = if clipped { 0.0 } else { -adv * ratio };
        let h: f32 = -(0..TASKS).filter(|&k| a.p[k] > 0.0).map(|k| a.p[k] * a.logp[k]).sum::<f32>();
        let mut d = [0f32; TASKS + 1];
        for k in 0..TASKS {
            if a.p[k] <= 0.0 { continue; }
            let hit = if k == act { 1.0 } else { 0.0 };
            d[k] = (pg * (hit - a.p[k]) + ent * a.p[k] * (a.logp[k] + h)) / n;
        }
        d[TASKS] = 0.5 * (a.v - s.ret) / n;
        net.backward(&s.obs, &a, &d, &mut g);
    }
    g
}

/// total：總共要走幾步。每 LOG 輪呼叫一次 report(步數, 平均里程碑, 平均活了幾秒, 網路)。
pub fn train(net: &mut Net, total: u64, seed: u64, threads: usize, mut report: impl FnMut(u64, f32, f32, &Net)) {
    let mut rng = Rng::new(seed);
    let base = TRAIN_SEED * (seed + 1);
    let mut envs: Vec<Env> = (0..ENVS).map(|i| Env {
        sim: fresh(base + i as u64), rng: Rng::new(seed * 1000 + i as u64), next_seed: base + (ENVS + i) as u64,
    }).collect();
    let (mut m, mut v) = (vec![0f32; PARAMS], vec![0f32; PARAMS]);
    let mut t = 0;
    let (mut done, mut u) = (0, 0); // 走了幾步、訓練了幾輪
    let mut recent: Vec<(usize, u32)> = vec![];
    while done < total {
        let left = 1.0 - done as f32 / total as f32;
        let (lr, ent) = (LR * left.max(0.05), 0.003 + 0.007 * left);
        let n: &Net = net;
        let parts: Vec<_> = thread::scope(|s| {
            let hs: Vec<_> = envs.chunks_mut(ENVS.div_ceil(threads)).map(|es| s.spawn(move || {
                let mut ended = vec![];
                let mut steps = 0;
                let d: Vec<Step> = es.iter_mut().flat_map(|e| { let (d, k) = rollout(n, e, &mut ended); steps += k; d }).collect();
                (d, ended, steps)
            })).collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let mut data = vec![];
        for (d, e, k) in parts { data.extend(d); recent.extend(e); done += k; }
        let cnt = data.len() as f32;
        let mean = data.iter().map(|s| s.adv).sum::<f32>() / cnt;
        let std = (data.iter().map(|s| (s.adv - mean).powi(2)).sum::<f32>() / cnt).sqrt() + 1e-6;
        let mut idx: Vec<u32> = (0..data.len() as u32).collect();
        for _ in 0..EPOCHS {
            for i in (1..idx.len()).rev() { idx.swap(i, rng.below(i + 1)); }
            for b in idx.chunks(BATCH) {
                let (n, data): (&Net, &[Step]) = (net, &data);
                let gs: Vec<Vec<f32>> = thread::scope(|s| {
                    let hs: Vec<_> = b.chunks(b.len().div_ceil(threads))
                        .map(|c| s.spawn(move || grad(n, data, c, mean, std, ent, b.len() as f32))).collect();
                    hs.into_iter().map(|h| h.join().unwrap()).collect()
                });
                let mut gs = gs.into_iter();
                let mut g = gs.next().unwrap();
                for o in gs { for (a, b) in g.iter_mut().zip(&o) { *a += b; } }
                let norm = g.iter().map(|x| x * x).sum::<f32>().sqrt();
                let scale = (0.5 / (norm + 1e-6)).min(1.0);
                t += 1;
                let (c1, c2) = (1.0 - 0.9f32.powi(t), 1.0 - 0.999f32.powi(t));
                for i in 0..PARAMS {
                    let gi = g[i] * scale;
                    m[i] += 0.1 * (gi - m[i]);
                    v[i] += 0.001 * (gi * gi - v[i]);
                    net.w[i] -= lr * (m[i] / c1) / ((v[i] / c2).sqrt() + 1e-5);
                }
            }
        }
        u += 1;
        if u % LOG == 0 || done >= total {
            let k = recent.len().max(1) as f32;
            let g = recent.iter().map(|r| r.0 as f32).sum::<f32>() / k;
            let l = recent.iter().map(|r| r.1 as f32).sum::<f32>() / k;
            report(done, g, l, net);
            recent.clear();
        }
    }
}

/// 後面四個是裝備齊了以後才有的：蓋好幾塊、本來有幾塊可以蓋、看過幾個新區塊、獎勵一共幾分
pub struct Score { pub rate: [f32; GOALS], pub mean: f32, pub secs: f32, pub alive: f32, pub built: f32, pub left: f32, pub seen: f32, pub got: f32 }

/// 在訓練沒看過的世界（編號 0 開始）測試。net 給 None 就是亂選任務。later 是從裝備齊了以後開始
pub fn evaluate(net: Option<&Net>, games: u64, later: bool) -> Score {
    let mut s = Score { rate: [0.0; GOALS], mean: 0.0, secs: 0.0, alive: 0.0, built: 0.0, left: 0.0, seen: 0.0, got: 0.0 };
    let start = |seed: u64| { let s = Sim::new(seed); if later { s.settled(seed, NOW) } else { s } };
    let threads = thread::available_parallelism().map_or(1, |n| n.get()) as u64;
    let ends: Vec<(Sim, f32)> = thread::scope(|s| {
        let hs: Vec<_> = (0..threads).map(|k| s.spawn(move || (k..games).step_by(threads as usize).map(|seed| { let mut got = 0.0; (play(net, seed, start(seed), |_, _, _, r| got += r), got) }).collect::<Vec<_>>())).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    for (Sim { w, yard, .. }, got) in ends {
        let n = games as f32;
        for g in 0..GOALS { if w.goals[g] { s.rate[g] += 1.0 / n; s.mean += 1.0 / n; } }
        s.secs += w.ticks as f32 / 20.0 / n;
        if w.hp > 0 { s.alive += 1.0 / n; }
        s.got += got / n;
        if let Some(y) = yard { s.built += y.built as f32 / n; s.left += (y.built + y.left_blocks()) as f32 / n; s.seen += y.seen as f32 / n; }
    }
    s
}

/// 從 s 開始玩一場，seed 決定怎麼選。each 每做一個動作叫一次，拿到（做完的樣子, 動作, 任務, 獎勵）
pub fn play(net: Option<&Net>, seed: u64, mut s: Sim, mut each: impl FnMut(&Sim, usize, usize, f32)) -> Sim {
    let mut rng = Rng::new(seed ^ 0xABCD);
    let mut o = vec![];
    while !s.done {
        let legal = see(&s.w, &mut o);
        let p = match net {
            Some(n) => n.forward(&o, legal).p,
            None => [1.0 / legal.count_ones() as f32; TASKS],
        };
        let t = sample(&p, legal, &mut rng);
        run(&mut s, t, |s, a, r| each(s, a, t, r));
    }
    s
}
