//! 自己畫領地：下一樣要蓋的東西超出領地，就把差的那幾塊地畫起來。一格 0.01 金幣，不夠就先去賺（coin.rs）。
//! 畫好的領地記在 runs/claim.txt，一行一塊：西北角底下和東南角上面的 x y z
use crate::act::Try;
use azalea::{BlockPos, Vec3, prelude::*};
use std::sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}};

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
/// 伺服器規定一個人最多幾塊領地
const LIMIT: usize = 10;
/// 一塊領地每一邊最多幾格。2026-12-28 想畫 94 格長的，伺服器說要 64 以下
const SIDE: i32 = 64;
fn long(a: &Area, k: usize) -> bool { a[k + 3] - a[k] + 1 > SIDE }
/// 已經有 have 這幾塊，還要再畫哪幾塊才包得住 cells，不能跟自己的疊在一起。
/// 先用最少的塊數包住全部，再一刀一刀切掉空的地方，每次切最省的一刀，切到 room 塊為止
fn split(have: &[Area], cells: &[At], room: usize) -> Vec<Area> {
    let need: Vec<At> = cells.iter().copied().filter(|&c| !have.iter().any(|a| has(a, c))).collect();
    if need.is_empty() || room == 0 { return vec![]; }
    let tight = |a: &Area| -> Option<Area> { let v: Vec<At> = need.iter().copied().filter(|&c| has(a, c)).collect(); (!v.is_empty()).then(|| hull(&v)) };
    let mut best: Option<Vec<Area>> = None;
    for order in [[2, 0, 1], [2, 1, 0], [0, 2, 1], [0, 1, 2], [1, 0, 2], [1, 2, 0]] {
        let mut all = vec![hull(&need)];
        for h in have { all = all.into_iter().flat_map(|p| cut_by(p, h, order)).filter_map(|p| tight(&p)).collect(); }
        while all.len() < room {
            // 太長的一定要切，先切，不省錢也要
            let must = all.iter().any(|a| (0..3).any(|k| long(a, k)));
            let mut top: Option<(i32, usize, Area, Area)> = None;
            for (i, a) in all.iter().enumerate() {
                // 每一層最外面到哪裡，從兩頭累加，一次算完每一刀
                let inside: Vec<At> = need.iter().copied().filter(|&c| has(a, c)).collect();
                for k in (0..3).filter(|&k| !must || long(a, k)) {
                    let of = |c: &At| [c.0, c.1, c.2][k];
                    let n = (a[k + 3] - a[k] + 1) as usize;
                    let mut row: Vec<Option<Area>> = vec![None; n];
                    for c in &inside { let r = &mut row[(of(c) - a[k]) as usize]; let one = hull(&[*c]); *r = Some(r.map_or(one, |o| both(&o, &one))); }
                    let add = |x: Option<Area>, y: Option<Area>| match (x, y) { (Some(x), Some(y)) => Some(both(&x, &y)), (x, y) => x.or(y) };
                    let mut low = vec![None; n]; let mut high = vec![None; n];
                    for m in 0..n { low[m] = add(if m > 0 { low[m - 1] } else { None }, row[m]); }
                    for m in (0..n).rev() { high[m] = add(if m + 1 < n { high[m + 1] } else { None }, row[m]); }
                    for m in 1..n { if let (Some(x), Some(y)) = (low[m - 1], high[m]) { if must && long(&x, k) && long(&y, k) { continue; } let save = size(a) - size(&x) - size(&y); if top.as_ref().is_none_or(|t| save > t.0) { top = Some((save, i, x, y)); } } }
                }
            }
            let Some((save, i, x, y)) = top else { break };
            if save <= 0 && !must { break; }
            all[i] = x; all.push(y);
        }
        if all.len() <= room && !all.iter().any(|a| (0..3).any(|k| long(a, k))) && best.as_ref().is_none_or(|b| all.iter().map(size).sum::<i32>() < b.iter().map(size).sum::<i32>()) { best = Some(all); }
    }
    best.unwrap_or_default()
}
/// a 扣掉 b 以後剩下的，照 order 的順序切成幾塊
fn cut_by(a: Area, b: &Area, order: [usize; 3]) -> Vec<Area> {
    if !meet(&a, b) { return vec![a]; }
    let (mut left, mut all) = (a, vec![]);
    for k in order {
        if left[k] < b[k] { let mut p = left; p[k + 3] = b[k] - 1; all.push(p); left[k] = b[k]; }
        if left[k + 3] > b[k + 3] { let mut p = left; p[k] = b[k + 3] + 1; all.push(p); left[k + 3] = b[k + 3]; }
    }
    all
}
/// 一格幾金幣
const PRICE: f64 = 0.01;
/// 沒畫成過一次，這場就先不再試。只是錢不夠的不算
static OFF: AtomicBool = AtomicBool::new(false);

