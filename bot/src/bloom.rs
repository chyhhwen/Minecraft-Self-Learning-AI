//! 骨粉催花：多的種子放進堆肥桶變成骨粉，灑在自己領地的空草地上會長出花，再拿蓋東西缺的那幾種。
//! 種子一顆有三成機會疊一層，疊滿七層再等一下就有一個骨粉，平均 21 顆換一個。會長哪幾種花看生態，長不出缺的就不做骨粉
use crate::{act::{self, Try}, boxes, build, forage, grove, manor, see::{self, Fence}, smith, stock::{self, Pile}};
use azalea::block::BlockState;
use azalea::prelude::*;
use azalea::registry::{builtin::{BlockKind, ItemKind}, data::Biome};
use azalea::BlockPos;
use std::sync::{Mutex, atomic::{AtomicBool, AtomicU32, Ordering::Relaxed}};
use std::time::{Duration, Instant};

/// 骨粉催得出來的花
const FLOWERS: [&str; 5] = ["cornflower", "poppy", "dandelion", "pink_tulip", "oxeye_daisy"];
/// 種子總共留幾顆，種田和餵雞用。多的才拿去堆肥
const KEEP: i32 = 256;
/// 平均幾顆種子換一個骨粉
const EACH: i32 = 21;
/// 一趟最多灑幾個骨粉
const BATCH: i32 = 8;
/// 連續幾趟都沒長出缺的，這場就不再試
const MISS: u32 = 3;
static DULL: AtomicU32 = AtomicU32::new(0);
/// 這場灑過的地方，下次換一塊，長的花會不一樣
static USED: Mutex<Vec<BlockPos>> = Mutex::new(vec![]);

/// 離蓋的東西幾格以上才灑。整個帝國都畫滿了，隔遠一點就找不到一塊夠大的草地
const FAR: i32 = 1;
/// 這種地方灑骨粉，會長出 FLOWERS 的哪幾種。照 wiki：平原和繁花森林都有，草甸沒有鬱金香，其他的只有罌粟和蒲公英
fn grows(b: &Biome) -> &'static [&'static str] {
    match b {
        Biome::Plains | Biome::SunflowerPlains | Biome::FlowerForest => &FLOWERS,
        Biome::Meadow => &["cornflower", "poppy", "dandelion", "oxeye_daisy"],
        _ => &["poppy", "dandelion"],
    }
}
/// 灑在哪裡：長得出缺的花、四周草最多的那格。認不得的生態也試試看
fn place(bot: &Client, want: &Pile) -> azalea::Result<Option<BlockPos>> {
    let Some(door) = build::door() else { return Ok(None) };
    let (used, land) = (USED.lock().unwrap().clone(), build::vacant(FAR));
    let world = bot.world()?;
    let world = world.read();
    let cells: Vec<(i32, i32)> = land.into_iter().filter(|&(x, z)| world.get_biome(BlockPos::new(x, door.y, z)).is_none_or(|b| grows(&b).iter().any(|k| want.contains_key(*k)))).collect();
    Ok(meadow(|p| world.get_block_state(p), &cells, door.y, &used))
}
/// 蓋東西還缺哪些花、各幾朵。身上和箱子裡有的不算缺
fn wanted(bot: &Client) -> azalea::Result<Pile> {
    let mut lack = manor::tally(&build::todo_now(bot)?, &stock::with(&stock::bag(bot)?, &boxes::all())).2;
    lack.retain(|k, _| FLOWERS.contains(&k.as_str()));
    Ok(lack)
}
/// 有 seeds 顆種子、meal 個骨粉，這趟要拿幾顆種子去堆肥
fn spare(seeds: i32, meal: i32) -> i32 { let n = ((BATCH - meal).max(0) * EACH).min(seeds - KEEP); if n < EACH { 0 } else { n } }

