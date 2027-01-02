//! 新家的分類箱：一個箱子放一類，滿了放上面那層，再滿就放雜物箱
use crate::{act, build, go, home, mood::{self, Mood}, see};
use azalea::{BlockPos, physics::collision::BlockWithShape, prelude::*, registry::builtin::{BlockKind, ItemKind}};
use std::error::Error;

type Try<T = ()> = Result<T, Box<dyn Error + Send + Sync>>;

/// 每個箱子放什麼，從西到東。最後一個什麼都收
pub const KINDS: [&str; 6] = ["礦物", "石頭", "木頭", "吃的和種子", "裝備", "雜物"];

pub fn name(k: ItemKind) -> String { k.to_str().trim_start_matches("minecraft:").to_string() }

/// 裝備是第幾類
const GEAR: usize = 4;
/// 這種東西放第幾個箱子
pub fn sort(k: ItemKind) -> usize {
    let s = name(k);
    let ends = |all: &[&str]| all.iter().any(|e| s.ends_with(e));
    let is = |all: &[&str]| all.contains(&s.as_str());
    // 裝備要先看，不然鐵劍會被當成別的
    if ends(&["_sword", "_axe", "_pickaxe", "_hoe", "_shovel", "_spear", "_helmet", "_chestplate", "_leggings", "_boots"]) || is(&["mace", "trident", "bow", "crossbow", "arrow", "shield", "shears", "fishing_rod", "flint_and_steel"]) { return GEAR; }
    if act::food().contains(k, &azalea::registry::holder::default::VANILLA_TAGS) || ends(&["_seeds", "_sapling"]) || is(&["wheat", "carrot", "potato", "poisonous_potato", "egg", "sugar_cane", "cocoa_beans", "bone_meal", "hay_block", "rotten_flesh"]) { return 3; }
    if ends(&["_ingot", "_nugget", "_ore"]) || s.starts_with("raw_") || is(&["diamond", "emerald", "coal", "charcoal", "redstone", "lapis_lazuli", "quartz", "amethyst_shard", "flint", "netherite_scrap"]) { return 0; }
    if ends(&["_log", "_wood", "_planks"]) || ["oak_", "birch_", "spruce_", "dark_oak_", "acacia_", "jungle_", "cherry_", "mangrove_"].iter().any(|w| s.starts_with(w)) && !ends(&["_leaves"]) || is(&["stick"]) { return 2; }
    if ["stone", "cobble", "granite", "diorite", "andesite", "deepslate", "tuff", "calcite", "brick", "sandstone", "obsidian"].iter().any(|w| s.contains(w)) || is(&["dirt", "gravel", "sand", "clay", "clay_ball", "smooth_basalt", "coarse_dirt"]) { return 1; }
    5
}

/// 身上留幾格，多的放箱子
fn carry(k: ItemKind) -> usize {
    if k == ItemKind::FishingRod { 1 } else if !home::keep(k) { 0 } else if matches!(k, ItemKind::Potion | ItemKind::SplashPotion) { 6 } else if k == ItemKind::PumpkinPie { crate::feast::DISHES.len() } else if matches!(k, ItemKind::StonePickaxe | ItemKind::IronPickaxe) { crate::manor::PICKS } else if k == ItemKind::Cobblestone || k.to_str().ends_with("_log") || k.to_str().ends_with("_planks") { 2 } else { 1 }
}

