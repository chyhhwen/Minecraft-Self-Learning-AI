//! 搬到新家以後，回家要做的事：看房子有沒有壞、東西分類放好、照設計圖修好或加蓋、做裝備、休息，再出門。
//! 完成過任務才會想下一樣要加什麼，而且上一樣蓋好了才想
use crate::{act::{self, Try}, boxes, build, go, home, mood::{self, Mood}, see::{self, Fence}};
use azalea::{WalkDirection, prelude::*};
use azalea::registry::builtin::{BlockKind, ItemKind};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

/// 上次加蓋以後完成了幾個任務。裝備齊了以後，AI 選的任務幾乎都用不到，
/// 所以整理完一次田、用魔法打贏一次、做完一趟黑曜石也算。真的發生過：40 分鐘都在巡邏和種田，回家七次都沒想到要蓋門
pub static TASKS: AtomicU32 = AtomicU32::new(0);
/// 一趟回家最多蓋幾秒：裝備齊了，和還沒齊
const BUILD: (u64, u64) = (300, 60);
/// 出門以後最多花幾秒砍蓋房子的木頭，和一次最多砍幾根。最少砍 8 根，免得一直跑
const CHOP: (u64, i32) = (90, 16);

/// 在新家裡把該做的做完。回傳還缺幾根原木
pub async fn settle(bot: &Client) -> Try<i32> {
    act::unbury(bot).await?;
    build::inspect(bot).await?;
    if let Err(e) = boxes::store(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        放東西沒弄完：{e}"); }
    let tasks = TASKS.load(Relaxed);
    // 裝備齊了就沒有什麼任務可以做，蓋東西就是正事，不用等
    if (tasks > 0 || act::lacks(bot)?.is_empty()) && let Some((what, why)) = build::plan_next(bot)? {
        TASKS.store(0, Relaxed);
        println!("        完成了 {tasks} 個任務，接下來加蓋：{what}。{why}");
        mood::tell(bot, format!("接下來要蓋{what}，{why}"));
    }
    let logs = match prepare(bot).await { Ok(n) => n, Err(e) => { println!("        材料沒準備好：{e}"); 0 } };
    if build::ready(bot)? {
        let done = build::work(bot, if act::lacks(bot)?.is_empty() { BUILD.0 } else { BUILD.1 }).await;
        build::remember(bot)?;
        if let Err(e) = done { println!("        蓋到一半：{e}"); }
    }
    if let Some(table) = build::table() {
        go_to(bot, table).await?;
        if BlockKind::from(act::block(bot, table)?) == BlockKind::CraftingTable {
            if !act::has_axe(bot)? && let Err(e) = axe(bot).await { println!("        斧頭沒做成：{e}"); }
            // 不缺吃的時候留兩個小麥餵動物
            let bread = (act::count(bot, &ItemKind::Wheat.into())? - if act::has_food(bot) { 2 } else { 0 }) / 3;
            if bread > 0 { match build::make(bot, "bread", bread).await { Ok(()) => println!("        做好 {bread} 個麵包"), Err(e) => println!("        麵包沒做成：{e}") } }
            if let Err(e) = act::upgrade(bot, table).await { println!("        鑽石裝沒做成：{e}"); }
            match crate::nether::tools(bot).await { Ok(did) if did.is_empty() => {} Ok(did) => println!("        做好{}", did.join("、")), Err(e) => println!("        進地獄的工具沒做成：{e}") }
        }
    }
    // 蓋完把剩的材料放回去。真的發生過：拿出來的木頭一直帶著，背包滿了，挖到的東西撿不起來
    if let Err(e) = boxes::store(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        剩的材料沒放完：{e}"); }
    // 大田出門才種，種子要帶夠。真的發生過：種子都在箱子裡，48 株只種了 31 株
    if build::field().is_some() && act::count(bot, &ItemKind::WheatSeeds.into())? < crate::farm::BIG && boxes::holds("wheat_seeds") > 0
        && let Err(e) = boxes::some(bot, &build::boxes(bot)?.unwrap_or_default(), "wheat_seeds", 1).await { println!("        拿不出種子：{e}"); }
    // 沒受傷也不餓就不用休息
    if bot.health()? < *crate::MOST.lock().unwrap() - 1. || bot.hunger()?.food < 18 && act::has_food(bot) { act::mend(bot).await?; }
    Ok(logs)
}
/// 站在工作台前面做一把石斧，砍樹快很多
async fn axe(bot: &Client) -> Try {
    if act::count(bot, &vec![ItemKind::Cobblestone].into())? < 3 { return Ok(()); }
    if act::count(bot, &vec![ItemKind::Stick].into())? < 2 {
        if act::count(bot, &vec![ItemKind::OakPlanks].into())? < 2 { build::make(bot, "oak_planks", 4).await?; }
        build::make(bot, "stick", 2).await?;
    }
    build::make(bot, "stone_axe", 1).await
}
/// 走到家具前面
async fn go_to(bot: &Client, what: azalea::BlockPos) -> Try {
    let front = what.south(1);
    build::cross(bot, front).await?;
    if see::block_at(bot.position()?) != front { go::travel(bot, front, true).await?; }
    Ok(())
}

/// 還缺幾個：柵欄、柵欄門、火把、半磚、木板、原木各要幾個，算出要先做幾片木板、幾根木棒、另外要幾根原木
fn budget(need: impl Fn(&str) -> i32, planks: i32, sticks: i32) -> (i32, i32, i32) {
    let crafts = (need("oak_fence") + 2) / 3;
    let gates = need("oak_fence_gate");
    let stick = crafts * 2 + gates * 4 + (need("torch") + 3) / 4;
    let short = (stick - sticks).max(0);
    let plank = crafts * 4 + gates * 2 + need("oak_planks") + (short + 3) / 4 * 2;
    (plank, stick, need("oak_log") + ((plank - planks).max(0) + 3) / 4)
}

/// 缺的這些要先做出來的話，得從箱子拿哪些原料。用不到的不拿：全部拿出來再放回去要多花 20 秒
fn raw(need: &BTreeMap<String, i32>) -> Vec<&'static str> {
    let any = |f: fn(&str) -> bool| need.keys().any(|k| f(k));
    let mut all = vec![];
    if any(|k| k.starts_with("oak_") || ["torch", "chest", "barrel", "ladder", "crafting_table"].contains(&k)) { all.extend(["oak_log", "oak_planks", "stick"]); }
    if any(|k| k == "torch") { all.extend(["coal", "charcoal"]); }
    if any(|k| k.starts_with("cobblestone") || k == "furnace") { all.push("cobblestone"); }
    all.retain(|k| !need.contains_key(*k));
    all
}
/// 從箱子拿材料，做得出來的先做好。回傳還缺幾根原木
async fn prepare(bot: &Client) -> Try<i32> {
    let need = build::lacking(bot)?;
    if need.is_empty() { return Ok(0); }
    println!("        還缺：{}", need.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join("、"));
    let all = build::boxes(bot)?.unwrap_or_default();
    let of = |k: ItemKind| act::count(bot, &vec![k].into());
    // 只拿用得到的份量，全部拿出來背包會沒有地方放做好的東西
    let logs = budget(|k| need.get(k).copied().unwrap_or(0), of(ItemKind::OakPlanks)?, of(ItemKind::Stick)?).2;
    for k in need.keys().map(|k| k.as_str()).chain(raw(&need)) {
        let n = if k == "oak_log" { logs } else { need.get(k).copied().unwrap_or(64) };
        if n > 0 && boxes::holds(k) > 0 && let Err(e) = boxes::some(bot, &all, k, (n as usize).div_ceil(64) + 1).await { println!("        拿不出 {k}：{e}"); }
    }
    let need = build::lacking(bot)?;
    // 原木和木板要算總共要放幾個，不然會把留給柱子的原木也做成木板
    let posts = build::needing(bot, "oak_log")?;
    let boards = build::needing(bot, "oak_planks")?;
    let n = |k: &str| match k { "oak_log" => posts, "oak_planks" => boards, _ => need.get(k).copied().unwrap_or(0) };
    let (plank, stick, logs) = budget(n, of(ItemKind::OakPlanks)?, of(ItemKind::Stick)?);
    let had = of(ItemKind::OakLog)?;
    if let Some(table) = build::table() && plank + stick + n("cobblestone_slab") > 0 {
        go_to(bot, table).await?;
        // 要直接拿來蓋的原木留著，其他的才做成木板
        let planks = plank.min(of(ItemKind::OakPlanks)? + (had - n("oak_log")).max(0) * 4);
        for (k, want) in [("oak_planks", planks), ("stick", stick), ("oak_fence_gate", n("oak_fence_gate")), ("oak_fence", n("oak_fence")), ("torch", n("torch")), ("cobblestone_slab", n("cobblestone_slab"))] {
            let Ok(kind) = k.parse::<ItemKind>() else { continue };
            // lacking 是還缺的，加上已經有的才是要做到幾個
            let goal = if ["oak_planks", "stick"].contains(&k) { want } else if want > 0 { of(kind)? + want } else { 0 };
            if goal > of(kind)? && let Err(e) = build::make(bot, k, goal).await { println!("        {k} 沒做夠：{e}"); }
        }
    }
    Ok((logs - had).max(0))
}

/// 出門以後順便砍蓋房子要的木頭。裝備齊了才砍
pub async fn chop(bot: &Client, logs: i32) -> Try {
    if logs <= 0 || !act::lacks(bot)?.is_empty() { return Ok(()); }
    let fence = Fence { lit: crate::light::load(), farms: crate::farm::load(), ..Default::default() };
    let want = act::count(bot, &vec![ItemKind::OakLog].into())? + logs.clamp(8, CHOP.1);
    println!("        蓋房子還缺 {logs} 根原木，先砍到身上有 {want} 根");
    mood::tell(bot, format!("還缺 {logs} 根木頭，去砍一點"));
    match tokio::time::timeout(Duration::from_secs(CHOP.0), home::gather(bot, &fence, BlockKind::OakLog, ItemKind::OakLog, want)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => println!("        沒砍夠：{e}"),
        Err(_) => println!("        砍了 {} 秒，剩下的下次再砍", CHOP.0),
    }
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    act::halt(bot, see::block_at(bot.position()?)).await.or(Ok(())) // 斜坡上停不穩沒關係
}

/// 房子的樣子跟上次離開時比：多壞了 n 塊、變高、被換掉
pub fn react(bot: &Client, broken: usize, taller: i32, changed: usize) {
    if broken >= 150 { println!("        家不見了，少了 {broken} 塊"); mood::say(bot, Mood::Gone); }
    else if broken > 0 { println!("        家破了 {broken} 塊"); mood::say(bot, Mood::Broken); }
    if taller > 0 { println!("        屋頂上面多了東西，高了 {taller} 格"); mood::say(bot, Mood::Taller); }
    if changed > 0 { println!("        有 {changed} 塊被換成別的，或放了別人的箱子，不拆"); mood::say(bot, Mood::Changed); }
    if broken == 0 && taller == 0 && changed == 0 { mood::say(bot, Mood::Home); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts_the_wood() {
        // 養動物的柵欄：39 個柵欄、2 個門、6 根原木、6 支火把
        let need = |k: &str| match k { "oak_fence" => 39, "oak_fence_gate" => 2, "oak_log" => 6, "torch" => 6, _ => 0 };
        assert_eq!(budget(need, 0, 0), (74, 36, 25));
        assert_eq!(budget(need, 200, 64).2, 6, "木板夠了，只要柱子用的原木");
        assert_eq!(budget(|_| 0, 0, 0), (0, 0, 0));
    }
    /// 真的發生過：只缺安山岩和草，每次回家都把木頭、煤、石頭全部拿出來再放回去
    #[test]
    fn takes_only_what_it_uses() {
        let raw = |need: &[&str]| raw(&need.iter().map(|k| (k.to_string(), 1)).collect());
        assert!(raw(&["andesite", "short_grass"]).is_empty());
        assert_eq!(raw(&["torch"]), ["oak_log", "oak_planks", "stick", "coal", "charcoal"]);
        assert_eq!(raw(&["oak_log", "cobblestone_slab"]), ["oak_planks", "stick", "cobblestone"]);
    }
}
