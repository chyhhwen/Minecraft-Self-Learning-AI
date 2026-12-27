//! 自己畫領地：下一樣要蓋的東西超出領地，就把差的那幾塊地畫起來。一格 0.01 金幣，不夠就先不蓋。
//! 畫好的領地記在 runs/claim.txt，一行一塊：西北角底下和東南角上面的 x y z
use crate::act::Try;
use azalea::{BlockPos, prelude::*};
use std::{collections::BTreeSet, sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}}};

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/claim.txt");
/// 一塊領地，兩個角都算在裡面
pub type Area = [i32; 6];
type At = (i32, i32, i32);

pub fn has(a: &Area, (x, y, z): At) -> bool { (a[0]..=a[3]).contains(&x) && (a[1]..=a[4]).contains(&y) && (a[2]..=a[5]).contains(&z) }
pub fn size(a: &Area) -> i32 { (0..3).map(|k| a[k + 3] - a[k] + 1).product() }
pub fn load() -> Vec<Area> { read(&std::fs::read_to_string(FILE).unwrap_or_default()) }
fn read(s: &str) -> Vec<Area> { s.lines().filter_map(|l| l.split_whitespace().filter_map(|n| n.parse().ok()).collect::<Vec<i32>>().try_into().ok()).collect() }

/// 剛好包住這些格子
fn hull(all: &[At]) -> Area { all.iter().fold([i32::MAX, i32::MAX, i32::MAX, i32::MIN, i32::MIN, i32::MIN], |a, &(x, y, z)| [a[0].min(x), a[1].min(y), a[2].min(z), a[3].max(x), a[4].max(y), a[5].max(z)]) }
fn both(a: &Area, b: &Area) -> Area { [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2]), a[3].max(b[3]), a[4].max(b[4]), a[5].max(b[5])] }
fn meet(a: &Area, b: &Area) -> bool { (0..3).all(|k| a[k] <= b[k + 3] && b[k] <= a[k + 3]) }
/// a 扣掉 b 以後剩下的，切成幾塊
fn cut(a: Area, b: &Area) -> Vec<Area> {
    if !meet(&a, b) { return vec![a]; }
    let (mut left, mut all) = (a, vec![]);
    // 先切南北和東西，最後才切上下，這樣切出來的塊數少
    for k in [2, 0, 1] {
        if left[k] < b[k] { let mut p = left; p[k + 3] = b[k] - 1; all.push(p); left[k] = b[k]; }
        if left[k + 3] > b[k + 3] { let mut p = left; p[k] = b[k + 3] + 1; all.push(p); left[k + 3] = b[k + 3]; }
    }
    all
}
/// 已經有 have 這幾塊領地，還要再畫哪幾塊才包得住 cells。畫的地不能跟自己的疊在一起
pub fn more(have: &[Area], cells: &[At]) -> Vec<Area> {
    let mut left: BTreeSet<At> = cells.iter().copied().filter(|&c| !have.iter().any(|a| has(a, c))).collect();
    // 連在一起的算一堆
    let mut all: Vec<Area> = vec![];
    while let Some(first) = left.pop_first() {
        let (mut group, mut n) = (vec![first], 0);
        while n < group.len() {
            let (x, y, z) = group[n];
            n += 1;
            for a in -2..=2 { for b in -2..=2 { for c in -2..=2 { if let Some(p) = left.take(&(x + a, y + b, z + c)) { group.push(p); } } } }
        }
        all.push(hull(&group));
    }
    // 合成一塊不會多花太多的就合起來，領地才不會太多塊
    loop {
        let mut best: Option<(i32, usize, usize, Area)> = None;
        for i in 0..all.len() { for j in 0..i {
            let one = both(&all[i], &all[j]);
            let extra = cost(have, cells, &one) - cost(have, cells, &all[i]) - cost(have, cells, &all[j]);
            if extra <= SPLIT && best.is_none_or(|(e, ..)| extra < e) { best = Some((extra, i, j, one)); }
        } }
        let Some((_, i, j, one)) = best else { break };
        all.remove(i);
        all[j] = one;
    }
    let mut done: Vec<Area> = vec![];
    for a in all { let taken: Vec<Area> = have.iter().chain(&done).copied().collect(); done.extend(carve(&taken, cells, &a)); }
    done
}
/// 多畫幾格以內寧可合成一塊
const SPLIT: i32 = 6_000;
/// a 扣掉已經有的，只留裡面真的有要蓋東西的，再縮到剛好
fn carve(have: &[Area], cells: &[At], a: &Area) -> Vec<Area> {
    let mut all = vec![*a];
    for h in have { all = all.into_iter().flat_map(|p| cut(p, h)).collect(); }
    all.into_iter().filter_map(|p| { let inside: Vec<At> = cells.iter().copied().filter(|&c| has(&p, c)).collect(); (!inside.is_empty()).then(|| hull(&inside)) }).collect()
}
fn cost(have: &[Area], cells: &[At], a: &Area) -> i32 { carve(have, cells, a).iter().map(size).sum() }

