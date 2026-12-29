//! 真遊戲裡每種動作花多久，每一場都加起來存在 runs/pace.txt，跟迷你世界算的比。
//! 差很多的就改 src/world.rs 的 ticks；改了要重練，所以只列出來，不自己改
use mc_self_learn::world::{ACTION_NAMES, ACTIONS};
use std::sync::OnceLock;

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/pace.txt");
/// 做過這麼多次才比，太少的不準
const ENOUGH: u64 = 30;
/// 每種動作：做成幾次、真的花幾 tick、迷你世界算幾 tick
type Pace = [[u64; 3]; ACTIONS];

fn parse(s: &str) -> Pace {
    let mut all = [[0; 3]; ACTIONS];
    for l in s.lines() { let v: Vec<u64> = l.split_whitespace().map_while(|n| n.parse().ok()).collect(); if let [a, n, real, mini] = v[..] && (a as usize) < ACTIONS { all[a as usize] = [n, real, mini]; } }
    all
}
fn text(all: &Pace) -> String { all.iter().enumerate().filter(|a| a.1[0] > 0).map(|(a, [n, real, mini])| format!("{a} {n} {real} {mini} {}\n", ACTION_NAMES[a])).collect() }
/// 以前的加上這一場的
fn sum(old: &Pace, now: &[(u32, u32, u32); ACTIONS]) -> Pace { std::array::from_fn(|a| { let (n, r, m) = now[a]; [old[a][0] + n as u64, old[a][1] + r as u64, old[a][2] + m as u64] }) }
/// 差兩成以上的，差最多時間的在前面
fn off(all: &Pace) -> Vec<String> {
    let mut far: Vec<(u64, String)> = all.iter().enumerate().filter(|(_, p)| p[0] >= ENOUGH && p[1].abs_diff(p[2]) * 5 >= p[2]).map(|(a, &[n, real, mini])| (real.abs_diff(mini), format!("{}：真的 {} tick，迷你世界算 {}，做了 {n} 次", ACTION_NAMES[a], real / n, mini / n))).collect();
    far.sort_by(|a, b| b.0.cmp(&a.0));
    far.into_iter().map(|a| a.1).collect()
}
/// 存起來。中途會被關掉，所以每做 20 個動作存一次，不等到結束
pub fn note(now: &[(u32, u32, u32); ACTIONS], end: bool) {
    static OLD: OnceLock<Pace> = OnceLock::new();
    let all = sum(OLD.get_or_init(|| parse(&std::fs::read_to_string(FILE).unwrap_or_default())), now);
    let n: u32 = now.iter().map(|a| a.0).sum();
    if n > 0 && (end || n.is_multiple_of(20)) && let Err(e) = crate::trial::save(FILE, text(&all)) { println!("        動作的時間記不下來：{e}"); }
    if end { let far = off(&all); if !far.is_empty() { println!("        所有場次加起來，跟迷你世界差兩成以上的動作：\n          {}", far.join("\n          ")); } }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 存了再讀回來一樣，每一場會加起來；差很多、做得夠多次的才列，差最多時間的在前面
    #[test]
    fn adds_up_and_compares() {
        let mut now = [(0, 0, 0); ACTIONS];
        (now[0], now[4], now[5], now[11]) = ((100, 1100, 1000), (50, 5000, 2500), (29, 9999, 1), (40, 12000, 8600));
        let all = sum(&parse(""), &now);
        assert_eq!(parse(&text(&all)), all);
        assert_eq!(sum(&all, &now)[4], [100, 10000, 5000]);
        let far = off(&all);
        assert_eq!(far.len(), 2, "{far:?}");
        assert!(far[0].starts_with(ACTION_NAMES[11]) && far[1].contains("真的 100 tick，迷你世界算 50"), "{far:?}");
    }
}
