//! 金幣：畫領地不夠付的時候，差多少就是她的目標。賺錢的辦法是到地底挖花崗岩和閃長岩，回家用 /ds shop 賣給系統商店。
//! 要用多少記在 runs/coins.txt。鑽石、鐵錠、黑曜石和蓋房子用得到的石頭不賣。
use crate::{act::{self, Try}, boxes, build, menu::{lore, title}};
use azalea::{prelude::*, registry::{builtin::{BlockKind, ItemKind}, item::ItemStack}};
use std::sync::{Mutex, OnceLock};

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/coins.txt");
/// 賣這兩種：一個十幾金幣，蓋房子都用不到，以前還當垃圾丟掉
pub const GOODS: [ItemKind; 2] = [ItemKind::Granite, ItemKind::Diorite];
/// 一趟挖幾個鵝卵石才回來，路上看到能賣的就一起挖
pub const HAUL: i32 = 128;
/// 價錢是浮動的，賣越多跌越多。比平常低這麼多成就先不賣，留著下次
const LOW: f64 = -40.;
/// 一批最多賣幾個，賣完重新看價錢
const LOT: i32 = 16;
/// 收石頭的那一館
const SHOP: &str = "底下世界方塊商店";

/// 身上有幾個金幣，伺服器一直寫在玩家名單的畫面上
static HAVE: Mutex<Option<f64>> = Mutex::new(None);
/// 要存到多少。0 是現在不缺
static NEED: OnceLock<Mutex<f64>> = OnceLock::new();
fn need() -> &'static Mutex<f64> { NEED.get_or_init(|| Mutex::new(std::fs::read_to_string(FILE).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0.))) }
fn aim(n: f64) -> Try { *need().lock().unwrap() = n; Ok(crate::trial::save(FILE, format!("{n:.2}\n"))?) }

/// 「餘額 2,655」裡的數字
fn balance(s: &str) -> Option<f64> {
    let s = s.split_once("餘額")?.1.trim_start_matches([' ', '：', ':']);
    s.chars().take_while(|c| c.is_ascii_digit() || [',', '.'].contains(c)).filter(|c| *c != ',').collect::<String>().trim_end_matches('.').parse().ok()
}
/// 伺服器送來玩家名單的字
pub fn hear(s: &str) { if let Some(n) = balance(s) { *HAVE.lock().unwrap() = Some(n); } }
pub fn have() -> Option<f64> { *HAVE.lock().unwrap() }
/// 還差多少，不缺就是 None
fn gap(have: Option<f64>, need: f64) -> Option<f64> { Some(need - have?).filter(|&n| n > 0.) }
pub fn short() -> Option<f64> { gap(have(), *need().lock().unwrap()) }
/// 給畫面看：有多少、要多少
pub fn goal() -> (Option<f64>, f64) { (have(), *need().lock().unwrap()) }
/// 現在缺錢，而且這種石頭可以賣
pub fn prey(k: BlockKind) -> bool { matches!(k, BlockKind::Granite | BlockKind::Diorite) && short().is_some() }

