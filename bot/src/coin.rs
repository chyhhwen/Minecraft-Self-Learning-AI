//! 金幣：畫領地不夠付的時候，差多少就是她的目標。賺錢的辦法是到地底挖花崗岩和閃長岩，回家用 /ds shop 賣給系統商店。多的小麥和乾草塊也賣，不管缺不缺錢。
//! 沒有要買地的時候也一直存，目標是神話套裝，存夠了就買，見 outfit。看過的價錢記在 runs/prices.txt，賣了什麼記在 runs/earned.txt。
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
/// 收農作物的那一館
const FARM: &str = "農場品商店";
/// 多出來的：在哪一館賣、連箱子裡的留幾個、一批最多賣幾個。安山岩留一些給蓋房子和填洞。小麥做麵包和餵動物，乾草塊蓋房子只要十幾塊。
/// 乾草塊一塊抵九個小麥，一批少賣一點，價錢才不會一下跌太多
/// 魚全部賣；肉留一些自己吃；胡蘿蔔和馬鈴薯留著種
/// 麵包留的跟 manor 做到的一樣多。磨製花崗岩和粗銅方塊是合成來賣的，見 refine
const CROPS: [(ItemKind, &str, i32, i32); 17] = [
    (ItemKind::Wheat, FARM, 256, 64), (ItemKind::HayBlock, FARM, 64, 16), (ItemKind::Andesite, SHOP, 192, 64),
    (ItemKind::Cod, FARM, 0, 16), (ItemKind::Salmon, FARM, 0, 16), (ItemKind::Pufferfish, FARM, 0, 8), (ItemKind::TropicalFish, FARM, 0, 8),
    (ItemKind::Beef, FARM, 16, 8), (ItemKind::Porkchop, FARM, 16, 8), (ItemKind::Mutton, FARM, 16, 8), (ItemKind::Chicken, FARM, 16, 8), (ItemKind::CookedBeef, FARM, 32, 16),
    (ItemKind::Carrot, FARM, 64, 32), (ItemKind::Potato, FARM, 96, 32),
    (ItemKind::Bread, FARM, crate::manor::LOAVES, 32), (ItemKind::PolishedGranite, SHOP, 0, 16), (ItemKind::RawCopperBlock, SHOP, 0, 8),
];
/// 合成一次再賣比較值錢的：原料、做成什麼、幾個原料、做出幾個。
/// 花崗岩一個 18.7，磨製的 52.7；粗銅商店不收，九個壓成一塊就收
const REFINE: [(ItemKind, ItemKind, i32, i32); 2] = [(ItemKind::Granite, ItemKind::PolishedGranite, 4, 4), (ItemKind::RawCopper, ItemKind::RawCopperBlock, 9, 1)];
/// 不急著用錢的時候，比平常低這麼多成就先不賣
const CALM: f64 = -20.;
/// 看過價錢太低或沒賣成，隔這麼久才再去看
const AGAIN: std::time::Duration = std::time::Duration::from_secs(1800);
static SEEN: Mutex<[Option<std::time::Instant>; CROPS.len()]> = Mutex::new([None; CROPS.len()]);
/// 花崗岩和閃長岩上次沒賣完是什麼時候。急著用錢的話不等
static STONE: Mutex<Option<std::time::Instant>> = Mutex::new(None);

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
/// 給畫面看：有多少、要多少。沒有要買地的話就是在存套裝
pub fn goal() -> (Option<f64>, f64) { let n = *need().lock().unwrap(); (have(), if n > 0. { n } else { rest(&bought()) }) }
/// 不管缺不缺錢都要存，看得到餘額就算。急不急看 short
pub fn saving() -> bool { have().is_some() }
/// 這種石頭可以賣
pub fn prey(k: BlockKind) -> bool { matches!(k, BlockKind::Granite | BlockKind::Diorite) && saving() }

