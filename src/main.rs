mod video;

use mc_self_learn::{net::{self, Net}, ppo, rng, task::TASK_NAMES, world::*};
use std::{env, fs, time::Instant};

const MODEL: &str = "runs/model.bin";

fn main() -> std::io::Result<()> {
    let a: Vec<String> = env::args().collect();
    let num = |i: usize, d: u64| a.get(i).map_or(d, |s| s.parse().expect("這裡要填數字"));
    match a.get(1).map(String::as_str) {
        Some("train") => train(num(2, 20), num(3, 1)),
        Some("eval") => eval(num(2, 300)),
        Some("replay") => replay(num(2, 0)),
        _ => {
            println!("train [百萬步=20] [種子=1]  從零開始練（會先備份舊模型），練完產生 runs/replay.html 和 replay.mp4");
            println!("eval [場數=300]            跟亂按的比較");
            println!("replay [世界編號=0]        產生 runs/replay.html 和 replay.mp4");
            Ok(())
        }
    }
}

fn train(millions: u64, seed: u64) -> std::io::Result<()> {
    fs::create_dir_all("runs")?;
    if fs::exists(MODEL)? {
        let mut i = 1;
        while fs::exists(format!("runs/model.{i}.bin"))? { i += 1; }
        fs::rename(MODEL, format!("runs/model.{i}.bin"))?;
        println!("舊模型改名成 runs/model.{i}.bin");
    }
    let threads = std::thread::available_parallelism()?.get();
    let mut net = Net::new(&mut rng::Rng::new(seed));
    println!("參數 {} 個，{threads} 執行緒", net::PARAMS);
    let t = Instant::now();
    let mut csv = String::from("steps,goals,length,seconds\n");
    ppo::train(&mut net, millions * 1_000_000, seed, threads, |s, g, l, n| {
        let sec = t.elapsed().as_secs_f32();
        println!("{:6.2} 百萬步  里程碑 {g:5.2}/{GOALS}  存活 {l:5.0} 秒  {:.0} 步/秒", s as f32 / 1e6, s as f32 / sec);
        csv += &format!("{s},{g:.3},{l:.0},{sec:.0}\n");
        n.save(MODEL).expect("模型存檔失敗");
        fs::write("runs/log.csv", &csv).expect("紀錄存檔失敗");
    });
    replay(0)
}

fn eval(games: u64) -> std::io::Result<()> {
    let net = Net::load(MODEL)?;
    let (r, n) = (ppo::evaluate(None, games, false), ppo::evaluate(Some(&net), games, false));
    println!("{games} 個訓練沒看過的世界\n亂按     練過");
    for g in 0..GOALS { println!("{:5.1}%  {:5.1}%  {}", r.rate[g] * 100.0, n.rate[g] * 100.0, GOAL_NAMES[g]); }
    println!("{:5.2}   {:5.2}   平均里程碑（滿分 {GOALS}）", r.mean, n.mean);
    println!("{:5.0}   {:5.0}   平均活了幾秒（上限 {}）", r.secs, n.secs, MAX_TICKS / 20);
    println!("{:5.1}%  {:5.1}%  活到最後", r.alive * 100.0, n.alive * 100.0);
    let (r, n) = (ppo::evaluate(None, games, true), ppo::evaluate(Some(&net), games, true));
    println!("\n從裝備齊了以後開始玩 1 小時\n亂選     練過");
    println!("{:5.1}%  {:5.1}%  活到最後", r.alive * 100.0, n.alive * 100.0);
    println!("{:5.0}   {:5.0}   蓋好幾塊（平均有 {:.0} 塊可以蓋）", r.built, n.built, n.left);
    println!("{:5.0}   {:5.0}   看過幾個新區塊", r.seen, n.seen);
    println!("{:5.1}   {:5.1}   獎勵一共幾分", r.got, n.got);
    Ok(())
}

fn replay(seed: u64) -> std::io::Result<()> {
    const AIR: u8 = 12;
    let net = Net::load(MODEL)?;
    let start = Sim::new(seed);
    let mut old = start.clone();
    let code = |b: Option<Block>| b.map_or(AIR, |b| b as u8);
    let seen = |w: &World, i: usize| w.age((i % SIZE) as i32, (i / SIZE) as i32).is_some();
    let frame = |s: &Sim, prev: Option<&Sim>, act: i32, task: i32| {
        let w = &s.w;
        // 這一步才看到的柱子，和挖掉、放上去的方塊
        let new: Vec<String> = (0..SIZE * SIZE).filter(|&i| seen(w, i) && !prev.is_some_and(|p| seen(&p.w, i))).map(|i| i.to_string()).collect();
        let dug: Vec<String> = s.changed().iter().filter(|(p, b)| prev.is_none_or(|o| o.changed().get(p) != Some(b)))
            .map(|(p, &b)| format!("[{},{},{},{}]", p.0, p.1, p.2, code(b))).collect();
        let c: Vec<String> = w.cows.iter().map(|c| format!("[{},{}]", c.0, c.1)).collect();
        let m: Vec<String> = w.foes.iter().map(|f| format!("[{},{},{}]", f.x, f.y, f.z)).collect();
        let g: Vec<u8> = w.goals.iter().map(|&g| g as u8).collect();
        format!("[{},{},{},{act},{},{},{:?},{g:?},[{}],[{}],{task},{},[{}],{},[{}]]", w.x, w.y, w.dir, w.hp, w.food, w.inv, c.join(","), new.join(","), w.z, m.join(","), w.clock, dug.join(","))
    };
    let (mut frames, mut deep) = (vec![frame(&old, None, -1, -1)], old.w.z);
    let end = ppo::play(Some(&net), seed, start.clone(), |s, a, t, _| { frames.push(frame(s, Some(&old), a as i32, t as i32)); deep = deep.min(s.w.z); old = s.clone(); }).w;
    // 整塊地的方塊，從最深再下去幾格到樹頂，一層一層排
    let n = SIZE as i32;
    let layer = |z: i32| -> String { (0..n * n).map(|i| format!("{:x}", code(start.block(i % n, i / n, z)))).collect() };
    let low = (deep - 6).max(BEDROCK);
    let high = (64..).find(|&z| layer(z).chars().all(|c| c == 'c')).unwrap();
    let land: String = (low..high).map(layer).collect();
    let data = format!(
        "{{seed:{seed},size:{SIZE},low:{low},land:\"{land}\",actions:{ACTION_NAMES:?},tasks:{TASK_NAMES:?},goals:{GOAL_NAMES:?},items:{ITEM_NAMES:?},frames:[{}]}}",
        frames.join(","));
    fs::write("runs/replay.html", include_str!("replay.html").replace("/*DATA*/null", &data))?;
    println!("runs/replay.html：世界 {seed}，{} 步，最深到高度 {deep}，里程碑 {}/{GOALS}", end.steps, end.goals.iter().filter(|&&g| g).count());
    // 影片做不成不要緊，模型和網頁都已經存好了
    let t = Instant::now();
    match video::make(&net, seed, low, high) {
        Ok(true) => println!("runs/replay.mp4：花了 {:.0} 秒", t.elapsed().as_secs_f32()),
        Ok(false) => println!("沒裝 ffmpeg，不做影片"),
        Err(e) => println!("影片沒做成：{e}"),
    }
    Ok(())
}