/// 一格幾金幣，和一場最多花多少。整個帝國算起來大約 1,170
const PRICE: f64 = 0.01;
const MOST: f64 = 1_500.;
/// 這場已經花了幾格，和沒畫成過一次就先不再試
static SPENT: Mutex<i32> = Mutex::new(0);
static OFF: AtomicBool = AtomicBool::new(false);

/// 問伺服器的時候，把聊天裡的回答記下來
static HEARD: Mutex<Option<Vec<String>>> = Mutex::new(None);
pub fn hear(line: String) { if let Some(all) = &mut *HEARD.lock().unwrap() { all.push(line); } }
/// 下指令，等 2 秒，回傳伺服器說了什麼
async fn ask(bot: &Client, what: &str) -> Vec<String> {
    *HEARD.lock().unwrap() = Some(vec![]);
    println!("        {what}");
    bot.chat(what);
    bot.wait_ticks(40).await;
    let all = HEARD.lock().unwrap().take().unwrap_or_default();
    for l in &all { println!("          伺服器：{l}"); }
    all
}
/// 一句話裡的數字
fn numbers(s: &str) -> Vec<f64> {
    s.split(|c: char| !c.is_ascii_digit() && c != '.' && c != '-').filter_map(|w| w.trim_matches('.').parse().ok()).collect()
}
/// 伺服器說的價錢跟自己算的一樣嗎
fn priced(said: &[String], cells: i32) -> bool { let want = cells as f64 * PRICE; said.iter().flat_map(|l| numbers(&l.replace(',', ""))).any(|n| (n - want).abs() < 0.011) }
/// 伺服器說的就是這一塊嗎：兩個角的座標都要有
fn described(said: &[String], a: &Area) -> bool { let all: Vec<f64> = said.iter().flat_map(|l| numbers(l)).collect(); a.iter().all(|&n| all.contains(&(n as f64))) }