/// 往上疊幾層。第 n 層的箱子編號要加 n × 6
const LAYERS: usize = crate::estate::LAYERS as usize;
/// 最後 6 個在梯子旁邊，一類多一個
pub const ALL: usize = KINDS.len() * (LAYERS + 1);
/// 最高那格的舊箱子從這個編號開始記，別的地方的從 100 開始
pub const TOP: usize = 50;
/// 這一類的箱子是哪幾個，從下往上，最後是梯子旁邊的
fn column(n: usize) -> impl Iterator<Item = usize> { (n..ALL).step_by(KINDS.len()) }
/// 這次開箱子看到真的占了幾格。紀錄只寫每種幾個，旗幟和書這種疊不滿的算不準。
/// 真的發生過：兩個滿的雜物箱算成還有空，每次回家都白開一次
static TAKEN: std::sync::Mutex<std::collections::BTreeMap<usize, i32>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
/// 記下第 n 個箱子裡現在有什麼
fn note(n: usize, slots: &[azalea::registry::item::ItemStack]) -> std::io::Result<String> {
    TAKEN.lock().unwrap().insert(n, slots.iter().filter(|s| s.is_present()).count() as i32);
    let now = home::listed(slots);
    crate::trial::save(file(n), &now)?;
    Ok(now)
}
/// 第 n 個箱子用掉幾格。還沒開過的照紀錄算，工具一格只能放一個，所以是最少
fn used(n: usize) -> i32 {
    if let Some(&k) = TAKEN.lock().unwrap().get(&n) { return k; }
    std::fs::read_to_string(file(n)).unwrap_or_default().lines().filter_map(|l| l.split_once(' ')?.0.parse::<i32>().ok()).map(|n| (n + 63) / 64).sum()
}
/// 第 b 個箱子照紀錄是放哪一類的。一個箱子只放一類：平常是自己那一排的，
/// 上面幾層的空箱子可以給滿了的那一類用，裡面全是那一類就算那一類的
fn owner(b: usize, there: &str) -> usize {
    let own = b % KINDS.len();
    let all: Vec<Option<usize>> = there.lines().filter_map(|l| l.split_once(' ')).map(|a| a.1.parse().ok().map(sort)).collect();
    // 有自己名字的認不出是什麼，幾乎都是刀和護甲。
    // 真的發生過：兩個箱子只放了 8 把刀，被當成石頭的，裝備箱滿了也不拿來用
    if b >= KINDS.len() && own != KINDS.len() - 1 && !all.is_empty() && all.iter().all(|a| a.is_none_or(|k| k == GEAR)) { return GEAR; }
    match all.first() { Some(&Some(k)) if b >= KINDS.len() && all.iter().all(|a| *a == Some(k)) => k, _ => own }
}
fn there(b: usize) -> String { std::fs::read_to_string(file(b)).unwrap_or_default() }
/// 第 n 類可以放哪幾個：先放自己的，都滿了才認領上面幾層全空的箱子
fn homes(n: usize, there: impl Fn(usize) -> String) -> Vec<usize> {
    let (mine, rest): (Vec<usize>, Vec<usize>) = (0..ALL).partition(|&b| owner(b, &there(b)) == n);
    mine.into_iter().chain(rest.into_iter().rev().filter(|&b| b >= KINDS.len() && there(b).trim().is_empty())).collect()
}
/// 上面幾層沒有空箱子了，就挑一個借來放別類、東西又少的搬空，還給缺位子的。那一類別的箱子要放得下，不然白搬。
/// 真的發生過：吃的占了 6 個箱子，有的只放一格，別類就說沒有箱子可放
fn vacate(there: impl Fn(usize) -> String, used: impl Fn(usize) -> i32, built: impl Fn(usize) -> bool) -> Option<usize> {
    let upper: Vec<usize> = (KINDS.len()..ALL).filter(|&b| built(b)).collect();
    if upper.iter().any(|&b| there(b).trim().is_empty()) { return None; }
    let whose = |b: usize| owner(b, &there(b));
    upper.into_iter().filter(|&b| whose(b) != b % KINDS.len()).filter(|&b| {
        let free: i32 = (0..ALL).filter(|&o| o != b && built(o) && whose(o) == whose(b)).map(|o| (27 - used(o)).max(0)).sum();
        used(b) <= 9 && free >= used(b) + 6
    }).min_by_key(|&b| used(b))
}
/// 給畫面看：每一類用了幾格、一共幾格。照上次開箱子的紀錄
pub fn shelf() -> Vec<(&'static str, i32, i32)> {
    let whose: Vec<usize> = (0..ALL).map(|b| owner(b, &there(b))).collect();
    KINDS.iter().enumerate().map(|(n, k)| { let mine: Vec<usize> = (0..ALL).filter(|&b| whose[b] == n).collect(); (*k, mine.iter().map(|&b| used(b)).sum(), mine.len() as i32 * 27) }).collect()
}
/// 把放錯類的搬回自己的箱子。那一類還有位子才搬，不然會一直搬來搬去
pub async fn resort(bot: &Client, all: &[Option<BlockPos>]) -> Try {
    let mut room = act::room(bot)?.saturating_sub(6);
    let fits = |k: usize| homes(k, there).into_iter().any(|b| all.get(b).is_some_and(|p| p.is_some()) && used(b) < 27);
    for b in 0..ALL {
        let Some(at) = all.get(b).copied().flatten() else { continue };
        let (now, own) = (there(b), owner(b, &there(b)));
        let wrong = |k: ItemKind| sort(k) != own && fits(sort(k));
        if room == 0 { break; }
        if !now.lines().filter_map(|l| l.split_once(' ')?.1.parse().ok()).any(wrong) { continue; }
        let chest = open(bot, at).await?;
        let menu = chest.menu()?;
        let size = menu.slots().len() - 36;
        let mut n = 0;
        for i in 0..size {
            // 有自己名字的是伺服器的特殊東西，外觀看不出是哪一類，不動
            if n >= room || !menu.slot(i).is_some_and(|s| s.is_present() && crate::menu::title(s).is_none() && wrong(s.kind())) { continue; }
            chest.shift_click(i);
            n += 1;
            bot.wait_ticks(3).await;
        }
        bot.wait_ticks(10).await;
        note(b, &chest.menu()?.slots()[..size])?;
        chest.close();
        bot.wait_ticks(10).await;
        room -= n;
        println!("        {}箱裡放錯類的拿出 {n} 格，等一下放回自己的箱子", KINDS[own]);
    }
    // 一次只搬空一個，背包才裝得下
    let Some(b) = vacate(there, used, |b| all.get(b).is_some_and(|p| p.is_some())) else { return Ok(()) };
    let (Some(at), whose) = (all.get(b).copied().flatten(), owner(b, &there(b))) else { return Ok(()) };
    if (room as i32) < used(b).max(1) { return Ok(()); }
    let chest = open(bot, at).await?;
    let menu = chest.menu()?;
    let size = menu.slots().len() - 36;
    for i in (0..size).filter(|&i| menu.slot(i).is_some_and(|s| s.is_present())).take(room) { chest.shift_click(i); bot.wait_ticks(3).await; }
    bot.wait_ticks(10).await;
    note(b, &chest.menu()?.slots()[..size])?;
    chest.close();
    bot.wait_ticks(10).await;
    println!("        沒有空箱子了，把只放一點{}的那個搬出來，給別類用", KINDS[whose]);
    Ok(())
}
/// 木桶和放歪的箱子搬空了才拆，拆完馬上放新的，位子才不會越來越少。搬不空就留著，下次回家再搬
pub async fn swap(bot: &Client) -> Try {
    // 這次上線試過不行的，不再每次回家都跑一趟
    static GIVEN: std::sync::Mutex<Vec<BlockPos>> = std::sync::Mutex::new(vec![]);
    let fresh = |p: &BlockPos| !GIVEN.lock().unwrap().contains(p);
    let mut old = build::relics(bot)?;
    old.retain(|a| fresh(&a.1));
    // 主屋的換完才換別的地方的，一趟最多 4 個
    if old.is_empty() { old = build::casks(bot)?; old.retain(|a| fresh(&a.1)); old.truncate(4); }
    let mut gaps = build::bays(bot)?;
    gaps.retain(fresh);
    if old.is_empty() && gaps.is_empty() { return Ok(()); }
    mood::topic("換箱子", 0);
    // 背包先空出來才拿得到新箱子。真的發生過：背包滿的，一個都沒拿到，四個木桶照樣拆了，沒有箱子放回去
    lighten(bot, &build::boxes(bot)?.unwrap_or_default()).await?;
    let need = gaps.len() + old.iter().filter(|a| again(a.0)).count();
    let new = || act::count(bot, &ItemKind::Chest.into());
    if new()? < need as i32 && let Err(e) = crate::manor::craft(bot, &[("chest".to_string(), need as i32)].into()).await { println!("        箱子沒做夠：{e}"); }
    // 真的發生過：箱子前面的地上多了一排土，底層的看不到
    for at in build::boxes(bot)?.unwrap_or_default().into_iter().take(KINDS.len()).flatten() {
        let p = at.south(1);
        if matches!(BlockKind::from(act::block(bot, p)?), BlockKind::Dirt | BlockKind::GrassBlock | BlockKind::Cobblestone) { front(bot, at).await?; act::break_block(bot, p).await?; bot.wait_ticks(10).await; }
    }
    for p in gaps { if let Err(e) = rack(bot, p).await { GIVEN.lock().unwrap().push(p); println!("        {} {} {} 沒放上箱子：{e}", p.x, p.y, p.z); } }
    lighten(bot, &build::boxes(bot)?.unwrap_or_default()).await?;
    let mut gone = 0;
    'next: for &(n, at) in &old {
        if again(n) && new()? == 0 { println!("        沒有新箱子可以換，舊的先不拆"); break; }
        let mut last = usize::MAX;
        loop {
            let room = act::room(bot)?.saturating_sub(2);
            if room == 0 { println!("        背包沒位子，箱子下次再換"); break 'next; }
            let chest = match open(bot, at).await { Ok(c) => c, Err(e) => { GIVEN.lock().unwrap().push(at); println!("        {} {} {} 的舊箱子打不開：{e}", at.x, at.y, at.z); continue 'next; } };
            let menu = chest.menu()?;
            let size = menu.slots().len() - 36;
            let full: Vec<usize> = (0..size).filter(|&i| menu.slot(i).is_some_and(|s| s.is_present())).collect();
            // 真的發生過：同一類的都滿了，拿出來又放回同一個，一直重複
            if full.len() >= last { chest.close(); bot.wait_ticks(10).await; println!("        {} {} {} 的東西沒別的地方放，下次再換", at.x, at.y, at.z); continue 'next; }
            last = full.len();
            for &i in full.iter().take(room) { chest.shift_click(i); bot.wait_ticks(3).await; }
            bot.wait_ticks(10).await;
            let left = note(n, &chest.menu()?.slots()[..size])?;
            chest.close();
            bot.wait_ticks(10).await;
            if left.trim().is_empty() {
                act::break_block(bot, at).await?;
                let _ = crate::trial::remove(&file(n));
                TAKEN.lock().unwrap().remove(&n);
                gone += 1;
                if again(n) { bot.wait_ticks(10).await; if let Err(e) = rack(bot, at).await { println!("        {} {} {} 沒放上箱子：{e}", at.x, at.y, at.z); } }
                lighten(bot, &build::boxes(bot)?.unwrap_or_default()).await?;
                continue 'next;
            }
            lighten(bot, &build::boxes(bot)?.unwrap_or_default()).await?;
        }
    }
    println!("        換箱子：拆了 {gone} 個舊的，還有 {} 個", old.len() - gone);
    build::remember(bot)
}
/// 拆掉以後要放一個新的回去的：最高那格不用，別的地方的（編號從 100 開始）要
fn again(n: usize) -> bool { !(TOP..100).contains(&n) }
/// 箱子裡有伺服器的裝備就拿出來比，比較好的帶走。看過不好的不再看。
/// 真的發生過：新春戰盔的外型不是頭盔，被當成雜物收走
pub async fn dress(bot: &Client, all: &[Option<BlockPos>]) -> Try {
    static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(vec![]);
    // 單獨一件比不過，留在箱子裡的護甲。全部看完再合起來比
    static LEFT: std::sync::Mutex<Vec<azalea::registry::item::ItemStack>> = std::sync::Mutex::new(vec![]);
    for (b, at) in all.iter().enumerate() {
        let Some(at) = *at else { continue };
        let odd: Vec<String> = there(b).lines().filter_map(|l| l.split_once(' ')).filter(|a| a.1.parse::<ItemKind>().is_err()).map(|a| a.1.to_string()).collect();
        if odd.iter().all(|k| SEEN.lock().unwrap().contains(k)) || act::room(bot)? == 0 { continue; }
        let chest = open(bot, at).await?;
        let menu = chest.menu()?;
        let size = menu.slots().len() - 36;
        for i in 0..size {
            let Some(s) = menu.slot(i).filter(|s| s.is_present()) else { continue };
            let Some(title) = crate::menu::title(s) else { continue };
            if act::prized(bot, s, true)? && act::room(bot)? > 0 { println!("        從箱子拿出 {title}"); chest.shift_click(i); bot.wait_ticks(5).await; } else {
                let mut left = LEFT.lock().unwrap();
                if act::armor(s) && !left.contains(s) { println!("        箱子裡的護甲：{}", crate::menu::words(s)); left.push(s.clone()); }
                SEEN.lock().unwrap().push(title);
            }
        }
        bot.wait_ticks(10).await;
        note(b, &chest.menu()?.slots()[..size])?;
        chest.close();
        bot.wait_ticks(10).await;
    }
    // 拆開放在不同箱子的一套也要找得到
    let has = |b: usize, t: &str| there(b).lines().filter_map(|l| l.split_once(' ')).any(|a| a.1 == t);
    let named = |i: &azalea::registry::item::ItemStack| crate::menu::title(i).unwrap_or_default();
    let lot: Vec<_> = LEFT.lock().unwrap().iter().filter(|i| (0..all.len()).any(|b| all[b].is_some() && has(b, &named(i)))).cloned().collect();
    let mut want: Vec<String> = act::wanted(bot, &lot)?.iter().map(named).collect();
    if want.is_empty() { return Ok(()); }
    if act::room(bot)? < want.len() { println!("        箱子裡有更好的一套，背包要空 {} 格才拿得了", want.len()); return Ok(()); }
    for (b, at) in all.iter().enumerate() {
        let Some(at) = *at else { continue };
        if !want.iter().any(|t| has(b, t)) { continue; }
        let chest = open(bot, at).await?;
        let menu = chest.menu()?;
        let size = menu.slots().len() - 36;
        for i in 0..size {
            let Some(t) = menu.slot(i).and_then(crate::menu::title) else { continue };
            let Some(n) = want.iter().position(|w| *w == t) else { continue };
            println!("        從箱子拿出 {t}，要穿整套");
            chest.shift_click(i);
            bot.wait_ticks(5).await;
            want.remove(n);
            // 之後又收回箱子的話，要重新看一次
            SEEN.lock().unwrap().retain(|s| *s != t);
            LEFT.lock().unwrap().retain(|s| named(s) != t);
        }
        bot.wait_ticks(10).await;
        note(b, &chest.menu()?.slots()[..size])?;
        chest.close();
        bot.wait_ticks(10).await;
    }
    if !want.is_empty() { println!("        箱子裡沒找到：{}", want.join("、")); }
    Ok(())
}
/// 走到前面放一個箱子
async fn rack(bot: &Client, at: BlockPos) -> Try { front(bot, at).await?; build::rack(bot, at).await }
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

/// 走到箱子前面。上面幾層的，也是站在地板上。南邊走不到就換別邊
async fn front(bot: &Client, at: BlockPos) -> Try {
    let Err(e) = south(bot, at).await else { return Ok(()) };
    let sides: Vec<BlockPos> = {
        let world = bot.world()?;
        let world = world.read();
        let open = |p: BlockPos| world.get_block_state(p).is_some_and(|s| s.is_collision_shape_empty());
        [at.north(1), at.east(1), at.west(1)].into_iter().flat_map(|p| (0..LAYERS as i32).map(move |n| p.down(n))).filter(|&p| open(p) && open(p.up(1)) && !open(p.down(1))).collect()
    };
    for p in sides { if go::travel(bot, p, true).await.is_ok() { return Ok(()); } }
    Err(e)
}
async fn south(bot: &Client, at: BlockPos) -> Try {
    let front = { let world = bot.world()?; let world = world.read(); (0..LAYERS as i32).map(|n| at.south(1).down(n)).find(|p| world.get_block_state(p.down(1)).is_some_and(|s| !s.is_collision_shape_empty())).unwrap_or(at.south(1)) };
    build::cross(bot, front).await?;
    if see::block_at(bot.position()?) != front { go::travel(bot, front, true).await?; }
    Ok(())
}
/// 走到第 n 個箱子前面打開
async fn open(bot: &Client, at: BlockPos) -> Try<azalea::container::handle::ContainerHandle> {
    front(bot, at).await?;
    act::unbox(bot, at).await
}

/// 把用不到的分類放好
pub async fn store(bot: &Client, all: &[Option<BlockPos>]) -> Try {
    mood::topic("整理箱子", 0);
    let need = build::missing(bot);
    // 蓋房子要的多留一點，但不能塞滿背包。真的發生過：橡木佔了 9 格，做好的鑽石鎬沒地方放
    put(bot, all, |k| if need.contains(&name(k)) { carry(k).max(4) } else { carry(k) }, &[]).await
}
/// 去地底挖石頭要帶的，每種留幾格。鐵錠和鑽石少了會以為裝備沒做齊，所以也帶著
/// 水桶也算裝備。真的發生過：清背包把空水桶收走，接著說裝備沒齊，莊園又拆不了
fn needed(k: ItemKind) -> usize {
    let s = name(k);
    if matches!(k, ItemKind::StonePickaxe | ItemKind::IronPickaxe) { return crate::manor::PICKS; }
    if k == ItemKind::PumpkinPie { return crate::feast::DISHES.len(); } // 料理每道各一格
    let tool = ["_sword", "_axe", "_pickaxe", "_shovel", "_hoe", "_helmet", "_chestplate", "_leggings", "_boots"].iter().any(|e| s.ends_with(e));
    (tool || ["mace", "shield", "bread", "cobblestone", "dirt", "torch", "bucket", "water_bucket", "flint_and_steel", "crafting_table", "chest", "stick", "golden_apple", "iron_ingot", "diamond", "fishing_rod"].contains(&s.as_str())) as usize
}
/// 只留去地底挖石頭要用的，其他全部分類放好。真的發生過：36 格每種留一格就滿了，挖到 y 42 就回來
pub async fn lighten(bot: &Client, all: &[Option<BlockPos>]) -> Try { put(bot, all, needed, &[]).await }
/// 出門只帶最強的兩把武器，沒穿的護甲都放進箱子
pub async fn disarm(bot: &Client, all: &[Option<BlockPos>]) -> Try {
    let extra = act::spares(bot)?;
    if extra.is_empty() { return Ok(()); }
    println!("        多的裝備 {} 件放箱子", extra.len());
    put(bot, all, |_| usize::MAX, &extra).await
}
/// 只把這幾種全部放進箱子，其他的照樣帶著。伺服器的好武器平常不收，這裡也要收。
/// 真的發生過：神話重錘不收進箱子，去地獄又要重錘收好了才出發，連續六趟都沒去成
pub async fn stow(bot: &Client, all: &[Option<BlockPos>], what: &[ItemKind]) -> Try {
    let extra = { let menu = bot.menu()?; let first = menu.player_slots_range(); first.filter(|&i| menu.slot(i).is_some_and(|s| s.is_present() && what.contains(&s.kind()))).collect::<Vec<_>>() };
    put(bot, all, |_| usize::MAX, &extra).await
}
/// bag 是背包每一格：第幾格、是什麼、值多少（幾個加還能用幾次）、平常收不收（好裝備和抽獎鑰匙不收）。
/// 回傳哪幾格要放進箱子，每種留最值錢的那幾格。
/// 真的發生過：鵝卵石 64 和 47 個各一格，留下 47 的，補牆要 48 塊，清完背包就說不夠，沒去狩獵
fn extras(bag: &[(usize, ItemKind, i32, bool)], keep: impl Fn(ItemKind) -> usize, extra: &[usize]) -> Vec<(usize, ItemKind)> {
    let mut seen = std::collections::HashMap::<ItemKind, usize>::new();
    let mut bag = bag.to_vec();
    bag.sort_by_key(|a| std::cmp::Reverse(a.2));
    bag.iter().filter(|&&(i, k, _, dear)| {
        if extra.contains(&i) { return true; }
        if dear { return false; }
        let n = seen.entry(k).or_default();
        *n += 1;
        *n > keep(k)
    }).map(|a| (a.0, a.1)).collect()
}
/// 每種東西前 keep 格留在身上，多的分類放好。extra 那幾格一定要放
async fn put(bot: &Client, all: &[Option<BlockPos>], keep: impl Fn(ItemKind) -> usize, extra: &[usize]) -> Try {
    let menu = bot.menu()?;
    let first = *menu.player_slots_range().start();
    let mut bag = vec![];
    for i in menu.player_slots_range() { if let Some(s) = menu.slot(i).filter(|s| s.is_present()) { bag.push((i, s.kind(), s.count() + see::uses(s) as i32, act::prized(bot, s, false)? || crate::lucky::needed(bot, s)?)); } }
    let spare: Vec<(usize, usize)> = extras(&bag, keep, extra).into_iter().map(|(i, k)| (i - first, sort(k))).collect();
    // 要換掉的舊箱子最後才放，不然永遠搬不空
    let old: Vec<usize> = build::relics(bot)?.into_iter().map(|a| a.0).collect();
    let mut left: Vec<usize> = vec![]; // 自己的箱子放不下的，最後放雜物箱
    for n in 0..KINDS.len() {
        let mut mine: Vec<usize> = spare.iter().filter(|a| a.1 == n).map(|a| a.0).collect();
        if n == KINDS.len() - 1 { mine.append(&mut left); }
        let mut order = homes(n, there);
        order.sort_by_key(|b| old.contains(b));
        for b in order {
        if mine.is_empty() { break; }
        if used(b) >= 27 { continue; } // 照紀錄已經滿了，不用再開一次
        let Some(at) = all.get(b).copied().flatten() else { continue };
        let chest = match open(bot, at).await { Ok(c) => c, Err(e) => { println!("        {}箱打不開，換下一個：{e}", KINDS[n]); continue; } };
        let menu = chest.menu()?;
        let size = menu.slots().len() - 36;
        if let Ok(before) = std::fs::read_to_string(file(b)) {
            let diff = home::changed(&before, &home::listed(&menu.slots()[..size]));
            if !diff.is_empty() { println!("        有人動過{}箱：{}", KINDS[n], diff.join("、")); mood::say(bot, Mood::Robbed); }
        }
        let first = *menu.player_slots_range().start();
        for &i in &mine { chest.shift_click(first + i); bot.wait_ticks(3).await; }
        // 箱子裡有抽獎鑰匙就拿出來用
        for i in 0..size { if let Some(s) = menu.slot(i) && crate::lucky::needed(bot, s)? { chest.shift_click(i); bot.wait_ticks(3).await; } }
        bot.wait_ticks(10).await;
        let menu = chest.menu()?;
        let stay: Vec<usize> = mine.iter().copied().filter(|&i| menu.slot(first + i).is_some_and(|s| s.is_present())).collect();
        let now = note(b, &menu.slots()[..size])?;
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
    // 滿的時候會認領別排的空箱子
    let far = order.len();
    order.extend((0..ALL).filter(|n| !order.contains(n)).collect::<Vec<_>>());
    for (i, n) in order.into_iter().enumerate() {
        if most == 0 { break; }
        let Some(at) = all.get(n).copied().flatten() else { continue };
        // 上面幾層照紀錄沒有的話就不開了
        if i >= far && !std::path::Path::new(&file(n)).exists() { continue; }
        if (n >= KINDS.len() || i >= far) && std::fs::read_to_string(file(n)).is_ok_and(|s| !s.lines().any(|l| l.split_once(' ').is_some_and(|a| a.1 == what))) { continue; }
        let chest = open(bot, at).await?;
        let menu = chest.menu()?;
        let size = menu.slots().len() - 36;
        for i in 0..size { if most > 0 && menu.slot(i).is_some_and(|s| s.is_present() && s.kind() == k) { chest.shift_click(i); most -= 1; bot.wait_ticks(3).await; } }
        bot.wait_ticks(10).await;
        note(n, &chest.menu()?.slots()[..size])?; // 自己拿的，下次不要當成被偷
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
        let mut hit = vec![];
        for i in 0..size {
            let Some(s) = menu.slot(i).filter(|s| s.is_present()) else { continue };
            let Some(left) = want.get_mut(&what(&name(s.kind()))).filter(|n| **n > 0) else { continue };
            chest.shift_click(i);
            hit.push(i);
            *left -= s.count();
            bot.wait_ticks(3).await;
        }
        bot.wait_ticks(10).await;
        let now = chest.menu()?;
        let stay: Vec<String> = hit.into_iter().filter_map(|i| now.slot(i).filter(|s| s.is_present())).map(|s| format!("{} {}", s.count(), name(s.kind()))).collect();
        if !stay.is_empty() { println!("        背包裝不下，沒拿到：{}", stay.join("、")); }
        note(n, &now.slots()[..size])?;
        chest.close();
        bot.wait_ticks(10).await;
    }
    let none: Vec<String> = want.iter().filter(|a| *a.1 > 0).map(|(k, n)| format!("{n} {k}")).collect();
    if !none.is_empty() { println!("        箱子裡沒找到：{}", none.join("、")); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 一個箱子只放一類：自己的先放，再認領全空的，別類有東西的不碰
    #[test]
    fn keeps_one_kind_in_each_box() {
        let there = |b: usize| match b { 3 | 9 => "1700 wheat", 17 => "33 oak_sapling\n1664 wheat", 11 => "44 crafting_table\n896 wheat", 0 => "39 raw_iron", 1 | 7 => "1600 cobblestone", _ => "" }.to_string();
        assert_eq!(owner(17, &there(17)), 3, "全是吃的和種子，就算那一類的");
        assert_eq!(owner(11, &there(11)), 5, "混著放的還是雜物箱");
        assert_eq!(owner(5, "384 wheat"), 5, "最下面一層不換類");
        let food = homes(3, there);
        assert!(food.starts_with(&[3, 9, 15, 17, 21, 23]) && food[6] == 22, "{food:?}");
        assert!([0, 1, 2, 4, 5, 7, 11].iter().all(|b| !food.contains(b)), "別類的和最下面一層的不放：{food:?}");
        assert!(!homes(5, there).contains(&17));
    }
    /// 2027-01-01 她真的箱子：只放刀的算裝備箱；沒有空箱子的時候，把只放一點的那個讓出來
    #[test]
    fn frees_a_box_that_is_hardly_used() {
        let there = |b: usize| match b { 7 => "1 折疊刀｜深海水母\n1 武士刀｜裂冰", 13 => "1 折疊刀｜封鎖線\n1 iron_sword", 17 => "1 屍鬼暗骨牌", 5 | 11 | 23 => "1 anvil", 0 | 6 | 12 | 18 => "9 coal", 1 | 19 => "9 stone", 2 | 8 | 14 | 20 => "9 oak_log", 4 | 22 => "1 iron_axe", _ => "57 bread" }.to_string();
        assert_eq!([7, 13, 17, 10, 1].map(|b| owner(b, &there(b))), [GEAR, GEAR, 5, 3, 1]);
        assert!(homes(GEAR, there).starts_with(&[4, 7, 13, 22]), "{:?}", homes(GEAR, there));
        let used = |b: usize| match b { 10 => 1, 16 => 3, 7 | 13 => 2, 4 => 10, _ => 20 };
        assert_eq!(vacate(there, used, |_| true), Some(10), "吃的借來的，只放一格");
        assert_eq!(vacate(|b| if b == 9 { String::new() } else { there(b) }, used, |_| true), None, "還有空箱子就不用搬");
        assert_eq!(vacate(there, |_| 27, |_| true), None, "都滿了就搬不了");
        assert_eq!(vacate(there, |b| if b == 10 { 1 } else { 27 }, |_| true), None, "別的箱子放不下就不搬");
        assert_eq!(vacate(there, used, |b| b < 10), Some(7), "還沒做的箱子不算");
    }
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
    /// 好裝備平常留在身上；去地獄前指定要收的，好裝備也要收，不然永遠出不了門
    #[test]
    fn stores_special_gear_only_when_told_to() {
        use ItemKind::*;
        let bag = [(9, Mace, 1, true), (10, DiamondAxe, 1, true), (11, IronSword, 1, false), (12, Bread, 1, false), (13, Bread, 1, false), (14, Diamond, 1, false)];
        assert_eq!(extras(&bag, |_| 0, &[]), [(11, IronSword), (12, Bread), (13, Bread), (14, Diamond)], "全部收，好裝備不算");
        assert_eq!(extras(&bag, |k| if k == Bread { 1 } else { 9 }, &[]), [(13, Bread)]);
        assert_eq!(extras(&bag, |_| usize::MAX, &[9, 10, 14]), [(9, Mace), (10, DiamondAxe), (14, Diamond)], "指定的一定收");
        assert_eq!(extras(&bag, |_| 0, &[12]).iter().filter(|a| a.1 == Bread).count(), 2);
    }
    /// 2026-12-31 她真的背包：鵝卵石留 64 個的那格，石鎬留最新的兩把
    #[test]
    fn keeps_the_fullest_stack_and_the_newest_pick() {
        use ItemKind::*;
        let bag = [(9, Cobblestone, 47, false), (10, StonePickaxe, 9, false), (11, Cobblestone, 64, false), (12, StonePickaxe, 132, false), (13, StonePickaxe, 61, false)];
        let mut put = extras(&bag, needed, &[]);
        put.sort_by_key(|a| a.0);
        assert_eq!(put, [(9, Cobblestone), (10, StonePickaxe)]);
    }
    #[test]
    fn sorts_things() {
        use ItemKind::*;
        for (k, n) in [(Diamond, 0), (RawIron, 0), (Coal, 0), (Cobblestone, 1), (Granite, 1), (Dirt, 1), (CobblestoneStairs, 1), (OakLog, 2), (OakPlanks, 2), (Stick, 2), (Bread, 3), (WheatSeeds, 3), (OakSapling, 3), (IronSword, 4), (StonePickaxe, 4), (Mace, 4), (LeafLitter, 5), (RoseBush, 5), (WrittenBook, 5)] {
            assert_eq!(KINDS[sort(k)], KINDS[n], "{}", k.to_str());
        }
    }
}