/// 存錢要買的神話套裝，四件一起買：只買一兩件沒什麼用。名字和價錢（金幣）
const SUIT: [(&str, f64); 4] = [("無極星神鎧頭盔", 39_600.), ("無極星神鎧胸甲", 57_200.), ("無極星神鎧護腿", 48_400.), ("無極星神鎧戰靴", 35_200.)];
/// 買過的寫在這裡。就算後來掉了也不自己再買一次
const PAID: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/suit.txt");
fn bought() -> Vec<String> { std::fs::read_to_string(PAID).map_or(vec![], |s| s.lines().map(|l| l.trim().to_string()).collect()) }
/// 剩下幾件總共多少錢
fn rest(paid: &[String]) -> f64 { SUIT.iter().filter(|a| !paid.iter().any(|p| p == a.0)).map(|a| a.1).sum() }
/// 「▸ 售價：39,600 金幣」
fn tag(lines: &[String]) -> Option<f64> { lines.iter().find_map(|l| l.split_once("售價：")?.1.replace(',', "").split_whitespace().next()?.parse().ok()) }
/// 站在家裡：錢夠買剩下的全部才買。每一件都看清楚名字和價錢才點，因為點下去就是買
pub async fn outfit(bot: &Client) -> Try {
    let cost = rest(&bought());
    if cost == 0. || short().is_some() || have().is_none_or(|n| n < cost + 1.) { return Ok(()); }
    if act::room(bot)? < SUIT.len() + 1 { println!("        錢夠買神話套裝了，背包還沒空出 {} 格，先放箱子", SUIT.len() + 1); return Ok(()); }
    println!("        錢夠了，去買神話套裝，{cost:.0} 金幣");
    for (name, price) in SUIT {
        if bought().iter().any(|p| p == name) { continue; }
        let did = buy(bot, name, price).await;
        shut(bot).await;
        did?;
        crate::trace::mark(&format!("買了{name}，{price:.0} 金幣"));
    }
    Ok(())
}
async fn buy(bot: &Client, name: &str, price: f64) -> Try {
    shut(bot).await;
    crate::ticket::run(bot, "/rpgshop");
    let n = slot(bot, |i| says(i, "聖殿鍛甲大師")).await?;
    bot.get_container()?.left_click(n);
    let owns = || -> azalea::Result<usize> { Ok(bot.query_self::<&azalea::entity::inventory::Inventory, _>(|i| i.inventory_menu.slots().iter().filter(|i| title(i).is_some_and(|t| t.contains(name))).count())?) };
    let had = owns()?;
    for _ in 0..12 {
        // 換頁要等，每一頁都有回去的那一格
        slot(bot, |i| tag(&lore(i)).is_some()).await?;
        bot.wait_ticks(10).await;
        let all = bot.get_container()?.menu()?.slots();
        let top = &all[..all.len().saturating_sub(36)];
        if let Some((n, i)) = top.iter().enumerate().find(|a| title(a.1).is_some_and(|t| t.contains(name))) {
            let now = tag(&lore(i));
            if now != Some(price) { return Err(format!("{name} 的價錢變成 {now:?}，先不買").into()); }
            // 先記再點：點了卻不知道有沒有買到的話，寧可不要買兩次
            let mut paid = bought();
            paid.push(name.into());
            crate::trial::save(PAID, paid.join("\n") + "\n")?;
            crate::claim::listen();
            bot.get_container()?.left_click(n);
            for _ in 0..100 { bot.wait_ticks(1).await; if owns()? > had { println!("        買到 {name}"); return Ok(()); } }
            for l in crate::claim::heard() { println!("          伺服器：{l}"); }
            return Err(format!("點了 {name}，背包裡沒看到，先停下來").into());
        }
        let Some(next) = top.iter().position(|i| title(i).is_some_and(|t| t.contains("下一頁"))) else { break };
        bot.get_container()?.left_click(next);
        bot.wait_ticks(20).await;
    }
    Err(format!("裝備商店裡找不到 {name}").into())
}

