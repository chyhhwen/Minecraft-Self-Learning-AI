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
/// 收石頭的那一館
const SHOP: &str = "底下世界方塊商店";

/// 身上有幾個金幣，伺服器一直寫在玩家名單的畫面上
static HAVE: Mutex<Option<f64>> = Mutex::new(None);
/// 要存到多少。0 是現在不缺
static NEED: OnceLock<Mutex<f64>> = OnceLock::new();
fn need() -> &'static Mutex<f64> { NEED.get_or_init(|| Mutex::new(std::fs::read_to_string(FILE).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0.))) }
fn aim(n: f64) -> Try { *need().lock().unwrap() = n; Ok(std::fs::write(FILE, format!("{n:.2}\n"))?) }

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
/// 站在家裡：缺錢的話，把箱子和身上能賣的賣掉，夠了就停
pub async fn sell(bot: &Client) -> Try {
    for k in GOODS {
        if short().is_none() { break; }
        let name = boxes::name(k);
        if boxes::holds(&name) > 0 && let Some(all) = build::boxes(bot)? { boxes::take(bot, &all, &name).await?; }
        let n = act::count(bot, &vec![k].into())?;
        if n == 0 { continue; }
        let before = have();
        let did = trade(bot, k).await;
        shut(bot).await;
        did?;
        for _ in 0..60 { if have() != before { break; } bot.wait_ticks(1).await; }
        let left = act::count(bot, &vec![k].into())?;
        println!("        賣掉 {} 個 {name}，金幣 {:.2} → {:.2}", n - left, before.unwrap_or(0.), have().unwrap_or(0.));
        if left < n { crate::trace::mark(&format!("賣掉 {} 個{}", n - left, if k == ItemKind::Granite { "花崗岩" } else { "閃長岩" })); }
    }
    Ok(())
}
/// 開商店，點那一種，按著 Shift 點「販售」就會把背包裡的全部賣掉。每一步都認字，不認格子的位置，才不會點成購買
async fn trade(bot: &Client, k: ItemKind) -> Try {
    shut(bot).await;
    bot.chat("/ds shop");
    let n = slot(bot, |i| says(i, SHOP)).await?;
    bot.get_container()?.left_click(n);
    let n = slot(bot, |i| i.kind() == k && says(i, "出售")).await?;
    bot.get_container()?.left_click(n);
    let n = slot(bot, |i| i.kind() == k && says(i, "販售背包內全部") && !says(i, "購買")).await?;
    bot.get_container()?.shift_click(n);
    bot.wait_ticks(20).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_the_balance() {
        assert_eq!(balance("所在 RPG ┃ 延遲 25ms ┃ 餘額 2,655\n2026/12/27 ┃ 06:07"), Some(2655.));
        assert_eq!((balance("餘額：3,225.97"), balance("餘額 1"), balance("延遲 25ms")), (Some(3225.97), Some(1.), None));
        assert_eq!((gap(Some(100.), 134.5), gap(Some(200.), 134.5), gap(None, 5.)), (Some(34.5), None, None));
    }
}
