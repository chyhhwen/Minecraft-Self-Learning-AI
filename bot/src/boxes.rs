//! 新家的分類箱：一個箱子放一類，滿了放上面那層，再滿就放雜物箱
use crate::{act, build, go, home, mood::{self, Mood}, see};
use azalea::{BlockPos, prelude::*, registry::builtin::ItemKind};
use std::error::Error;

type Try<T = ()> = Result<T, Box<dyn Error + Send + Sync>>;

/// 每個箱子放什麼，從西到東。最後一個什麼都收
pub const KINDS: [&str; 6] = ["礦物", "石頭", "木頭", "吃的和種子", "裝備", "雜物"];

pub fn name(k: ItemKind) -> String { k.to_str().trim_start_matches("minecraft:").to_string() }

/// 這種東西放第幾個箱子
pub fn sort(k: ItemKind) -> usize {
    let s = name(k);
    let ends = |all: &[&str]| all.iter().any(|e| s.ends_with(e));
    let is = |all: &[&str]| all.contains(&s.as_str());
    // 裝備要先看，不然鐵劍會被當成別的
    if ends(&["_sword", "_axe", "_pickaxe", "_hoe", "_shovel", "_spear", "_helmet", "_chestplate", "_leggings", "_boots"]) || is(&["mace", "trident", "bow", "crossbow", "arrow", "shield", "shears", "fishing_rod", "flint_and_steel"]) { return 4; }
    if act::food().contains(k, &azalea::registry::holder::default::VANILLA_TAGS) || ends(&["_seeds", "_sapling"]) || is(&["wheat", "egg", "sugar_cane", "cocoa_beans", "bone_meal", "hay_block", "rotten_flesh"]) { return 3; }
    if ends(&["_ingot", "_nugget", "_ore"]) || s.starts_with("raw_") || is(&["diamond", "emerald", "coal", "charcoal", "redstone", "lapis_lazuli", "quartz", "amethyst_shard", "flint", "netherite_scrap"]) { return 0; }
    if ends(&["_log", "_wood", "_planks"]) || ["oak_", "birch_", "spruce_", "dark_oak_", "acacia_", "jungle_", "cherry_", "mangrove_"].iter().any(|w| s.starts_with(w)) && !ends(&["_leaves"]) || is(&["stick"]) { return 2; }
    if ["stone", "cobble", "granite", "diorite", "andesite", "deepslate", "tuff", "calcite", "brick", "sandstone", "obsidian"].iter().any(|w| s.contains(w)) || is(&["dirt", "gravel", "sand", "clay", "coarse_dirt"]) { return 1; }
    5
}

/// 身上留幾格，多的放箱子
fn carry(k: ItemKind) -> usize {
    if !home::keep(k) { 0 } else if matches!(k, ItemKind::Potion | ItemKind::SplashPotion) { 6 } else if k == ItemKind::StonePickaxe { crate::manor::PICKS } else if k == ItemKind::Cobblestone || k.to_str().ends_with("_log") || k.to_str().ends_with("_planks") { 2 } else { 1 }
}

/// 往上疊幾層。第 n 層的箱子編號要加 n × 6
const LAYERS: usize = 3;
const ALL: usize = KINDS.len() * LAYERS;
/// 這一類的箱子是哪幾個，從下往上
fn column(n: usize) -> impl Iterator<Item = usize> { (0..LAYERS).map(move |l| n + l * KINDS.len()) }
fn file(n: usize) -> String { format!("{}/../runs/box{n}.txt", env!("CARGO_MANIFEST_DIR")) }

/// 照上次的紀錄，箱子裡有幾個這種東西
pub fn holds(what: &str) -> i32 {
    all().get(what).copied().unwrap_or(0)
}

/// 照上次的紀錄，箱子裡全部的東西
pub fn all() -> std::collections::BTreeMap<String, i32> {
    let mut all = std::collections::BTreeMap::new();
    for s in (0..ALL).filter_map(|n| std::fs::read_to_string(file(n)).ok()) { for (n, k) in s.lines().filter_map(|l| l.split_once(' ')) { *all.entry(k.to_string()).or_insert(0) += n.parse().unwrap_or(0); } }
    all
}

/// 走到第 n 個箱子前面打開
async fn open(bot: &Client, at: BlockPos) -> Try<azalea::container::handle::ContainerHandle> {
    let front = at.south(1);
    build::cross(bot, front).await?;
    if see::block_at(bot.position()?) != front { go::travel(bot, front, true).await?; }
    act::unbox(bot, at).await
}