/// 在家裡：缺花的話，拿多的種子做骨粉帶著。回傳等一下要不要去灑
pub async fn pack(bot: &Client) -> Try<bool> {
    let want = wanted(bot)?;
    if DULL.load(Relaxed) >= MISS || want.is_empty() { return Ok(false); }
    if place(bot, &want)?.is_none() {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) { println!("        領地裡沒有灑骨粉長得出 {} 的草地", want.keys().cloned().collect::<Vec<_>>().join("、")); }
        return Ok(false);
    }
    let bag = |k: ItemKind| act::count(bot, &k.into());
    let all = build::boxes(bot)?.unwrap_or_default();
    if bag(ItemKind::BoneMeal)? < BATCH && boxes::holds("bone_meal") > 0 { boxes::some(bot, &all, "bone_meal", 1).await?; }
    let n = spare(bag(ItemKind::WheatSeeds)? + boxes::holds("wheat_seeds"), bag(ItemKind::BoneMeal)?);
    if n > 0 {
        // 大田要種的留在身上
        let more = n + crate::farm::BIG - bag(ItemKind::WheatSeeds)?;
        if more > 0 { boxes::some(bot, &all, "wheat_seeds", (more as usize).div_ceil(64)).await?; }
        manor::craft(bot, &[("composter".to_string(), 1)].into()).await?;
        manor::bench(bot).await?;
        compost(bot, n).await?;
    }
    Ok(bag(ItemKind::BoneMeal)? > 0)
}
/// 堆肥桶現在幾層，8 是可以拿了
fn layers(s: BlockState) -> Option<i32> { if BlockKind::from(s) != BlockKind::Composter { return None; } s.to_trait().property_map().get("level")?.parse().ok() }
/// 在旁邊放堆肥桶，把 n 顆種子變成骨粉，再把桶子收回來。種子和堆肥桶要在身上
pub async fn compost(bot: &Client, n: i32) -> Try {
    let (seeds, meal) = (|| act::count(bot, &ItemKind::WheatSeeds.into()), || act::count(bot, &ItemKind::BoneMeal.into()));
    let (until, begin) = (seeds()? - n, meal()?);
    let at = smith::set(bot, ItemKind::Composter).await?;
    let did = tokio::time::timeout(Duration::from_secs(120), async {
        act::face(bot, act::aim(bot, at, false)?.ok_or("看不到堆肥桶")?).await?;
        while let Some(n) = layers(act::block(bot, at)?) {
            // 滿七層要等一秒才能拿
            if n == 7 { bot.wait_ticks(5).await; continue; }
            if n < 7 { if seeds()? <= until { break; } bot.hold(ItemKind::WheatSeeds)?; }
            bot.block_interact(at);
            bot.wait_ticks(4).await;
        }
        Try::Ok(())
    }).await.unwrap_or_else(|_| Err("堆肥太久，先不做了".into()));
    smith::lift(bot, at).await?;
    println!("        種子做成 {} 個骨粉", meal()? - begin);
    did
}