/// 可以在系統商店買的小東西：在哪一館、最多幾個、這一次一共最多花多少。once 是只買一次，買過的記在 PAID
struct Need { what: ItemKind, hall: &'static str, n: i32, most: f64, once: bool }
/// 做一根魚竿要兩條線。魚竿會壞，所以可以一直買
const LINE: Need = Need { what: ItemKind::String, hall: "戰利品商店", n: 2, most: 20., once: false };
/// 還沒有的作物，一種只買一次，後面是有了什麼就不用買。西瓜片做成種子，胡蘿蔔和馬鈴薯直接種
const SEEDS: [(Need, ItemKind); 3] = [
    (Need { what: ItemKind::MelonSlice, hall: FARM, n: 4, most: 50., once: true }, ItemKind::MelonSeeds),
    (Need { what: ItemKind::Carrot, hall: FARM, n: 2, most: 50., once: true }, ItemKind::Carrot),
    (Need { what: ItemKind::Potato, hall: FARM, n: 2, most: 50., once: true }, ItemKind::Potato),
];
/// 使用者同意可以花金幣買的材料，一行一個名字。沒有這個檔就都不買
const ALLOW: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/allow.txt");
fn allowed(list: &str, name: &str) -> bool { list.lines().any(|l| l.trim() == name) }
/// 附魔台旁邊的書櫃，一次最多花多少。自己做 15 個要 45 張皮革，她沒有牛
const SHELVES: f64 = 400.;
/// 「購買：59.29」
fn costs(lines: &[String]) -> Option<f64> { lines.iter().find_map(|l| l.trim().strip_prefix("購買：")?.replace(',', "").split_whitespace().next()?.parse().ok()) }
/// 站在家裡：缺的小東西買一買
pub async fn supply(bot: &Client) -> Try {
    if have().is_none() || act::room(bot)? < 3 { return Ok(()); }
    let has = |k: ItemKind| -> azalea::Result<i32> { Ok(act::count(bot, &vec![k].into())? + boxes::holds(&boxes::name(k))) };
    // 魚竿壞了，線不夠做新的才買，缺幾條買幾條
    let lines = LINE.n - has(ItemKind::String)?;
    if !crate::fish::rod(bot)? && lines > 0 { order(bot, &Need { n: lines, ..LINE }).await?; }
    // 貨架會輪替，賣小麥的時候剛看到有才去買
    let seen = std::fs::read_to_string(PRICES).unwrap_or_default();
    let shelves = crate::build::todo_now(bot)?.iter().filter(|k| *k == "bookshelf").count() as i32 - has(ItemKind::Bookshelf)?;
    if shelves > 0 && allowed(&std::fs::read_to_string(ALLOW).unwrap_or_default(), "bookshelf") && fresh(&seen, "bookshelf", unix()) { order(bot, &Need { what: ItemKind::Bookshelf, hall: SHOP, n: shelves, most: SHELVES, once: false }).await?; }
    for (need, got) in &SEEDS { if fresh(&seen, &boxes::name(need.what), unix()) && has(*got)? == 0 { order(bot, need).await?; } }
    Ok(())
}
/// 10 分鐘內在貨架上看過這種東西
fn fresh(prices: &str, name: &str, now: u64) -> bool { prices.lines().any(|l| l.split(' ').next() == Some(name) && l.rsplit(' ').next().and_then(|t| t.parse::<u64>().ok()).is_some_and(|t| now < t + 600)) }
/// 上次沒買成是什麼時候
static LATER: Mutex<Option<std::time::Instant>> = Mutex::new(None);
async fn order(bot: &Client, need: &Need) -> Try {
    let name = boxes::name(need.what);
    if need.once && bought().contains(&name) || LATER.lock().unwrap().is_some_and(|t| t.elapsed() < AGAIN) { return Ok(()); }
    let did = shop(bot, need).await;
    shut(bot).await;
    if did.is_err() { *LATER.lock().unwrap() = Some(std::time::Instant::now()); }
    did
}
async fn shop(bot: &Client, need: &Need) -> Try {
    let (what, name) = (need.what, boxes::name(need.what));
    let count = || act::count(bot, &vec![what].into());
    let mut spent = 0.;
    for _ in 0..need.n {
        shut(bot).await;
        crate::ticket::run(bot, "/ds shop");
        let n = slot(bot, |i| says(i, need.hall)).await?;
        bot.get_container()?.left_click(n);
        let mut at = None;
        for _ in 0..6 {
            slot(bot, |i| costs(&lore(i)).is_some()).await?;
            bot.wait_ticks(10).await;
            let all = bot.get_container()?.menu()?.slots();
            let top = &all[..all.len().saturating_sub(36)];
            learn(top);
            at = top.iter().position(|i| i.kind() == what && costs(&lore(i)).is_some());
            // 「1/3 頁」按右鍵是下一頁
            let more = top.iter().position(|i| title(i).into_iter().chain(lore(i)).any(|l| l.contains("下一頁")));
            let (None, Some(n)) = (at, more) else { break };
            bot.get_container()?.right_click(n);
            bot.wait_ticks(20).await;
        }
        let at = at.ok_or_else(|| format!("商店現在沒有賣 {name}"))?;
        bot.get_container()?.left_click(at);
        let n = slot(bot, |i| i.kind() == what && i.count() == 1 && says(i, "點擊：購買 1") && !says(i, "販售")).await?;
        let price = costs(&lore(&bot.get_container()?.menu()?.slots()[n])).ok_or("看不到要多少錢")?;
        if spent + price > need.most { return Err(format!("{name} 一個 {price:.2}，超過可以花的 {:.0}，不買", need.most).into()); }
        // 先記再點，寧可少買也不要重複買
        let mut paid = bought();
        if need.once && !paid.contains(&name) { paid.push(name.clone()); crate::trial::save(PAID, paid.join("\n") + "\n")?; }
        let had = count()?;
        crate::claim::listen();
        bot.get_container()?.left_click(n);
        for _ in 0..60 { bot.wait_ticks(1).await; if count()? > had { break; } }
        if count()? <= had { for l in crate::claim::heard() { println!("          伺服器：{l}"); } return Err(format!("點了購買，沒有拿到 {name}").into()); }
        spent += price;
        println!("        買了 1 個 {name}，{price:.2} 金幣");
    }
    crate::trace::mark(&format!("買了 {} 個 {name}，{spent:.2} 金幣", need.n));
    Ok(())
}

/// 看過的價錢，一種一行：名字、金幣、比平常高幾成、什麼時候看的
const PRICES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/prices.txt");
/// 賣了什麼，一批一行：什麼時候、名字、幾個、多少金幣。用來算每小時賺多少
const EARNED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/earned.txt");
fn unix() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }
/// 打開的這一頁有標價的都記下來
fn learn(top: &[ItemStack]) {
    let mut all: std::collections::BTreeMap<String, String> = std::fs::read_to_string(PRICES).unwrap_or_default().lines().filter_map(|l| l.split_once(' ')).map(|(k, v)| (k.into(), v.into())).collect();
    for i in top { if let Some((gold, more)) = quote(&lore(i)) { all.insert(boxes::name(i.kind()), format!("{gold} {more} {}", unix())); } }
    let _ = crate::trial::save(PRICES, all.iter().map(|(k, v)| format!("{k} {v}\n")).collect::<String>());
}
fn earn(name: &str, n: i32, gold: f64) {
    use std::io::Write;
    let _ = std::fs::OpenOptions::new().create(true).append(true).open(EARNED).and_then(|mut f| writeln!(f, "{} {name} {n} {gold:.2}", unix()));
}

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
    if let Some(n) = find(bot, ok).await? { return Ok(n); }
    // 把整頁寫下來，才知道它改成什麼樣子
    if let Ok(o) = bot.get_container() && let Ok(m) = o.menu() {
        let all = m.slots();
        learn(&all[..all.len().saturating_sub(36)]);
        for (n, i) in all[..all.len().saturating_sub(36)].iter().enumerate().filter(|a| a.1.is_present() && !a.1.kind().to_str().ends_with("glass_pane")) { println!("          {n}：{}", crate::menu::words(i)); }
    }
    Err("商店裡找不到要點的那一格".into())
}
/// 同上，沒有就是 None，不印出來
async fn find(bot: &Client, ok: impl Fn(&ItemStack) -> bool) -> Try<Option<usize>> {
    for _ in 0..60 {
        bot.wait_ticks(1).await;
        let Ok(o) = bot.get_container() else { continue };
        if o.id() == 0 { continue; }
        let all = o.menu()?.slots();
        if let Some(n) = all[..all.len().saturating_sub(36)].iter().position(|i| i.is_present() && ok(i)) { return Ok(Some(n)); }
    }
    Ok(None)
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
fn best(all: &[(ItemKind, i32, (f64, f64))], low: f64) -> Option<ItemKind> {
    all.iter().filter(|a| a.1 > 0 && a.2.1 > low).max_by(|a, b| a.2.0.total_cmp(&b.2.0)).map(|a| a.0)
}
/// 一批賣幾個：商店只能點 1、2、4、8、16、32、64。身上有 n 個，還要賣 want 個，一批最多 cap 個
fn lot(n: i32, want: i32, cap: i32) -> i32 {
    let want = want.clamp(1, cap).min(n);
    [64, 32, 16, 8, 4, 2, 1].into_iter().find(|&k| k <= want).unwrap_or(1)
}
/// 兩小時內看過的標價：多少金幣、比平常高幾成
fn seen(prices: &str, name: &str, now: u64) -> Option<(f64, f64)> {
    let w: Vec<&str> = prices.lines().map(|l| l.split(' ').collect()).find(|w: &Vec<&str>| w.len() == 4 && w[0] == name)?;
    if now > w[3].parse::<u64>().ok()? + 7200 { return None; }
    Some((w[1].parse().ok()?, w[2].parse().ok()?))
}
/// 值不值得先合成：成品現在沒有跌太多，而且比直接賣原料多。合成了就變不回來，沒看過價錢就先不做
fn worth(prices: &str, (raw, made, n, out): (&str, &str, i32, i32), now: u64) -> bool {
    seen(prices, made, now).is_some_and(|(gold, more)| more > CALM && gold * out as f64 > seen(prices, raw, now).map_or(0., |a| a.0) * n as f64)
}
/// 站在家裡：合成了再賣比較值錢的，先合成好
async fn refine(bot: &Client) -> Try {
    let prices = std::fs::read_to_string(PRICES).unwrap_or_default();
    for (raw, made, n, out) in REFINE {
        let (from, to) = (boxes::name(raw), boxes::name(made));
        let all = |k: ItemKind| azalea::Result::Ok(act::count(bot, &vec![k].into())? + boxes::holds(&boxes::name(k)));
        // 身上留兩格空的，不夠裝就下次再做
        let times = (all(raw)?.min((act::room(bot)? as i32 - 2).max(0) * 64 + act::count(bot, &vec![raw].into())?)) / n;
        let more = CROPS.iter().find(|c| c.0 == made).map_or(1, |c| c.3);
        if times * out + all(made)? < more || times == 0 || !worth(&prices, (&from, &to, n, out), unix()) { continue; }
        crate::manor::craft(bot, &[(to, all(made)? + times * out)].into()).await?;
    }
    Ok(())
}
/// 站在家裡：把箱子和身上能賣的石頭賣掉。每批都重新看價錢，貴的先賣，跌太多就停。買地缺錢的話賣到夠，價錢低一點也賣；
/// 不缺的話湊滿一批才賣，當成存錢
pub async fn sell(bot: &Client) -> Try {
    if !saving() { return Ok(()); }
    if let Err(e) = refine(bot).await { println!("        沒合成好：{e}"); }
    let urgent = short().is_some();
    if !urgent {
        if STONE.lock().unwrap().is_some_and(|t| t.elapsed() < AGAIN) { return Ok(()); }
        let all = GOODS.iter().try_fold(0, |n, &k| azalea::Result::Ok(n + act::count(bot, &vec![k].into())? + boxes::holds(&boxes::name(k))))?;
        if all < LOT { return Ok(()); }
    }
    for k in GOODS {
        let name = boxes::name(k);
        if boxes::holds(&name) > 0 && let Some(all) = build::boxes(bot)? { boxes::take(bot, &all, &name).await?; }
    }
    let count = |k: ItemKind| act::count(bot, &vec![k].into());
    if GOODS.iter().try_fold(0, |n, &k| azalea::Result::Ok(n + count(k)?))? == 0 { return Ok(()); }
    let begin = have().unwrap_or(0.);
    let did = trade(bot, SHOP, &GOODS, LOT, |price| Ok(if urgent { short().map(|gap| (gap / price).ceil() as i32) } else { Some(LOT) })).await;
    shut(bot).await;
    if GOODS.iter().any(|&k| count(k).is_ok_and(|n| n > 0)) { *STONE.lock().unwrap() = Some(std::time::Instant::now()); }
    let now = have().unwrap_or(0.);
    if now > begin { println!("        賣石頭，金幣 {begin:.2} → {now:.2}"); crate::trace::mark(&format!("賣石頭賺了 {:.2} 金幣", now - begin)); }
    did
}
/// 多出來幾個可以賣。不到一批不算
fn extra(all: i32, keep: i32, lot: i32) -> i32 { Some(all - keep).filter(|&n| n >= lot).unwrap_or(0) }
/// 站在家裡：多的小麥和乾草塊分批賣掉。一種沒賣成，另一種還是照賣
pub async fn reap(bot: &Client) -> Try {
    // 伺服器剛開的時候，管錢的插件可能還沒好，點了也賣不掉。看得到餘額再說
    if have().is_none() { return Ok(()); }
    let mut did = Ok(());
    for n in 0..CROPS.len() { did = did.and(crop(bot, n).await); }
    did
}
async fn crop(bot: &Client, n: usize) -> Try {
    let (what, hall, keep, lot) = CROPS[n];
    let name = boxes::name(what);
    if SEEN.lock().unwrap()[n].is_some_and(|t| t.elapsed() < AGAIN) { return Ok(()); }
    let count = || act::count(bot, &vec![what].into());
    let more = extra(count()? + boxes::holds(&name), keep, lot);
    if more == 0 { return Ok(()); }
    // 身上留兩格空的，不夠裝就下次再賣
    let need = (more - count()?).min((act::room(bot)? as i32 - 2).max(0) * 64);
    if need > 0 && let Some(all) = build::boxes(bot)? { boxes::get(bot, &all, &[(name.clone(), need)].into()).await?; }
    let had = count()?;
    let stop = (had - more).max(0);
    if had <= stop { return Ok(()); }
    let begin = have();
    let did = trade(bot, hall, &[what], lot, |_| Ok(Some(count()? - stop).filter(|&n| n > 0))).await;
    shut(bot).await;
    let left = count()?;
    if left > stop { SEEN.lock().unwrap()[n] = Some(std::time::Instant::now()); }
    if left < had {
        println!("        {name} 賣了 {} 個，金幣 {begin:.2?} → {:.2?}", had - left, have());
        crate::trace::mark(&format!("賣掉多的{} {} 個", match what { ItemKind::Wheat => "小麥", ItemKind::HayBlock => "乾草塊", ItemKind::Andesite => "安山岩", ItemKind::Cod => "鱈魚", ItemKind::Salmon => "鮭魚", ItemKind::Pufferfish => "河豚", ItemKind::TropicalFish => "熱帶魚", ItemKind::Beef => "牛肉", ItemKind::Porkchop => "豬肉", ItemKind::Mutton => "羊肉", ItemKind::Chicken => "雞肉", ItemKind::Carrot => "胡蘿蔔", ItemKind::Potato => "馬鈴薯", ItemKind::Bread => "麵包", ItemKind::PolishedGranite => "磨製花崗岩", ItemKind::RawCopperBlock => "粗銅方塊", _ => "熟牛肉" }, had - left));
    }
    did
}
/// 開商店一批一批賣。more 看價錢說還要賣幾個，None 是賣夠了。每一步都認字，不認格子的位置，才不會點成購買。最多 40 批
async fn trade(bot: &Client, hall: &str, goods: &[ItemKind], cap: i32, more: impl Fn(f64) -> Try<Option<i32>>) -> Try {
    let count = |k: ItemKind| act::count(bot, &vec![k].into());
    for _ in 0..40 {
        // 什麼都沒有了就不用再開
        if goods.iter().try_fold(0, |n, &k| azalea::Result::Ok(n + count(k)?))? == 0 || more(1.)?.is_none() { return Ok(()); }
        shut(bot).await;
        crate::ticket::run(bot, "/ds shop");
        let n = slot(bot, |i| says(i, hall)).await?;
        bot.get_container()?.left_click(n);
        // 一館有好幾頁，點自己背包裡的東西會跳到有它的那一頁
        let there = |i: &ItemStack| goods.contains(&i.kind()) && quote(&lore(i)).is_some();
        slot(bot, |i| quote(&lore(i)).is_some()).await?;
        bot.wait_ticks(5).await;
        let page = bot.get_container()?.menu()?.slots();
        let split = page.len().saturating_sub(36);
        if !page[..split].iter().any(there) && let Some(n) = page[split..].iter().position(|i| goods.contains(&i.kind())) { bot.get_container()?.left_click(split + n); }
        // 農場品商店會輪替。真的發生過：12 月 31 日整天都沒有收小麥和乾草塊，每半小時印一整頁
        if find(bot, there).await?.is_none() { return Err(format!("{hall}現在沒有收 {}", goods.iter().map(|&k| boxes::name(k)).collect::<Vec<_>>().join("、")).into()); }
        bot.wait_ticks(5).await; // 等每一格都送來
        let shop = bot.get_container()?.menu()?.slots();
        learn(&shop[..shop.len().saturating_sub(36)]);
        let mut all = vec![];
        for &k in goods { if let Some((at, q)) = shop[..shop.len().saturating_sub(36)].iter().enumerate().find_map(|(n, i)| if i.kind() == k { Some((n, quote(&lore(i))?)) } else { None }) { all.push((k, count(k)?, q, at)); } }
        let Some(k) = best(&all.iter().map(|a| (a.0, a.1, a.2)).collect::<Vec<_>>(), if short().is_some() { LOW } else { CALM }) else {
            for a in all.iter().filter(|a| a.1 > 0) { println!("        {} 現在一個 {:.2}，比平常低 {:.0}%，先不賣", boxes::name(a.0), a.2.0, -a.2.1); }
            return Ok(());
        };
        let &(_, had, (price, _), at) = all.iter().find(|a| a.0 == k).unwrap();
        let Some(want) = more(price)? else { return Ok(()) };
        let many = lot(had, want, cap);
        bot.get_container()?.left_click(at);
        let n = slot(bot, |i| i.kind() == k && i.count() == many && says(i, "販售背包內全部") && !says(i, "購買")).await?;
        crate::claim::listen();
        bot.get_container()?.left_click(n);
        // 賣掉了才往下，沒少就是沒賣成，不要一直點
        for _ in 0..60 { bot.wait_ticks(1).await; if count(k)? < had { break; } }
        let sold = had - count(k)?;
        let said = crate::claim::heard();
        if sold <= 0 {
            for l in said { println!("          伺服器：{l}"); } 
            return Err("點了販售，東西沒有少".into());
        }
        println!("        賣掉 {sold} 個 {}，標價一個 {price:.2}", boxes::name(k));
        earn(&boxes::name(k), sold, price * sold as f64);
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
        assert_eq!(best(&[(g, 5, (18.6, 30.)), (d, 5, (19.1, 20.))], LOW), Some(d));
        assert_eq!(best(&[(g, 5, (18.6, 30.)), (d, 0, (19.1, 20.))], LOW), Some(g));
        assert_eq!(best(&[(g, 5, (8., -45.)), (d, 5, (7., -41.))], LOW), None);
        assert_eq!((best(&[(g, 5, (14., -30.))], LOW), best(&[(g, 5, (14., -30.))], CALM)), (Some(g), None), "不急的時候等價錢回來");
        assert_eq!((lot(50, 56, LOT), lot(50, 2, LOT), lot(5, 56, LOT), lot(1, 1, LOT), lot(300, 200, 64)), (16, 2, 4, 1, 64));
        assert_eq!((extra(256, 256, 64), extra(310, 256, 64), extra(320, 256, 64), extra(1367, 256, 64), extra(79, 64, 16), extra(756, 64, 16)), (0, 0, 64, 1111, 0, 692), "該留的留著，多出一批才賣");
    }
    /// 花崗岩先磨過再賣；成品跌太多、太久沒看價錢、或原料比較值錢就不合成。粗銅商店不收，壓成方塊才賣
    #[test]
    fn refines_what_sells_better() {
        let (g, c) = (("granite", "polished_granite", 4, 4), ("raw_copper", "raw_copper_block", 9, 1));
        let now = "granite 18.71 34.15 1000\npolished_granite 52.68 87.63 1000\nraw_copper_block 48.49 -23.88 1000\n";
        assert_eq!((worth(now, g, 1500), worth(now, c, 1500), worth(now, g, 9000), worth("", g, 1500)), (true, false, false, false));
        assert!(worth("raw_copper_block 60.1 -5 1000\n", c, 1500), "價格回來就壓");
        assert!(!worth("granite 18.71 34.15 1000\npolished_granite 15 -10 1000\n", g, 1500), "直接賣比較好");
        // 做得出來，也都有地方賣
        for (raw, made, n, out) in REFINE {
            let plan = crate::stock::plan(&[(boxes::name(made), out * 3)].into(), &[(boxes::name(raw), n * 3)].into());
            assert!(plan.lack.is_empty() && plan.make.iter().map(|a| (a.0.to_string(), a.1)).collect::<Vec<_>>() == [(boxes::name(made), out * 3)], "{made:?}：{plan:?}");
            assert!(CROPS.iter().any(|c| c.0 == made && c.1 == SHOP), "{made:?}");
        }
        assert_eq!(extra(525, CROPS[14].2, CROPS[14].3), 333, "麵包留 192 個");
    }
    /// 神話套裝四件一共 180,400，買過的不再算；標價讀得懂
    #[test]
    fn saves_for_the_suit() {
        let paid = |all: &[&str]| rest(&all.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!((paid(&[]), paid(&["無極星神鎧胸甲"]), paid(&SUIT.map(|a| a.0))), (180_400., 123_200., 0.));
        let line = |s: &str| vec!["【玩家進階防具 ▸ 神話創世】".to_string(), s.to_string()];
        assert_eq!((costs(&line("購買：1,600.14")), costs(&line("購買：11.01 ⬇31.20%")), costs(&line("出售：3"))), (Some(1600.14), Some(11.01), None));
        assert_eq!((tag(&line("▸ 售價：39,600 金幣")), tag(&line("» 左鍵點擊立即購買"))), (Some(39_600.), None));
    }
    /// 剛看過才算有貨；馬鈴薯不會跟烤馬鈴薯搞混
    #[test]
    fn buys_seeds_only_when_on_the_shelf() {
        assert!(allowed("bookshelf\r\n", "bookshelf") && !allowed("", "bookshelf") && !allowed("bookshelf2", "bookshelf"));
        let seen = "baked_potato 5.1 0 1000\ncarrot 3.2 -4 1000\n";
        assert_eq!((fresh(seen, "carrot", 1599), fresh(seen, "carrot", 1600), fresh(seen, "potato", 1500), fresh("", "carrot", 0)), (true, false, false, false));
    }
    #[test]
    fn reads_the_balance() {
        assert_eq!(balance("所在 RPG ┃ 延遲 25ms ┃ 餘額 2,655\n2026/12/27 ┃ 06:07"), Some(2655.));
        assert_eq!((balance("餘額：3,225.97"), balance("餘額 1"), balance("延遲 25ms")), (Some(3225.97), Some(1.), None));
        assert_eq!((gap(Some(100.), 134.5), gap(Some(200.), 134.5), gap(None, 5.)), (Some(34.5), None, None));
    }
}
