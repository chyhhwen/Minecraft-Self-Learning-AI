//! 神經網路：兩層隱藏層，輸出「每個任務的分數」和「這個局面值多少」。
use crate::rng::Rng;
use crate::task::{Obs, INPUTS, TASKS};
use std::io::{Error, ErrorKind, Read, Write};

pub const H: usize = 192;
const W1: usize = 0;
const B1: usize = W1 + INPUTS * H;
const W2: usize = B1 + H;
const B2: usize = W2 + H * H;
const W3: usize = B2 + H;
const OUT: usize = TASKS + 1;
const B3: usize = W3 + OUT * H;
pub const PARAMS: usize = B3 + OUT;

fn axpy(y: &mut [f32], a: f32, x: &[f32]) { for (y, x) in y.iter_mut().zip(x) { *y += a * x; } }
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 16];
    for (a, b) in a.chunks_exact(16).zip(b.chunks_exact(16)) {
        for i in 0..16 { s[i] += a[i] * b[i]; }
    }
    s.iter().sum() // H 是 16 的倍數，不會漏
}

pub struct Act { h1: [f32; H], h2: [f32; H], pub p: [f32; TASKS], pub logp: [f32; TASKS], pub v: f32 }

#[derive(Clone)]
pub struct Net { pub w: Vec<f32> }

impl Net {
    pub fn new(rng: &mut Rng) -> Self {
        let mut w = vec![0.0; PARAMS];
        for x in &mut w[W1..B1] { *x = rng.normal() * 0.1; }
        for x in &mut w[W2..B2] { *x = rng.normal() * (2.0 / H as f32).sqrt(); }
        for x in &mut w[W3..W3 + TASKS * H] { *x = rng.normal() * 0.001; }
        for x in &mut w[W3 + TASKS * H..B3] { *x = rng.normal() * 0.05; }
        Net { w }
    }

    pub fn forward(&self, o: &Obs, legal: u16) -> Act {
        let w = &self.w;
        let mut h1 = [0f32; H];
        h1.copy_from_slice(&w[B1..B1 + H]);
        for &(i, v) in o { axpy(&mut h1, v, &w[W1 + i as usize * H..][..H]); }
        let mut h2 = [0f32; H];
        h2.copy_from_slice(&w[B2..B2 + H]);
        for i in 0..H {
            if h1[i] > 0.0 { axpy(&mut h2, h1[i], &w[W2 + i * H..][..H]); } else { h1[i] = 0.0; }
        }
        for x in &mut h2 { *x = x.max(0.0); }
        let out = |k: usize| dot(&h2, &w[W3 + k * H..][..H]) + w[B3 + k];
        let mut logp = [f32::NEG_INFINITY; TASKS];
        for k in 0..TASKS { if legal >> k & 1 == 1 { logp[k] = out(k); } }
        let m = logp.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        let z = m + logp.iter().map(|l| (l - m).exp()).sum::<f32>().ln();
        let mut p = [0.0; TASKS];
        for k in 0..TASKS { logp[k] -= z; p[k] = logp[k].exp(); }
        Act { h1, h2, p, logp, v: out(TASKS) }
    }

    /// d：損失對每個任務分數和 1 個價值的微分
    pub fn backward(&self, o: &Obs, a: &Act, d: &[f32; OUT], g: &mut [f32]) {
        let w = &self.w;
        let mut d2 = [0f32; H];
        for k in 0..OUT {
            if d[k] == 0.0 { continue; }
            axpy(&mut g[W3 + k * H..][..H], d[k], &a.h2);
            g[B3 + k] += d[k];
            axpy(&mut d2, d[k], &w[W3 + k * H..][..H]);
        }
        for i in 0..H { if a.h2[i] <= 0.0 { d2[i] = 0.0; } }
        axpy(&mut g[B2..B2 + H], 1.0, &d2);
        let mut d1 = [0f32; H];
        for i in 0..H {
            if a.h1[i] > 0.0 {
                axpy(&mut g[W2 + i * H..][..H], a.h1[i], &d2);
                d1[i] = dot(&d2, &w[W2 + i * H..][..H]);
            }
        }
        axpy(&mut g[B1..B1 + H], 1.0, &d1);
        for &(i, v) in o { axpy(&mut g[W1 + i as usize * H..][..H], v, &d1); }
    }

    pub fn save(&self, path: &str) -> std::io::Result<()> {
        let mut b = Vec::with_capacity(PARAMS * 4);
        for x in &self.w { b.extend(x.to_le_bytes()); }
        // 先寫暫存檔再改名，中途被關掉也不會弄壞舊的
        let tmp = format!("{path}.tmp");
        std::fs::File::create(&tmp)?.write_all(&b)?;
        std::fs::rename(tmp, path)
    }
    pub fn load(path: &str) -> std::io::Result<Self> {
        let mut b = vec![];
        std::fs::File::open(path)?.read_to_end(&mut b)?;
        if b.len() != PARAMS * 4 {
            return Err(Error::new(ErrorKind::InvalidData, "模型大小不符，世界或網路改過就要重練"));
        }
        Ok(Net { w: b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{task, world::Sim};

    /// 反向傳播算出來的斜率，要跟「真的動一下參數」量到的一樣
    #[test]
    fn gradient_matches_numeric() {
        let mut rng = Rng::new(5);
        let mut n = Net::new(&mut rng);
        for x in &mut n.w[W3..] { *x += rng.normal() * 0.1; }
        let w = Sim::new(2).w;
        let mut o = vec![];
        task::observe(&w, &task::Near::new(&w), &mut o);
        let legal = 0b11_1011_1111u16;
        let loss = |n: &Net| { let a = n.forward(&o, legal); (-a.logp[2] + a.v * 0.7) as f64 };
        let a = n.forward(&o, legal);
        let mut d = [0f32; OUT];
        for k in 0..TASKS { d[k] = a.p[k]; }
        d[2] -= 1.0;
        d[TASKS] = 0.7;
        let mut g = vec![0f32; PARAMS];
        n.backward(&o, &a, &d, &mut g);
        let mut checked = 0;
        while checked < 200 {
            let i = rng.below(PARAMS);
            if g[i].abs() < 0.02 { continue; }
            let old = n.w[i];
            n.w[i] = old + 2e-3; let hi = loss(&n);
            n.w[i] = old - 2e-3; let lo = loss(&n);
            n.w[i] = old;
            let num = ((hi - lo) / 4e-3) as f32;
            assert!((num - g[i]).abs() < 0.05 * g[i].abs() + 2e-3, "{i}: {num} vs {}", g[i]);
            checked += 1;
        }
    }
}