/// 要付 cost 金幣：不夠就先把能賣的賣掉，還是不夠就記成目標。不知道有多少的話不擋，伺服器自己會說不夠
pub async fn enough(bot: &Client, cost: f64) -> Try {
    aim(cost)?;
    if short().is_some() { sell(bot).await?; }
    if let Some(n) = short() {
        crate::mood::say(bot, crate::mood::Mood::Poor);
        return Err(format!("還差 {n:.2} 金幣，先去挖花崗岩和閃長岩來賣").into());
    }
    aim(0.)
}
fn says(i: &ItemStack, what: &str) -> bool { title(i).is_some_and(|t| t.contains(what)) || lore(i).iter().any(|l| l.contains(what)) }
/// 等到打開的選單裡有 ok 的那一格，最多 3 秒。後面 36 格是自己的背包，不看
async fn slot(bot: &Client, ok: impl Fn(&ItemStack) -> bool) -> Try<usize> {
    for _ in 0..60 {
        bot.wait_ticks(1).await;
        let Ok(o) = bot.get_container() else { continue };
        if o.id() == 0 { continue; }
        let all = o.menu()?.slots();
        if let Some(n) = all[..all.len().saturating_sub(36)].iter().position(|i| i.is_present() && ok(i)) { return Ok(n); }
    }
    Err("商店裡找不到要點的那一格".into())
}
async fn shut(bot: &Client) { if let Ok(o) = bot.get_container() && o.id() != 0 { o.send_close(); bot.wait_ticks(10).await; } }
/// 標價那一行：「出售：18.68 ⬆33.91%」是 18.68 金幣，比平常高 33.91%
fn quote(lines: &[String]) -> Option<(f64, f64)> {
    let l = lines.iter().find_map(|l| l.trim().strip_prefix("出售："))?;
    let num = |s: &str| s.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect::<String>().parse::<f64>().ok();
    let (gold, rest) = l.split_once(' ').unwrap_or((l, ""));
    Some((num(gold)?, num(rest).unwrap_or(0.) * if rest.contains('⬇') { -1. } else { 1. }))
}
/// 先賣哪一種：身上有的裡面最貴的，跌太多的不賣。all 是每一種、有幾個、標價
fn best(all: &[(ItemKind, i32, (f64, f64))]) -> Option<ItemKind> {
    all.iter().filter(|a| a.1 > 0 && a.2.1 > LOW).max_by(|a, b| a.2.0.total_cmp(&b.2.0)).map(|a| a.0)
}
/// 一批賣幾個：商店只能點 1、2、4、8、16、32、64。錢快夠了就少賣一點
fn lot(n: i32, gap: f64, price: f64) -> i32 {
    let want = ((gap / price).ceil() as i32).clamp(1, LOT).min(n);
    [16, 8, 4, 2, 1].into_iter().find(|&k| k <= want).unwrap_or(1)
}
/// 站在家裡：缺錢的話，把箱子和身上能賣的賣掉。每批都重新看價錢，貴的先賣，夠了或跌太多就停
pub async fn sell(bot: &Client) -> Try {
    if short().is_none() { return Ok(()); }
    for k in GOODS {
        let name = boxes::name(k);
        if boxes::holds(&name) > 0 && let Some(all) = build::boxes(bot)? { boxes::take(bot, &all, &name).await?; }
    }
    let count = |k: ItemKind| act::count(bot, &vec![k].into());
    if GOODS.iter().try_fold(0, |n, &k| azalea::Result::Ok(n + count(k)?))? == 0 { return Ok(()); }
    let begin = have().unwrap_or(0.);
    let did = trade(bot).await;
    shut(bot).await;
    let now = have().unwrap_or(0.);
    if now > begin { println!("        賣石頭，金幣 {begin:.2} → {now:.2}"); crate::trace::mark(&format!("賣石頭賺了 {:.2} 金幣", now - begin)); }
    did
}
/// 開商店一批一批賣。每一步都認字，不認格子的位置，才不會點成購買。最多 40 批
async fn trade(bot: &Client) -> Try {
    let count = |k: ItemKind| act::count(bot, &vec![k].into());
    for _ in 0..40 {
        let Some(gap) = short() else { return Ok(()) };
        shut(bot).await;
        bot.chat("/ds shop");
        let n = slot(bot, |i| says(i, SHOP)).await?;
        bot.get_container()?.left_click(n);
        slot(bot, |i| GOODS.contains(&i.kind()) && quote(&lore(i)).is_some()).await?;
        bot.wait_ticks(5).await; // 等每一格都送來
        let shop = bot.get_container()?.menu()?.slots();
        let mut all = vec![];
        for k in GOODS { if let Some((at, q)) = shop[..shop.len().saturating_sub(36)].iter().enumerate().find_map(|(n, i)| if i.kind() == k { Some((n, quote(&lore(i))?)) } else { None }) { all.push((k, count(k)?, q, at)); } }
        let Some(k) = best(&all.iter().map(|a| (a.0, a.1, a.2)).collect::<Vec<_>>()) else {
            for a in all.iter().filter(|a| a.1 > 0) { println!("        {} 現在一個 {:.2}，比平常低 {:.0}%，先不賣", boxes::name(a.0), a.2.0, -a.2.1); }
            return Ok(());
        };
        let &(_, had, (price, _), at) = all.iter().find(|a| a.0 == k).unwrap();
        let many = lot(had, gap, price);
        bot.get_container()?.left_click(at);
        let n = slot(bot, |i| i.kind() == k && i.count() == many && says(i, "販售背包內全部") && !says(i, "購買")).await?;
        bot.get_container()?.left_click(n);
        // 賣掉了才往下，沒少就是沒賣成，不要一直點
        for _ in 0..60 { bot.wait_ticks(1).await; if count(k)? < had { break; } }
        let sold = had - count(k)?;
        if sold <= 0 { return Err("點了販售，東西沒有少".into()); }
        println!("        賣掉 {sold} 個 {}，標價一個 {price:.2}", boxes::name(k));
        // 開著的選單第一格就寫著新的餘額，玩家名單晚一點才會更新
        bot.wait_ticks(10).await;
        let left = bot.get_container()?.menu().ok().and_then(|m| m.slots().iter().find_map(|i| title(i).into_iter().chain(lore(i)).collect::<Vec<_>>().join(" ").split_once("我的餘額").and_then(|a| balance(&format!("餘額{}", a.1)))));
        match left { Some(n) => *HAVE.lock().unwrap() = Some(n), None => { bot.wait_ticks(40).await; } }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 價錢會浮動：讀得懂漲跌，貴的先賣，跌太多不賣，快夠了就少賣一點
    #[test]
    fn follows_the_price() {
        let line = |s: &str| vec!["石頭".to_string(), s.to_string(), "購買：24.91 ⬆33.91%".to_string()];
        assert_eq!((quote(&line("出售：18.68 ⬆33.91%")), quote(&line("出售：1,018.20 ⬇7.5%")), quote(&line("庫存：3"))), (Some((18.68, 33.91)), Some((1018.2, -7.5)), None));
        let (g, d) = (GOODS[0], GOODS[1]);
        assert_eq!(best(&[(g, 5, (18.6, 30.)), (d, 5, (19.1, 20.))]), Some(d));
        assert_eq!(best(&[(g, 5, (18.6, 30.)), (d, 0, (19.1, 20.))]), Some(g));
        assert_eq!(best(&[(g, 5, (8., -45.)), (d, 5, (7., -41.))]), None);
        assert_eq!((lot(50, 1000., 18.), lot(50, 30., 18.), lot(5, 1000., 18.), lot(1, 0.5, 18.)), (16, 2, 4, 1));
    }
    #[test]
    fn reads_the_balance() {
        assert_eq!(balance("所在 RPG ┃ 延遲 25ms ┃ 餘額 2,655\n2026/12/27 ┃ 06:07"), Some(2655.));
        assert_eq!((balance("餘額：3,225.97"), balance("餘額 1"), balance("延遲 25ms")), (Some(3225.97), Some(1.), None));
        assert_eq!((gap(Some(100.), 134.5), gap(Some(200.), 134.5), gap(None, 5.)), (Some(34.5), None, None));
    }
}