/// 把用不到的分類放好
pub async fn store(bot: &Client, all: &[Option<BlockPos>]) -> Try {
    mood::topic("整理箱子", 0);
    let need = build::missing(bot);
    // 蓋房子要的多留一點，但不能塞滿背包。真的發生過：橡木佔了 9 格，做好的鑽石鎬沒地方放
    put(bot, all, |k| if need.contains(&name(k)) { carry(k).max(4) } else { carry(k) }).await
}
/// 去地底挖石頭要帶的，每種留幾格。鐵錠和鑽石少了會以為裝備沒做齊，所以也帶著
/// 水桶也算裝備。真的發生過：清背包把空水桶收走，接著說裝備沒齊，莊園又拆不了
fn needed(k: ItemKind) -> usize {
    let s = name(k);
    if k == ItemKind::StonePickaxe { return crate::manor::PICKS; }
    let tool = ["_sword", "_axe", "_pickaxe", "_shovel", "_hoe", "_helmet", "_chestplate", "_leggings", "_boots"].iter().any(|e| s.ends_with(e));
    (tool || ["mace", "shield", "bread", "cobblestone", "dirt", "torch", "bucket", "water_bucket", "flint_and_steel", "crafting_table", "stick", "golden_apple", "iron_ingot", "diamond"].contains(&s.as_str())) as usize
}
/// 只留去地底挖石頭要用的，其他全部分類放好。真的發生過：36 格每種留一格就滿了，挖到 y 42 就回來
pub async fn lighten(bot: &Client, all: &[Option<BlockPos>]) -> Try { put(bot, all, needed).await }
/// 只把這幾種全部放進箱子，其他的照樣帶著
pub async fn stow(bot: &Client, all: &[Option<BlockPos>], what: &[ItemKind]) -> Try { put(bot, all, |k| if what.contains(&k) { 0 } else { usize::MAX }).await }
/// 每種東西前 keep 格留在身上，多的分類放好
async fn put(bot: &Client, all: &[Option<BlockPos>], keep: impl Fn(ItemKind) -> usize) -> Try {
    let (mut seen, mut spare) = (std::collections::HashMap::<ItemKind, usize>::new(), vec![]);
    let menu = bot.menu()?;
    for i in menu.player_slots_range() {
        let Some(s) = menu.slot(i).filter(|s| s.is_present()) else { continue };
        let k = s.kind();
        let n = seen.entry(k).or_default();
        *n += 1;
        if *n > keep(k) { spare.push((i - menu.player_slots_range().start(), sort(k))); }
    }
    let mut left: Vec<usize> = vec![]; // 自己的箱子放不下的，最後放雜物箱
    for n in 0..KINDS.len() {
        let mut mine: Vec<usize> = spare.iter().filter(|a| a.1 == n).map(|a| a.0).collect();
        if n == KINDS.len() - 1 { mine.append(&mut left); }
        for b in column(n) {
        if mine.is_empty() { break; }
        let Some(at) = all.get(b).copied().flatten() else { continue };
        let chest = open(bot, at).await?;
        let menu = chest.menu()?;
        let size = menu.slots().len() - 36;
        if let Ok(before) = std::fs::read_to_string(file(b)) {
            let diff = home::changed(&before, &home::listed(&menu.slots()[..size]));
            if !diff.is_empty() { println!("        有人動過{}箱：{}", KINDS[n], diff.join("、")); mood::say(bot, Mood::Robbed); }
        }
        let first = *menu.player_slots_range().start();
        for &i in &mine { chest.shift_click(first + i); bot.wait_ticks(3).await; }
        bot.wait_ticks(10).await;
        let menu = chest.menu()?;
        let stay: Vec<usize> = mine.iter().copied().filter(|&i| menu.slot(first + i).is_some_and(|s| s.is_present())).collect();
        let now = home::listed(&menu.slots()[..size]);
        crate::trial::save(file(b), &now)?;
        println!("        {}箱放了 {} 格，裡面：{}", KINDS[n], mine.len() - stay.len(), now.trim_end().replace('\n', "、"));
        if !stay.is_empty() { println!("        {}箱滿了，還有 {} 格放不下", KINDS[n], stay.len()); }
        chest.close();
        bot.wait_ticks(10).await; // 沒等關好就開下一個，會說背包還開著
        mine = stay;
        }
        left.append(&mut mine);
    }
    if !left.is_empty() { println!("        還有 {} 格沒箱子可放", left.len()); }
    Ok(())
}

