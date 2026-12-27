//! 新家的分類箱：一個箱子放一類，滿了改放雜物箱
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
    if !home::keep(k) { 0 } else if matches!(k, ItemKind::Cobblestone | ItemKind::StonePickaxe) || k.to_str().ends_with("_log") || k.to_str().ends_with("_planks") { 2 } else { 1 }
}

fn file(n: usize) -> String { format!("{}/../runs/box{n}.txt", env!("CARGO_MANIFEST_DIR")) }

/// 照上次的紀錄，箱子裡有幾個這種東西
pub fn holds(what: &str) -> i32 {
    (0..KINDS.len()).filter_map(|n| std::fs::read_to_string(file(n)).ok()).flat_map(|s| s.lines().filter_map(|l| l.split_once(' ')).filter(|(_, k)| *k == what).filter_map(|(n, _)| n.parse::<i32>().ok()).collect::<Vec<_>>()).sum()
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
    let need = build::missing(bot);
    // 蓋房子要的多留一點，但不能塞滿背包。真的發生過：橡木佔了 9 格，做好的鑽石鎬沒地方放
    put(bot, all, |k| if need.contains(&name(k)) { carry(k).max(4) } else { carry(k) }).await
}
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
        if mine.is_empty() { continue; }
        let Some(at) = all.get(n).copied().flatten() else { left.append(&mut mine); continue };
        let chest = open(bot, at).await?;
        let menu = chest.menu()?;
        let size = menu.slots().len() - 36;
        if let Ok(before) = std::fs::read_to_string(file(n)) {
            let diff = home::changed(&before, &home::listed(&menu.slots()[..size]));
            if !diff.is_empty() { println!("        有人動過{}箱：{}", KINDS[n], diff.join("、")); mood::say(bot, Mood::Robbed); }
        }
        let first = *menu.player_slots_range().start();
        for &i in &mine { chest.shift_click(first + i); bot.wait_ticks(3).await; }
        bot.wait_ticks(10).await;
        let menu = chest.menu()?;
        let stay: Vec<usize> = mine.iter().copied().filter(|&i| menu.slot(first + i).is_some_and(|s| s.is_present())).collect();
        let now = home::listed(&menu.slots()[..size]);
        std::fs::write(file(n), &now)?;
        println!("        {}箱放了 {} 格，裡面：{}", KINDS[n], mine.len() - stay.len(), now.trim_end().replace('\n', "、"));
        if !stay.is_empty() { println!("        {}箱滿了，還有 {} 格放不下", KINDS[n], stay.len()); }
        if n < KINDS.len() - 1 { left.extend(stay); }
        chest.close();
        bot.wait_ticks(10).await; // 沒等關好就開下一個，會說背包還開著
    }
    if !left.is_empty() { println!("        還有 {} 格沒箱子可放", left.len()); }
    Ok(())
}

/// 拿出全部的某種東西，先找它那一類的箱子，再找雜物箱
pub async fn take(bot: &Client, all: &[Option<BlockPos>], what: &str) -> Try { some(bot, all, what, usize::MAX).await }
/// 同上，最多拿 most 格
pub async fn some(bot: &Client, all: &[Option<BlockPos>], what: &str, mut most: usize) -> Try {
    let k: ItemKind = what.parse().map_err(|_| format!("沒有 {what} 這種東西"))?;
    let mut order = vec![sort(k)];
    if order[0] != KINDS.len() - 1 { order.push(KINDS.len() - 1); }
    for n in order {
        let Some(at) = all.get(n).copied().flatten() else { continue };
        let chest = open(bot, at).await?;
        let menu = chest.menu()?;
        let size = menu.slots().len() - 36;
        for i in 0..size { if most > 0 && menu.slot(i).is_some_and(|s| s.is_present() && s.kind() == k) { chest.shift_click(i); most -= 1; bot.wait_ticks(3).await; } }
        bot.wait_ticks(10).await;
        std::fs::write(file(n), home::listed(&chest.menu()?.slots()[..size]))?; // 自己拿的，下次不要當成被偷
        chest.close();
        bot.wait_ticks(10).await;
    }
    println!("  身上有 {} 個 {what}", act::count(bot, &vec![k].into())?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sorts_things() {
        use ItemKind::*;
        for (k, n) in [(Diamond, 0), (RawIron, 0), (Coal, 0), (Cobblestone, 1), (Granite, 1), (Dirt, 1), (CobblestoneStairs, 1), (OakLog, 2), (OakPlanks, 2), (Stick, 2), (Bread, 3), (WheatSeeds, 3), (OakSapling, 3), (IronSword, 4), (StonePickaxe, 4), (Mace, 4), (LeafLitter, 5), (RoseBush, 5), (WrittenBook, 5)] {
            assert_eq!(KINDS[sort(k)], KINDS[n], "{}", k.to_str());
        }
    }
}
