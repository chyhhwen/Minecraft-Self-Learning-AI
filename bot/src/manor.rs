//! 搬到新家以後，回家要做的事：看房子有沒有壞、東西分類放好、照設計圖修好或加蓋、做裝備、休息，再出門。
//! 上一樣蓋好了，就想下一樣要加什麼
use crate::{act::{self, Try}, boxes, build, farm::Farmer, go, home, mood::{self, Mood}, nether::Miner, see::{self, Fence}, stock::{self, Pile}};
use mc_self_learn::life::{self, Life};
use azalea::{WalkDirection, prelude::*};
use azalea::registry::builtin::{BlockKind, ItemKind};
use std::time::Duration;

/// 一趟回家最多蓋幾秒：裝備齊了，和還沒齊
const BUILD: (u64, u64) = (300, 60);
/// 砍蓋房子的木頭或挖沙子，一次最多花幾秒，砍幾根
const CHOP: (u64, i32) = (300, 64);

/// 上一樣蓋好了，就想下一樣
async fn dream(bot: &Client) -> Try {
    let Some((what, why)) = build::plan_next(bot).await? else { return Ok(()) };
    println!("        接下來加蓋：{what}。{why}");
    mood::tell(bot, format!("接下來要蓋{what}，{why}"));
    Ok(())
}
/// 在新家裡把該做的做完
pub async fn settle(bot: &Client) -> Try {
    act::unbury(bot).await?;
    build::inspect(bot).await?;
    // 缺錢的話，挖回來的先賣掉再放箱子
    if let Err(e) = crate::coin::sell(bot).await { println!("        沒賣成：{e}"); }
    if let Err(e) = boxes::store(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        放東西沒弄完：{e}"); }
    if let Err(e) = litter(bot).await { println!("        落葉沒丟掉：{e}"); }
    // 背包空出來了才拿得到
    if let Err(e) = crate::hell::redeem(bot).await { println!("        寄放的沒拿回來：{e}"); }
    if let Err(e) = act::wear(bot, see::block_at(bot.position()?)).await { println!("        沒穿好：{e}"); }
    dream(bot).await?;
    if let Err(e) = prepare(bot).await { println!("        材料沒準備好：{e}"); }
    if let Err(e) = pad(bot).await { println!("        墊腳的沒拿到：{e}"); }
    if build::ready(bot)? {
        let done = build::work(bot, if act::lacks(bot)?.is_empty() { BUILD.0 } else { BUILD.1 }).await;
        build::remember(bot)?;
        if let Err(e) = done { println!("        蓋到一半：{e}"); }
        // 在城裡蓋完，人在外面，傳送回來比較快
        if !build::indoors(see::block_at(bot.position()?)) { home::warp(bot).await?; }
        dream(bot).await?; // 先想好，出門才知道要帶什麼回來
    }
    let lack = tally(&build::todo_now(bot)?, &stock::with(&stock::bag(bot)?, &boxes::all())).2;
    if let Err(e) = kiln(bot, lack.get("glass").copied().unwrap_or(0)).await { println!("        熔爐：{e}"); }
    // 要去挖蓋東西的石頭，鎬要帶夠
    if (lack.keys().any(|k| k.contains("cobble")) || crate::coin::short().is_some()) && let Err(e) = craft(bot, &[("stone_pickaxe".to_string(), PICKS as i32)].into()).await { println!("        石鎬沒帶夠：{e}"); }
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
    if let Err(e) = pad(bot).await { println!("        墊腳的沒拿到：{e}"); }
    // 大田出門才種，種子要帶夠。真的發生過：種子都在箱子裡，48 株只種了 31 株
    if !build::fields().is_empty() && act::count(bot, &ItemKind::WheatSeeds.into())? < crate::farm::BIG && boxes::holds("wheat_seeds") > 0
        && let Err(e) = boxes::some(bot, &build::boxes(bot)?.unwrap_or_default(), "wheat_seeds", 1).await { println!("        拿不出種子：{e}"); }
    // 真的發生過：鋤頭收進箱子以後沒人拿出來，大田一直沒翻土
    if !build::fields().is_empty() && act::count(bot, &crate::farm::HOES.to_vec().into())? == 0
        && let Some(hoe) = crate::farm::HOES.iter().map(|&k| boxes::name(k)).find(|n| boxes::holds(n) > 0)
        && let Err(e) = boxes::some(bot, &build::boxes(bot)?.unwrap_or_default(), &hoe, 1).await { println!("        拿不出鋤頭：{e}"); }
    // 沒受傷也不餓就不用休息
    if bot.health()? < *crate::MOST.lock().unwrap() - 1. || bot.hunger()?.food < 18 && act::has_food(bot) { act::mend(bot).await?; }
    Ok(())
}
/// 墊腳和補牆的，照這個順序拿。地獄石蓋房子用不到，先用掉
const PADS: [&str; 4] = ["netherrack", "dirt", "cobblestone", "cobbled_deepslate"];
/// 身上要帶幾塊墊腳的
const PAD: i32 = 64;
/// 箱子和身上的墊腳方塊太少的話，還要去挖幾個圓石
fn thin(have: &Pile) -> i32 { if PADS.iter().filter_map(|k| have.get(*k)).sum::<i32>() < PAD { 2 * PAD } else { 0 } }
/// 箱子裡太多的東西，和總共要留幾個。使用者決定的：種子留 512 顆，落葉全丟
const PILES: [(ItemKind, i32); 2] = [(ItemKind::LeafLitter, 0), (ItemKind::WheatSeeds, 512)];
/// 背包裡的 stacks 丟哪幾格，丟完總共還有 keep 個以上。there 是箱子裡有幾個
fn extra(stacks: &[(usize, i32)], there: i32, keep: i32) -> Vec<usize> {
    let mut spare = there + stacks.iter().map(|s| s.1).sum::<i32>() - keep;
    stacks.iter().filter(|s| { let ok = s.1 <= spare; if ok { spare -= s.1; } ok }).map(|s| s.0).collect()
}
/// 太多的拿出來丟進伺服器的垃圾桶，一輪最多一背包，回家一次最多 10 輪。
/// 真的發生過：一千多片落葉和兩千多顆種子佔滿箱子，背包也滿了，連石鎬都做不出來
async fn litter(bot: &Client) -> Try {
    for _ in 0..10 { if !clear(bot).await? { break; } }
    Ok(())
}
/// 丟一輪，回傳有沒有丟
async fn clear(bot: &Client) -> Try<bool> {
    let mut did = false;
    for (kind, keep) in PILES {
        let name = boxes::name(kind);
        let more = boxes::holds(&name) + act::count(bot, &vec![kind].into())? - keep;
        if more < 64 { continue; }
        let slots = act::room(bot)?.saturating_sub(2).min(more as usize / 64);
        if slots > 0 && boxes::holds(&name) > 0 { boxes::some(bot, &build::boxes(bot)?.ok_or("沒有箱子")?, &name, slots).await?; }
        let menu = bot.menu()?;
        // 有自己名字的是伺服器的特殊東西，不丟
        let stacks: Vec<(usize, i32)> = menu.player_slots_range().enumerate().filter_map(|(n, i)| menu.slot(i).filter(|s| s.kind() == kind && crate::menu::title(s).is_none()).map(|s| (n, s.count()))).collect();
        let junk: Vec<(usize, ItemKind)> = extra(&stacks, boxes::holds(&name), keep).into_iter().map(|n| (n, kind)).collect();
        if junk.is_empty() { continue; }
        if !act::bin(bot, &junk).await? { return Err("垃圾桶打不開".into()); }
        did = true;
        println!("        太多的 {name} 丟了 {} 格，箱子和身上還有 {} 個", junk.len(), boxes::holds(&name) + act::count(bot, &vec![kind].into())?);
    }
    Ok(did)
}
/// 帶一疊墊腳的。真的發生過：圓石全蓋進小屋，身上一塊都沒有，爬不上去，5 分鐘做了 0 件，狩獵也一直去不成
async fn pad(bot: &Client) -> Try {
    if act::count(bot, &act::filler())? >= PAD { return Ok(()); }
    let Some(k) = PADS.iter().max_by_key(|k| boxes::holds(k).min(PAD)).filter(|k| boxes::holds(k) > 0) else { return Ok(()) };
    boxes::some(bot, &build::boxes(bot)?.unwrap_or_default(), k, 1).await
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

/// 一趟回家最多先備好幾塊的材料。5 分鐘大約放得完這麼多，再多背包會塞滿
const BATCH: i32 = 320;
/// 出門帶幾把石鎬。一把挖 131 塊
pub const PICKS: usize = 4;
/// 從箱子拿材料，做得出來的先做好
async fn prepare(bot: &Client) -> Try {
    let bag = stock::bag(bot)?;
    let have = stock::with(&bag, &boxes::all());
    let all = build::todo_now(bot)?;
    let need = stock::afford(all.iter().map(|k| k.as_str()), &have, BATCH);
    if need.is_empty() { return Ok(()); }
    println!("        還差 {} 塊，這趟先準備：{}", all.len(), need.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join("、"));
    craft(bot, &need).await
}
/// 把 need 湊齊帶在身上：先從箱子拿原料，再照配方一樣一樣做
pub async fn craft(bot: &Client, need: &Pile) -> Try {
    let bag = stock::bag(bot)?;
    let plan = stock::plan(need, &stock::with(&bag, &boxes::all()));
    let short: Pile = plan.take.iter().map(|(k, n)| (k.clone(), n - bag.get(k).copied().unwrap_or(0))).filter(|a| a.1 > 0).collect();
    if !short.is_empty() { boxes::get(bot, &build::boxes(bot)?.unwrap_or_default(), &short).await?; }
    if plan.make.is_empty() { return Ok(()); }
    go_to(bot, build::table().ok_or("沒有工作台")?).await?;
    for (k, n) in plan.make { if let Err(e) = stock::make(bot, k, n).await { println!("        {k} 沒做夠：{e}"); } }
    Ok(())
}
/// 用主屋的熔爐燒玻璃：這趟放進去，下次回家再拿，人不用等。sand 是還缺幾塊玻璃
async fn kiln(bot: &Client, sand: i32) -> Try {
    let Some(at) = build::table().map(|t| t.east(1)) else { return Ok(()) };
    if BlockKind::from(act::block(bot, at)?) != BlockKind::Furnace { return Ok(()); }
    // 什麼都沒在燒、也沒有要燒的，就不用過去
    let lit = act::block(bot, at)?.to_trait().property_map().get("lit").is_some_and(|v| *v == "true");
    let have = stock::with(&stock::bag(bot)?, &boxes::all());
    let of = |k: &str| have.get(k).copied().unwrap_or(0);
    let n = sand.min(of("sand")).min(64);
    let fuel = (n + 7) / 8;
    let baking = std::fs::exists(BAKING)?;
    if !baking && (n < 1 || of("coal") < fuel) || lit { return Ok(()); }
    if n > 0 && of("coal") >= fuel { boxes::get(bot, &build::boxes(bot)?.unwrap_or_default(), &[("sand".to_string(), n), ("coal".to_string(), fuel)].into()).await?; }
    go_to(bot, at).await?;
    let left = act::bake(bot, at, ItemKind::Sand, if of("coal") >= fuel { n } else { 0 }, fuel).await?;
    if left > 0 { std::fs::write(BAKING, format!("{left}\n"))?; println!("        放了 {left} 個沙子進熔爐，下次回家拿玻璃"); } else { let _ = std::fs::remove_file(BAKING); }
    Ok(())
}
/// 熔爐裡放著幾個沙子在燒
const BAKING: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/baking.txt");

/// 砍蓋房子要的橡木，還缺 n 根
pub async fn chop(bot: &Client, n: i32) -> Try {
    let fence = Fence { lit: crate::light::load(), farms: crate::farm::load(), ..Default::default() };
    let want = act::count(bot, &vec![ItemKind::OakLog].into())? + n.min(CHOP.1);
    println!("        砍蓋房子的木頭，砍到身上有 {want} 根");
    match tokio::time::timeout(Duration::from_secs(CHOP.0), home::gather(bot, &fence, BlockKind::OakLog, ItemKind::OakLog, want)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => println!("        沒砍夠：{e}"),
        Err(_) => println!("        砍了 {} 秒，剩下的下次再砍", CHOP.0),
    }
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    act::halt(bot, see::block_at(bot.position()?)).await.or(Ok(())) // 斜坡上停不穩沒關係
}

/// 去附近挖沙子，燒玻璃用
pub async fn sand(bot: &Client) -> Try {
    let fence = Fence { lit: crate::light::load(), farms: crate::farm::load(), ..Default::default() };
    let want = act::count(bot, &vec![ItemKind::Sand].into())? + SAND;
    println!("        挖沙子，要燒玻璃");
    let did = tokio::time::timeout(Duration::from_secs(CHOP.0), home::gather(bot, &fence, BlockKind::Sand, ItemKind::Sand, want)).await;
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    let _ = act::halt(bot, see::block_at(bot.position()?)).await;
    did.unwrap_or_else(|_| Err("時間到了還沒挖夠".into()))
}
/// 一次挖幾個沙子
const SAND: i32 = 32;

/// 家和田的近況。離遠了看不到，所以記著最後一次在附近看到的
#[derive(Default)]
pub struct Ledger { need: Vec<String>, boxes: Pile, out: u32, ripe: u32, crops: u32, /** 還缺哪些原料 */ pub lack: Pile }
impl Ledger {
    pub fn new() -> Ledger { Ledger { boxes: boxes::all(), ..Default::default() } }
    /// 剛從家裡出來，箱子裡的東西會變
    pub fn left(&mut self, bot: &Client, farmer: &Farmer, now: u32) -> Try { (self.boxes, self.out) = (boxes::all(), now); self.look(bot, farmer) }
    fn look(&mut self, bot: &Client, farmer: &Farmer) -> Try {
        self.need = build::todo_now(bot)?;
        (self.ripe, self.crops) = farmer.tally(bot)?;
        Ok(())
    }
    /// AI 選下一件事要知道的。fresh 是再往外走看得到幾個新的區塊
    pub fn life(&mut self, bot: &Client, farmer: &Farmer, miner: &Miner, fresh: u32, now: u32) -> Try<Life> {
        let me = see::block_at(bot.position()?);
        let home = build::door();
        let far = home.map_or(0, |h| crate::nether::apart(h, me));
        if home.is_some() && far <= life::NEAR && !miner.busy(now) { self.look(bot, farmer)?; }
        let have = stock::with(&stock::bag(bot)?, &self.boxes);
        let (left, ready, mut lack) = tally(&self.need, &have);
        let more = thin(&have);
        if more > 0 { *lack.entry("cobblestone".into()).or_default() += more; }
        // 背包滿了也不要把還缺的丟掉
        *stock::WANT.lock().unwrap() = lack.keys().filter_map(|k| if k == "glass" { "sand" } else { k }.parse().ok()).chain(crate::coin::GOODS.into_iter().filter(|_| crate::coin::short().is_some())).collect();
        self.lack = lack;
        let raw = |k: &str| self.lack.get(k).copied().unwrap_or(0) as u32;
        let glass = have.get("obsidian").copied().unwrap_or(0);
        let n = |k: ItemKind| act::count(bot, &k.into()).map(|n| n as u32);
        Ok(Life {
            far, out: if home.is_some() { now - self.out.min(now) } else { 0 }, stay: 0,
            left, ready,
            lack: [raw("oak_log"), raw("cobblestone") + raw("cobbled_deepslate") + if crate::coin::short().is_some() { crate::coin::HAUL as u32 } else { 0 }, if build::planned("地獄傳送門") { 0 } else { (crate::nether::FRAME - glass).max(0) as u32 }],
            meals: act::count(bot, &act::food())? as u32, wheat: n(ItemKind::Wheat)?, seeds: n(ItemKind::WheatSeeds)?,
            ripe: self.ripe, crops: self.crops, fresh, delve: miner.ready(bot, now, me)?, deep: miner.busy(now),
        })
    }
}
/// 還差幾塊、其中手上的材料做得出幾塊、還缺哪些原料。不知道去哪裡拿原料的，有材料才算
fn tally(need: &[String], have: &Pile) -> (u32, u32, Pile) {
    let ready: i32 = stock::afford(need.iter().map(|k| k.as_str()), have, i32::MAX).values().sum();
    let (mut sure, mut rest) = (Pile::new(), Pile::new());
    for k in need { *if stock::common(k) { &mut sure } else { &mut rest }.entry(k.clone()).or_default() += 1; }
    let mut lack = stock::plan(&sure, have).lack;
    // 窗戶要的玻璃和填地的土也留意，沒有也不擋著蓋別的
    let more = stock::plan(&rest, have).lack;
    for k in ["glass", "dirt"] { if let Some(&n) = more.get(k) { lack.insert(k.into(), n); } }
    let some = stock::afford(need.iter().filter(|k| !stock::common(k)).map(|k| k.as_str()), have, i32::MAX).values().sum::<i32>();
    ((sure.values().sum::<i32>() + some) as u32, ready as u32, lack)
}
impl Ledger {
    /// 缺得比較多的那種石頭，和缺幾個。缺錢的話去石頭那層，花崗岩和閃長岩都在那裡
    pub fn rock(&self) -> Option<(ItemKind, i32)> {
        if crate::coin::short().is_some() { return Some((ItemKind::Cobblestone, crate::coin::HAUL.max(self.lack.get("cobblestone").copied().unwrap_or(0)))); }
        [("cobblestone", ItemKind::Cobblestone), ("cobbled_deepslate", ItemKind::CobbledDeepslate)].into_iter().filter_map(|(k, i)| Some((i, *self.lack.get(k)?))).max_by_key(|a| a.1)
    }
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
    /// 種子丟到剩 512 顆以上，不會丟過頭；落葉全丟
    #[test]
    fn throws_out_only_the_extra() {
        let bag: Vec<(usize, i32)> = (0..10).map(|n| (n, 64)).collect();
        assert_eq!(extra(&bag, 1728, 512).len(), 10, "箱子裡還很多");
        assert_eq!(extra(&bag, 0, 512).len(), 2);
        assert_eq!(extra(&bag, 0, 0).len(), 10);
        assert!(extra(&[(3, 64), (4, 22)], 440, 512).is_empty());
        assert_eq!(extra(&[(3, 64), (4, 22)], 470, 512), [4], "整疊會丟過頭，只丟零頭");
        for there in 0..700 { let gone: i32 = extra(&bag, there, 512).iter().map(|&n| bag[n].1).sum(); assert!(gone == 0 || there + 640 - gone >= 512); }
    }
    /// 墊腳的快沒了就要去挖，地獄石也算
    #[test]
    fn keeps_blocks_to_stand_on() {
        let of = |k: &str, n: i32| Pile::from([(k.to_string(), n)]);
        assert!(thin(&Pile::new()) > 0 && thin(&of("andesite", 500)) > 0 && thin(&of("dirt", 20)) > 0);
        assert_eq!((thin(&of("netherrack", 307)), thin(&of("cobblestone", 64))), (0, 0));
    }
    /// 出門要帶什麼回來：箱子裡有的不用再找，做得出來的換算成原料；不知道去哪裡拿的，沒有就不算
    #[test]
    fn knows_what_to_bring() {
        let map = |all: &[(&str, i32)]| all.iter().map(|&(k, n)| (k.to_string(), n)).collect::<Pile>();
        let need = |all: &[(&str, usize)]| all.iter().flat_map(|&(k, n)| vec![k.to_string(); n]).collect::<Vec<_>>();
        let lamps = need(&[("oak_fence", 12), ("torch", 6)]);
        // 柵欄 12 個要 16 片木板和 8 根木棒，一共 5 根原木。沒有煤，火把就不算
        assert_eq!(tally(&lamps, &map(&[])), (12, 0, map(&[("oak_log", 5)])));
        assert_eq!(tally(&lamps, &map(&[("coal", 2), ("stick", 40), ("oak_planks", 16)])), (18, 18, map(&[])));
        assert_eq!(tally(&need(&[("andesite", 18)]), &map(&[("andesite", 4)])), (4, 4, map(&[])), "安山岩只算手上有的");
        assert_eq!(tally(&need(&[("cobblestone", 18), ("cobblestone_slab", 2)]), &map(&[("cobblestone", 9)])), (20, 9, map(&[("cobblestone", 12)])), "半磚一次要用三個");
        assert_eq!(tally(&need(&[("glass_pane", 16)]), &map(&[])), (0, 0, map(&[("glass", 6)])));
    }
}