/// 拿出全部的某種東西，先找它那一類的箱子，再找雜物箱
pub async fn take(bot: &Client, all: &[Option<BlockPos>], what: &str) -> Try { some(bot, all, what, usize::MAX).await }
/// 同上，最多拿 most 格
pub async fn some(bot: &Client, all: &[Option<BlockPos>], what: &str, mut most: usize) -> Try {
    let k: ItemKind = what.parse().map_err(|_| format!("沒有 {what} 這種東西"))?;
    let mut order: Vec<usize> = column(sort(k)).collect();
    if sort(k) != KINDS.len() - 1 { order.extend(column(KINDS.len() - 1)); }
    for n in order {
        if most == 0 { break; }
        let Some(at) = all.get(n).copied().flatten() else { continue };
        // 上面幾層照紀錄沒有的話就不開了
        if n >= KINDS.len() && std::fs::read_to_string(file(n)).is_ok_and(|s| !s.lines().any(|l| l.split_once(' ').is_some_and(|a| a.1 == what))) { continue; }
        let chest = open(bot, at).await?;
        let menu = chest.menu()?;
        let size = menu.slots().len() - 36;
        for i in 0..size { if most > 0 && menu.slot(i).is_some_and(|s| s.is_present() && s.kind() == k) { chest.shift_click(i); most -= 1; bot.wait_ticks(3).await; } }
        bot.wait_ticks(10).await;
        crate::trial::save(file(n), home::listed(&chest.menu()?.slots()[..size]))?; // 自己拿的，下次不要當成被偷
        chest.close();
        bot.wait_ticks(10).await;
    }
    println!("  身上有 {} 個 {what}", act::count(bot, &vec![k].into())?);
    Ok(())
}

/// 照紀錄去開有的箱子，把 want 裡每種東西拿到夠，一個箱子只開一次。煤和炭都算煤
pub async fn get(bot: &Client, all: &[Option<BlockPos>], want: &crate::stock::Pile) -> Try {
    let mut want = want.clone();
    let what = |k: &str| if k == "charcoal" { "coal".to_string() } else { k.to_string() };
    for n in 0..ALL {
        let Some(at) = all.get(n).copied().flatten() else { continue };
        let there = std::fs::read_to_string(file(n)).unwrap_or_default();
        if !there.lines().filter_map(|l| l.split_once(' ')).any(|(_, k)| want.get(&what(k)).is_some_and(|&n| n > 0)) { continue; }
        let chest = open(bot, at).await?;
        let menu = chest.menu()?;
        let size = menu.slots().len() - 36;
        for i in 0..size {
            let Some(s) = menu.slot(i).filter(|s| s.is_present()) else { continue };
            let Some(left) = want.get_mut(&what(&name(s.kind()))).filter(|n| **n > 0) else { continue };
            chest.shift_click(i);
            *left -= s.count();
            bot.wait_ticks(3).await;
        }
        bot.wait_ticks(10).await;
        crate::trial::save(file(n), home::listed(&chest.menu()?.slots()[..size]))?;
        chest.close();
        bot.wait_ticks(10).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 2026-12-28 她真的背包：只留要用的，至少空 10 格
    #[test]
    fn leaves_room_for_the_stone() {
        use ItemKind::*;
        let bag = [Wheat, WaterBucket, CobblestoneSlab, Cobblestone, StonePickaxe, Cobblestone, StoneHoe, Mace, Stick, BirchLog, CraftingTable, RawIron, StoneAxe, OakPlanks, StonePickaxe, WheatSeeds, IronSword, OakLog, CobblestoneStairs, Wheat, DiamondSword, Granite, DiamondPickaxe, StonePickaxe, IronIngot, Diamond, Glass, FlintAndSteel, Andesite, Dirt, Charcoal, StonePickaxe, CobblestoneStairs, Furnace, WheatSeeds, Bread];
        let mut seen = std::collections::HashMap::new();
        let kept: Vec<ItemKind> = bag.into_iter().filter(|&k| { let n = seen.entry(k).or_insert(0); *n += 1; *n <= needed(k) }).collect();
        assert!(36 - kept.len() >= 18, "{kept:?}");
        for k in [StonePickaxe, DiamondSword, Mace, Bread, IronIngot, Diamond, Cobblestone, WaterBucket] { assert!(kept.contains(&k), "{k:?}"); }
        for k in [Bucket, Shield, IronHelmet, DiamondChestplate, IronLeggings, IronBoots, StoneShovel] { assert_eq!(needed(k), 1, "裝備和鏟子不能收走：{k:?}"); }
        assert_eq!(kept.iter().filter(|k| **k == StonePickaxe).count(), crate::manor::PICKS);
    }
    #[test]
    fn sorts_things() {
        use ItemKind::*;
        for (k, n) in [(Diamond, 0), (RawIron, 0), (Coal, 0), (Cobblestone, 1), (Granite, 1), (Dirt, 1), (CobblestoneStairs, 1), (OakLog, 2), (OakPlanks, 2), (Stick, 2), (Bread, 3), (WheatSeeds, 3), (OakSapling, 3), (IronSword, 4), (StonePickaxe, 4), (Mace, 4), (LeafLitter, 5), (RoseBush, 5), (WrittenBook, 5)] {
            assert_eq!(KINDS[sort(k)], KINDS[n], "{}", k.to_str());
        }
    }
}