/// 空草地裡，四周草最多的那一格，離灑過的至少 8 格。cells 是可以用的格子，回傳草上面那格
fn meadow(at: impl Fn(BlockPos) -> Option<BlockState>, cells: &[(i32, i32)], base: i32, used: &[BlockPos]) -> Option<BlockPos> {
    let grass: std::collections::HashMap<(i32, i32), i32> = cells.iter().filter_map(|&(x, z)| {
        let y = (base - 5..=base + 8).rev().find(|&y| at(BlockPos::new(x, y, z)).is_some_and(|s| !s.is_air() && !act::replaceable(s)))?;
        (BlockKind::from(at(BlockPos::new(x, y, z))?) == BlockKind::GrassBlock && at(BlockPos::new(x, y + 1, z))?.is_air()).then_some(((x, z), y + 1))
    }).collect();
    let near = |x: i32, z: i32, y: i32| (-5..=5).flat_map(|a| (-5..=5).map(move |b| (x + a, z + b))).filter(|c| grass.get(c).is_some_and(|g| (g - y).abs() <= 1)).count();
    grass.iter().filter(|(c, _)| (c.0 + c.1) % 3 == 0 && used.iter().all(|u| (u.x - c.0).abs().max((u.z - c.1).abs()) >= 8))
        .map(|(&(x, z), &y)| (near(x, z, y), BlockPos::new(x, y, z))).filter(|a| a.0 >= 30).max_by_key(|a| (a.0, -a.1.x, -a.1.z)).map(|a| a.1)
}
/// 出門以後：走到自己的空草地灑骨粉，長出缺的花就拿。蓋好的花園在設計圖裡，不會拿到
pub async fn tend(bot: &Client, fence: &Fence) -> Try {
    let mine: std::collections::HashSet<(i32, i32)> = build::vacant(FAR).into_iter().collect();
    let shears = act::count(bot, &ItemKind::Shears.into())? > 0;
    let (begin, first, mut left) = (Instant::now(), wanted(bot)?, wanted(bot)?);
    let sum = |p: &Pile| p.values().sum::<i32>();
    for _ in 0..BATCH / 2 {
        if left.is_empty() || act::count(bot, &ItemKind::BoneMeal.into())? == 0 || begin.elapsed().as_secs() > 180 { break; }
        crate::home::guard(bot).await?;
        let Some(p) = place(bot, &left)? else { println!("        領地裡沒有別的草地可以灑骨粉"); break };
        USED.lock().unwrap().push(p);
        if let Err(e) = async { grove::beside(bot, fence, p).await?; sprinkle(bot, p, 2).await }.await { println!("        灑骨粉：{e}"); continue; }
        for _ in 0..12 {
            left = wanted(bot)?;
            if left.is_empty() || !forage::pluck(bot, fence, &left, shears, |q| !mine.contains(&(q.x, q.z))).await? { break; }
        }
    }
    let got = sum(&first) - sum(&left);
    DULL.store(if got > 0 { 0 } else { DULL.load(Relaxed) + 1 }, Relaxed);
    println!("        骨粉催花：拿到 {got} 朵缺的，還缺 {} 朵", sum(&left));
    Ok(())
}
/// 對著 p 腳下的草地灑 n 個骨粉
pub async fn sprinkle(bot: &Client, p: BlockPos, n: i32) -> Try {
    let has = || act::count(bot, &ItemKind::BoneMeal.into());
    for _ in 0..n {
        let had = has()?;
        if had == 0 { break; }
        // 上一個骨粉可能在這格長了草，擋住就先打掉
        if !act::block(bot, p)?.is_air() { act::break_block(bot, p).await?; }
        bot.hold(ItemKind::BoneMeal)?;
        act::face(bot, act::aim(bot, p.down(1), true)?.ok_or("看不到那塊草地")?).await?;
        bot.block_interact(p.down(1));
        for _ in 0..20 { bot.wait_ticks(1).await; if has()? < had { break; } }
        if has()? == had { return Err("骨粉灑不下去".into()); }
        bot.wait_ticks(10).await;
    }
    let _ = act::halt(bot, see::block_at(bot.position()?)).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 種子留 256 顆，多的才堆肥；骨粉夠一趟就不做
    #[test]
    fn composts_only_the_extra_seeds() {
        for (seeds, meal, n) in [(0, 0, 0), (KEEP, 0, 0), (KEEP + 20, 0, 0), (KEEP + 21, 0, 21), (KEEP + 100, 0, 100), (9999, 0, 168), (9999, 6, 42), (9999, BATCH, 0), (9999, 64, 0)] { assert_eq!(spare(seeds, meal), n, "{seeds} {meal}"); }
    }
    #[test]
    fn reads_the_composter() {
        let all: Vec<i32> = (0..=BlockState::MAX_ID).filter_map(|i| layers(BlockState::try_from(i).ok()?)).collect();
        assert_eq!(all, (0..=8).collect::<Vec<_>>());
        assert_eq!(layers(BlockKind::Cauldron.into()), None);
    }
    /// 挑草最多的地方；草太少、上面有東西、灑過的附近都不要
    #[test]
    fn picks_the_widest_meadow() {
        let cells: Vec<(i32, i32)> = (0..40).flat_map(|x| (0..20).map(move |z| (x, z))).collect();
        let land = |p: BlockPos| Some(match (p.x, p.y) { (_, ..=62) => BlockKind::Dirt, (..20, 63) => BlockKind::GrassBlock, (_, 63) => BlockKind::Stone, _ => BlockKind::Air }.into());
        let p = meadow(land, &cells, 64, &[]).unwrap();
        assert!((5..=14).contains(&p.x) && (5..=14).contains(&p.z) && p.y == 64, "{p:?}");
        let q = meadow(land, &cells, 64, &[p]).unwrap();
        assert!((p.x - q.x).abs().max((p.z - q.z).abs()) >= 8);
        assert_eq!(meadow(|p| if p.x < 4 || p.y > 63 { land(p) } else { Some(BlockKind::Stone.into()) }, &cells[..80], 64, &[]).map(|p| p.x < 4), Some(true));
        assert_eq!(meadow(|p: BlockPos| Some(if p.y < 64 { BlockKind::Stone } else { BlockKind::Air }.into()), &cells, 64, &[]), None);
        assert_eq!(meadow(|p: BlockPos| if p.y == 64 { Some(BlockKind::ShortGrass.into()) } else { land(p) }, &cells, 64, &[]), None, "長滿雜草的灑不了");
    }
    /// 現在的領地有沒有地方灑：NOW=網頁 /blocks 存下來的檔 cargo test recorded_land
    #[test]
    fn recorded_land_has_a_meadow() {
        let Some((_near, chunks, by)) = build::recorded() else { return };
        let cells: Vec<(i32, i32)> = build::vacant(FAR).into_iter().map(|c| (c.0 - by.x, c.1 - by.z)).collect();
        let (mut used, base) = (vec![], build::door().unwrap().y);
        while let Some(p) = meadow(|p| chunks.get_block_state(p), &cells, base, &used) { used.push(p); }
        println!("空地 {} 格，灑得了 {} 個地方：{:?}", cells.len(), used.len(), used.iter().map(|p| *p + by).collect::<Vec<_>>());
    }
    /// 花的名字都是蓋東西會缺的那幾種，每種生態說的也都在清單上
    #[test]
    fn flowers_are_on_the_list() {
        for k in FLOWERS { assert!(forage::WILD.contains(&k), "{k}"); }
        for b in [Biome::Plains, Biome::Meadow, Biome::Forest, Biome::River] { assert!(grows(&b).iter().all(|k| FLOWERS.contains(k)), "{b:?}"); }
        assert!(grows(&Biome::Plains).contains(&"cornflower") && !grows(&Biome::BirchForest).contains(&"cornflower") && !grows(&Biome::Meadow).contains(&"pink_tulip"));
    }
}