/// 問伺服器的時候，把聊天裡的回答記下來
static HEARD: Mutex<Option<Vec<String>>> = Mutex::new(None);
pub fn hear(line: String) { if let Some(all) = &mut *HEARD.lock().unwrap() { all.push(line); } }
/// 開始聽伺服器說什麼，和拿走聽到的
pub fn listen() { *HEARD.lock().unwrap() = Some(vec![]); }
pub fn heard() -> Vec<String> { HEARD.lock().unwrap().take().unwrap_or_default() }
/// 下指令，等 2 秒，回傳伺服器說了什麼
async fn ask(bot: &Client, what: &str) -> Vec<String> {
    *HEARD.lock().unwrap() = Some(vec![]);
    println!("        {what}");
    crate::ticket::run(bot, what);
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

/// 這個名字的領地以前就畫好了嗎。/res info 不寫座標，只能比名字和大小；每次分出來的都一樣，所以夠用
fn known(said: &[String], a: &Area, name: &str) -> bool {
    said.iter().any(|l| l.split_once("領地：").is_some_and(|r| r.1.split_whitespace().next() == Some(name)))
        && said.iter().any(|l| l.contains("總計尺寸") && numbers(l).first() == Some(&(size(a) as f64)))
}
/// 面對 way（0 到 5 是西、下、北、東、上、南），下跟方向有關的指令
async fn towards(bot: &Client, way: usize, what: &str) -> Try<Vec<String>> {
    let mut d = [0.; 3];
    d[way % 3] = if way < 3 { -10. } else { 10. };
    crate::act::face(bot, bot.eye_position()? + Vec3::new(d[0], d[1], d[2])).await?;
    bot.wait_ticks(5).await;
    Ok(ask(bot, what).await)
}
/// 選好 a 這一塊，回傳伺服器說的座標和價錢。這個伺服器不能直接打座標：
/// 先選腳下那一格，推到 a 裡面，再往六個方向拉到剛好。選取不用錢
async fn select(bot: &Client, a: &Area) -> Try<Vec<String>> {
    let me = crate::see::block_at(bot.position()?);
    let mut at = [me.x, me.y, me.z];
    ask(bot, "/res select 0 0 0").await;
    for k in 0..3 {
        let to = at[k].clamp(a[k], a[k + 3]);
        if to != at[k] { towards(bot, if to < at[k] { k } else { k + 3 }, &format!("/res select shift {}", (to - at[k]).abs())).await?; }
        at[k] = to;
    }
    for k in 0..3 {
        if at[k] > a[k] { towards(bot, k, &format!("/res select expand {}", at[k] - a[k])).await?; }
        if at[k] < a[k + 3] { towards(bot, k + 3, &format!("/res select expand {}", a[k + 3] - at[k])).await?; }
    }
    let mut said = ask(bot, "/res select coords").await;
    said.extend(ask(bot, "/res select cost").await);
    Ok(said)
}
/// 只選不買，看伺服器選的對不對
pub async fn aim(bot: &Client, a: &Area) -> Try {
    let said = select(bot, a).await?;
    println!("  要選 {a:?}：座標{}，價錢{}", if described(&said, a) { "對" } else { "不對" }, if priced(&said, size(a)) { "對" } else { "不對" });
    Ok(())
}
/// 帝國只有一個領地，每一塊都是它底下的一個區域（2026-12-29 使用者要合併）。
/// 伺服器一個人最多 10 個領地，舊家佔一個，一塊一個領地的話最後會差一個名額
const MAIN: &str = "estate";
/// 伺服器說區域加好了嗎
fn joined(said: &[String], id: &str) -> bool { said.iter().any(|l| l.split_once("已建立領地區域").is_some_and(|r| r.1.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == id))) }
/// 帝國底下已經有這個區域了嗎
async fn listed(bot: &Client, id: &str) -> bool { ask(bot, &format!("/res area list {MAIN}")).await.iter().any(|l| l.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == id)) }
/// 照現在選的範圍加一個區域
async fn join(bot: &Client, id: &str) -> bool { joined(&ask(bot, &format!("/res area add {MAIN} {id}")).await, id) || listed(bot, id).await }
/// 選好 a，座標和價錢都要對，錢也要夠
async fn ready(bot: &Client, a: &Area) -> Try {
    let said = select(bot, a).await?;
    if !described(&said, a) { return Err("選到的不是要的那塊".into()); }
    let cost = size(a) as f64 * PRICE;
    if !priced(&said, size(a)) { return Err(format!("看不到價錢是 {cost:.2} 金幣").into()); }
    if crate::coin::have().is_none_or(|n| n < cost + 1.) { return Err(format!("金幣不夠 {cost:.2}").into()); }
    Ok(())
}
/// 把已經畫好的第 n 塊（從 1 數，第 1 塊就是 MAIN）併進帝國的領地。刪掉不退錢。
/// 不能先加再刪，會疊在一起。所以刪以前先真的加一格試試，確定加得進去、錢也夠，選好範圍才刪，刪完馬上加；加不回去就用原本的名字畫回來
pub async fn merge(bot: &Client, n: usize) -> Try {
    let name = format!("{MAIN}{n}");
    let a = *load().get(n.wrapping_sub(1)).filter(|_| n >= 2).ok_or("沒有這一塊")?;
    if listed(bot, &name).await { println!("        {name} 已經併進來了"); return Ok(()); }
    if !known(&ask(bot, &format!("/res info {name}")).await, &a, &name) { return Err(format!("{name} 的大小跟紀錄不一樣，不動").into()); }
    // 比哪一塊領地都高。真的試過：選取一次最多移 100 格，太高選不到
    let one = [a[0], 120, a[2], a[0], 120, a[2]];
    ready(bot, &one).await?;
    if !join(bot, "probe").await { return Err("伺服器不給再加區域，一塊都不刪".into()); }
    ask(bot, &format!("/res area remove {MAIN} probe")).await;
    if listed(bot, "probe").await { return Err("試加的那一格刪不掉，先停".into()); }
    ready(bot, &a).await?;
    ask(bot, &format!("/res remove {name}")).await;
    if known(&ask(bot, &format!("/res info {name}")).await, &a, &name) { ask(bot, "/res confirm").await; }
    for _ in 0..3 {
        if join(bot, &name).await { println!("        {name} 併進 {MAIN} 了，剩 {:?} 金幣", crate::coin::have()); return Ok(()); }
        if known(&ask(bot, &format!("/res info {name}")).await, &a, &name) { return Err(format!("{name} 沒刪成，還在原本的地方").into()); }
        if let Err(e) = ready(bot, &a).await { println!("        {e}"); }
    }
    ask(bot, &format!("/res create {name}")).await;
    if known(&ask(bot, &format!("/res info {name}")).await, &a, &name) { Err(format!("加不進去，{name} 照原樣畫回來了").into()) } else { Err(format!("{name} 刪掉了但加不回來，現在沒有保護：{a:?}").into()) }
}
/// 畫一塊。先看是不是以前就畫好了；座標和價錢都對了才付錢；伺服器說建立好了才算
async fn draw(bot: &Client, a: &Area, name: &str) -> Try {
    if !listed(bot, name).await && !known(&ask(bot, &format!("/res info {name}")).await, a, name) {
        let said = select(bot, a).await?;
        if !described(&said, a) { return Err("選到的不是要的那塊，先不付錢".into()); }
        if !priced(&said, size(a)) { return Err(format!("看不到價錢是 {:.2} 金幣，先不付錢", size(a) as f64 * PRICE).into()); }
        // 併進帝國的領地；伺服器不給加的話，才自己畫成一個
        let said = if join(bot, name).await { vec![format!("已建立領地 {name}")] } else { ask(bot, &format!("/res create {name}")).await };
        // 真的發生過：畫好也付錢了，但 /res info 不寫座標，以為沒畫成
        if !said.iter().any(|l| l.contains(&format!("已建立領地 {name}"))) && !known(&ask(bot, &format!("/res info {name}")).await, a, name) { return Err("沒畫成，可能是金幣不夠，或跟別人的重疊".into()); }
    }
    let mut all = load();
    all.push(*a);
    crate::trial::save(FILE, all.iter().map(|a| a.map(|n| n.to_string()).join(" ") + "\n").collect::<String>())?;
    println!("        領地多了一塊 {name}：{} 格，{:.2} 金幣", size(a), size(a) as f64 * PRICE);
    crate::trace::mark(&format!("畫了一塊領地，{:.2} 金幣", size(a) as f64 * PRICE));
    Ok(())
}
/// 整個帝國要畫的領地裡，蓋 cells 會用到、還沒畫的是哪幾塊。all 是帝國全部的格子
fn wants(have: &[Area], all: &[At], cells: &[At]) -> Vec<Area> {
    // 從最早的幾塊開始分，後來畫的都在分出來的裡面，才是當初的分法。每次算出來都一樣，也不會疊到已經畫好的
    let Some(plan) = (1..=have.len()).map(|n| (n, split(&have[..n], all, LIMIT.saturating_sub(n)))).find(|(n, p)| have[*n..].iter().all(|a| p.contains(a))) else { return vec![] };
    plan.1.into_iter().filter(|a| !have.contains(a) && cells.iter().any(|&c| has(a, c))).collect()
}
/// 把 cells 這些格子畫進領地。all 是整個帝國，先一起分好，塊數才不會超過
pub async fn cover(bot: &Client, from: BlockPos, all: &[At], cells: &[At]) -> Try {
    if OFF.load(Relaxed) { return Err("這場試過了，沒畫成".into()); }
    let real = |all: &[At]| all.iter().map(|&(x, y, z)| (x + from.x, y + from.y, z + from.z)).collect::<Vec<At>>();
    let new = wants(&load(), &real(all), &real(cells));
    if new.is_empty() && !real(cells).iter().all(|&c| load().iter().any(|a| has(a, c))) { OFF.store(true, Relaxed); return Err(format!("{LIMIT} 塊領地分不下").into()); }
    let cost = new.iter().map(size).sum::<i32>();
    println!("        要再畫 {} 塊領地，一共 {:.2} 金幣", new.len(), cost as f64 * PRICE);
    if !new.is_empty() { crate::coin::enough(bot, cost as f64 * PRICE).await?; }
    let did = async {
        if load().len() + new.len() > LIMIT { return Err(format!("領地最多 {LIMIT} 塊").into()); }
        for a in new { let name = format!("estate{}", load().len() + 1); draw(bot, &a, &name).await?; }
        Ok(())
    }.await;
    if did.is_err() { OFF.store(true, Relaxed); }
    did
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::estate::{self, Life, Part, Taste};
    /// 照她蓋的順序一樣一樣畫：全部包得住、不會疊在一起、不超過 10 塊，錢也沒有變多
    #[test]
    fn claims_the_whole_empire() {
        for east in [true, false] {
            let t = Taste::new(2, east);
            let all: Vec<At> = estate::design(&t, &estate::PARTS).into_keys().collect();
            let (mut have, mut done, mut era): (Vec<Area>, Vec<Part>, usize) = (vec![[28, -7, 25, 68, 11, 65]], vec![], 0);
            while let Some((p, _)) = estate::wish(&t, &done, Life { food: 20, ..Default::default() }) {
                if p.era() > era { era = p.era(); println!("{}以前：{} 塊，{:.2} 金幣", estate::ERAS[era], have.len(), have[1..].iter().map(size).sum::<i32>() as f64 * PRICE); }
                done.push(p);
                let cells: Vec<At> = estate::design(&t, &done).into_keys().collect();
                for a in wants(&have, &all, &cells) { assert!(!have.iter().any(|b| meet(&a, b)), "{a:?} 疊在一起"); have.push(a); }
                assert!(cells.iter().all(|&c| have.iter().any(|a| has(a, c))), "{p:?} 沒包住");
            }
            let gold = have[1..].iter().map(size).sum::<i32>() as f64 * PRICE;
            println!("一共 {} 塊，再花 {gold:.2} 金幣", have.len());
            assert!(have.len() <= LIMIT && gold < 1_650., "比上次算的貴很多");
            assert!(have.iter().all(|a| (0..3).all(|k| !long(a, k))), "太長了伺服器不給畫");
        }
    }
    /// 2026-12-28 已經畫了兩塊，第二塊是用舊的分法分的：剩下的要接得上，不能疊到
    #[test]
    fn goes_on_from_the_claims_it_has() {
        let t = Taste::new(2, true);
        let real = |v: Vec<At>| v.into_iter().map(|(x, y, z)| (x - 342, y + 64, z - 80)).collect::<Vec<At>>();
        let all = real(estate::design(&t, &estate::PARTS).into_keys().collect());
        let (mut have, mut done): (Vec<Area>, Vec<Part>) = (vec![[-314, 57, -55, -274, 75, -15], [-301, 76, -46, -287, 80, -42]], vec![]);
        while let Some((p, _)) = estate::wish(&t, &done, Life { food: 20, ..Default::default() }) {
            done.push(p);
            let cells = real(estate::design(&t, &done).into_keys().collect());
            for a in wants(&have, &all, &cells) { assert!(!have.iter().any(|b| meet(&a, b)) && (0..3).all(|k| !long(&a, k)), "{a:?}"); println!("{p:?} {a:?} {:.2}", size(&a) as f64 * PRICE); have.push(a); }
            assert!(cells.iter().all(|&c| have.iter().any(|a| has(a, c))), "{p:?} 沒包住");
        }
        println!("一共 {} 塊，再花 {:.2} 金幣", have.len(), have[2..].iter().map(size).sum::<i32>() as f64 * PRICE);
        assert!(have.len() <= LIMIT);
    }
    #[test]
    fn cuts_around_what_it_has() {
        let (a, b) = ([0, 0, 0, 9, 9, 9], [3, -1, 3, 5, 5, 5]);
        let all = cut_by(a, &b, [2, 0, 1]);
        assert_eq!(all.iter().map(size).sum::<i32>(), 1000 - 3 * 6 * 3);
        for (i, p) in all.iter().enumerate() { assert!(!meet(p, &b) && all[..i].iter().all(|q| !meet(p, q))); }
        assert_eq!(cut_by(a, &[20, 0, 0, 30, 9, 9], [2, 0, 1]), [a]);
        assert!(cut_by(b, &[-5, -5, -5, 20, 20, 20], [2, 0, 1]).is_empty());
    }
    #[test]
    fn knows_when_an_area_joined() {
        let say = |s: &str| vec!["別的話".to_string(), s.to_string()];
        assert!(joined(&say("已建立領地區域，ID estate2"), "estate2") && joined(&say("已建立領地區域，ID probe。"), "probe"));
        assert!(!joined(&say("已建立領地區域，ID estate23"), "estate2") && !joined(&say("用法：/res area add [領地名稱] [區域 ID]"), "ID") && !joined(&[], "main"));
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
    /// 2026-12-28 伺服器真的這樣回
    #[test]
    fn knows_its_own_claims() {
        let say = ["領地：estate2 擁有者：chyhhwen 銀行：0.00 金幣", "總計尺寸：375 立方格（75 平方格）"].map(String::from);
        let a = [-301, 76, -46, -287, 80, -42];
        assert!(known(&say, &a, "estate2") && !known(&say, &a, "estate3") && !known(&say, &[-301, 76, -46, -287, 81, -42], "estate2") && !known(&["無效的領地...".into()], &a, "estate2"));
        let at = ["第一個選取點：X:-301 Y:76 Z:-46", "第二個選取點：X:-287 Y:80 Z:-42"].map(String::from);
        assert!(described(&at, &a) && priced(&["領地總計花費：3.75 金幣".into()], size(&a)));
    }
    #[test]
    fn remembers_every_claim() { assert_eq!(read("-314 57 -55 -274 75 -15\n1 2 3 4 5 6\n\n壞掉的\n"), [[-314, 57, -55, -274, 75, -15], [1, 2, 3, 4, 5, 6]]); }
}