/// 畫一塊。先看是不是以前就畫好了；價錢對了才付錢；畫完再問一次，確定真的是自己要的那塊
async fn draw(bot: &Client, a: &Area, name: &str) -> Try {
    if !described(&ask(bot, &format!("/res info {name}")).await, a) {
        let [x, y, z, u, v, w] = a;
        let mut said = ask(bot, &format!("/res select coords {x} {y} {z} {u} {v} {w}")).await;
        said.extend(ask(bot, "/res select cost").await);
        if !priced(&said, size(a)) { return Err(format!("看不到價錢是 {:.2} 金幣，先不付錢", size(a) as f64 * PRICE).into()); }
        ask(bot, &format!("/res create {name}")).await;
        if !described(&ask(bot, &format!("/res info {name}")).await, a) { return Err("沒畫成，可能是金幣不夠，或跟別人的重疊".into()); }
        *SPENT.lock().unwrap() += size(a);
    }
    let mut all = load();
    all.push(*a);
    std::fs::write(FILE, all.iter().map(|a| a.map(|n| n.to_string()).join(" ") + "\n").collect::<String>())?;
    println!("        領地多了一塊 {name}：{} 格，{:.2} 金幣", size(a), size(a) as f64 * PRICE);
    crate::trace::mark(&format!("畫了一塊領地，{:.2} 金幣", size(a) as f64 * PRICE));
    Ok(())
}
/// 把 wide 這些格子都畫進領地。一次畫不了那麼大的話，至少把 least 畫好
pub async fn cover(bot: &Client, from: BlockPos, wide: &[At], least: &[At]) -> Try {
    if OFF.load(Relaxed) { return Err("這場試過了，沒畫成".into()); }
    let real = |all: &[At]| all.iter().map(|&(x, y, z)| (x + from.x, y + from.y, z + from.z)).collect::<Vec<At>>();
    let mut why = Ok(());
    for cells in [real(wide), real(least)] {
        let new = more(&load(), &cells);
        let cost = new.iter().map(size).sum::<i32>();
        println!("        要再畫 {} 塊領地，一共 {:.2} 金幣", new.len(), cost as f64 * PRICE);
        why = async {
            if (*SPENT.lock().unwrap() + cost) as f64 * PRICE > MOST { return Err(format!("一場最多花 {MOST} 金幣").into()); }
            for a in new { let name = format!("estate{}", load().len() + 1); draw(bot, &a, &name).await?; }
            Ok(())
        }.await;
        if let Err(e) = &why { println!("        {e}"); } else { return Ok(()); }
    }
    OFF.store(true, Relaxed);
    why
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::estate::{self, Life, Part, Taste};
    /// 一個時代一個時代畫：全部包得住、不會疊在一起，整個帝國的錢在上限以內
    #[test]
    fn claims_the_whole_empire() {
        for east in [true, false] {
            let t = Taste::new(2, east);
            let (mut have, mut done, mut gold): (Vec<Area>, Vec<Part>, i32) = (vec![[28, -7, 25, 68, 11, 65]], vec![], 0);
            for era in 0..4 {
                while let Some((p, _)) = estate::wish(&t, &done, Life { food: 20, ..Default::default() }) { if p.era() > era { break; } done.push(p); }
                let cells: Vec<At> = estate::design(&t, &done).into_keys().collect();
                let new = more(&have, &cells);
                let n: i32 = new.iter().map(size).sum();
                println!("{}：{} 塊，{:.2} 金幣", estate::ERAS[era], new.len(), n as f64 * PRICE);
                gold += n;
                for a in new { assert!(!have.iter().any(|b| meet(&a, b)), "{a:?} 疊在一起"); have.push(a); }
                assert!(cells.iter().all(|&c| have.iter().any(|a| has(a, c))));
            }
            println!("一共 {} 塊，{:.2} 金幣", have.len() - 1, gold as f64 * PRICE);
            assert!((gold as f64) * PRICE < MOST);
        }
    }
    #[test]
    fn cuts_around_what_it_has() {
        let (a, b) = ([0, 0, 0, 9, 9, 9], [3, -1, 3, 5, 5, 5]);
        let all = cut(a, &b);
        assert_eq!(all.iter().map(size).sum::<i32>(), 1000 - 3 * 6 * 3);
        for (i, p) in all.iter().enumerate() { assert!(!meet(p, &b) && all[..i].iter().all(|q| !meet(p, q))); }
        assert_eq!(cut(a, &[20, 0, 0, 30, 9, 9]), [a]);
        assert!(cut(b, &[-5, -5, -5, 20, 20, 20]).is_empty());
    }
    /// 價錢或座標對不上就不付錢。各種寫法的數字都看得懂
    #[test]
    fn reads_the_answers() {
        let say = |s: &str| vec![s.to_string()];
        // 41×19×41 是 31,939 格，真的付過 319.39
        assert!(priced(&say("費用：319.39 金幣"), 31_939) && priced(&say("Total cost: $1,171.09."), 117_109));
        assert!(!priced(&say("費用：3193.9"), 31_939) && !priced(&[], 100));
        let a = [-314, 57, -55, -274, 75, -15];
        assert!(described(&say("{(-314,57,-55) through (-274,75,-15)}"), &a) && described(&["X -314 Y 57 Z -55".into(), "X -274 Y 75 Z -15".into()], &a));
        assert!(!described(&say("(-314,57,-55) 到 (-274,75,-16)"), &a));
        assert_eq!(numbers("5×7×5，花了 1.75 金幣。"), [5., 7., 5., 1.75]);
    }
    #[test]
    fn remembers_every_claim() { assert_eq!(read("-314 57 -55 -274 75 -15\n1 2 3 4 5 6\n\n壞掉的\n"), [[-314, 57, -55, -274, 75, -15], [1, 2, 3, 4, 5, 6]]); }
}
