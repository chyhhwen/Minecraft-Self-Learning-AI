//! 蓋東西的材料：每種怎麼做、要先有什麼。設計圖要用新的方塊，在 RECIPES 加一行就好
use crate::act::{self, Try};
use azalea::{BlockPos, container::handle::ContainerHandleRef, prelude::*, registry::builtin::ItemKind};
use std::collections::BTreeMap;

/// 哪種東西有幾個
pub type Pile = BTreeMap<String, i32>;

/// 做什麼、一次做出幾個、怎麼排（一列一列，用 / 隔開）、每個字母是什麼
pub type Recipe = (&'static str, i32, &'static str, &'static [(char, &'static str)]);
/// 排在後面的只用得到前面的，所以照這個順序做就對了
const RECIPES: [Recipe; 73] = [
    ("oak_planks", 4, "L", &[('L', "oak_log")]),
    ("stick", 4, "P/P", &[('P', "oak_planks")]),
    ("torch", 4, "C/S", &[('C', "coal"), ('S', "stick")]),
    ("crafting_table", 1, "PP/PP", &[('P', "oak_planks")]),
    ("oak_slab", 6, "PPP", &[('P', "oak_planks")]),
    ("oak_stairs", 4, "P  /PP /PPP", &[('P', "oak_planks")]),
    ("oak_fence", 3, "PSP/PSP", &[('P', "oak_planks"), ('S', "stick")]),
    ("oak_fence_gate", 1, "SPS/SPS", &[('P', "oak_planks"), ('S', "stick")]),
    ("oak_door", 3, "PP/PP/PP", &[('P', "oak_planks")]),
    ("ladder", 3, "S S/SSS/S S", &[('S', "stick")]),
    ("chest", 1, "PPP/P P/PPP", &[('P', "oak_planks")]),
    ("barrel", 1, "PHP/P P/PHP", &[('P', "oak_planks"), ('H', "oak_slab")]),
    ("bowl", 4, "P P/ P ", &[('P', "oak_planks")]),
    ("furnace", 1, "CCC/C C/CCC", &[('C', "cobblestone")]),
    ("cobblestone_slab", 6, "CCC", &[('C', "cobblestone")]),
    ("cobblestone_stairs", 4, "C  /CC /CCC", &[('C', "cobblestone")]),
    ("stone_pickaxe", 1, "CCC/ S / S ", &[('C', "cobblestone"), ('S', "stick")]),
    ("iron_pickaxe", 1, "III/ S / S ", &[('I', "iron_ingot"), ('S', "stick")]),
    ("stone_hoe", 1, "CC/ S/ S", &[('C', "cobblestone"), ('S', "stick")]),
    ("stone_shovel", 1, "C/S/S", &[('C', "cobblestone"), ('S', "stick")]),
    ("cobbled_deepslate_slab", 6, "DDD", &[('D', "cobbled_deepslate")]),
    ("cobbled_deepslate_stairs", 4, "D  /DD /DDD", &[('D', "cobbled_deepslate")]),
    ("polished_deepslate", 4, "DD/DD", &[('D', "cobbled_deepslate")]),
    ("deepslate_bricks", 4, "PP/PP", &[('P', "polished_deepslate")]),
    ("chiseled_deepslate", 1, "H/H", &[('H', "cobbled_deepslate_slab")]),
    ("glass_pane", 16, "GGG/GGG", &[('G', "glass")]),
    ("hay_block", 1, "WWW/WWW/WWW", &[('W', "wheat")]),
    ("paper", 3, "SSS", &[('S', "sugar_cane")]),
    ("book", 1, "PP/PL", &[('P', "paper"), ('L', "leather")]),
    ("bookshelf", 1, "PPP/BBB/PPP", &[('P', "oak_planks"), ('B', "book")]),
    ("enchanting_table", 1, " B /DOD/OOO", &[('B', "book"), ('D', "diamond"), ('O', "obsidian")]),
    ("gold_block", 1, "GGG/GGG/GGG", &[('G', "gold_ingot")]),
    ("stone_bricks", 4, "SS/SS", &[('S', "stone")]),
    ("bricks", 1, "BB/BB", &[('B', "brick")]),
    ("brick_slab", 6, "BBB", &[('B', "bricks")]),
    ("brick_stairs", 4, "B  /BB /BBB", &[('B', "bricks")]),
    ("stone_brick_slab", 6, "BBB", &[('B', "stone_bricks")]),
    ("stone_brick_stairs", 4, "B  /BB /BBB", &[('B', "stone_bricks")]),
    ("sandstone", 1, "SS/SS", &[('S', "sand")]),
    ("polished_andesite", 4, "AA/AA", &[('A', "andesite")]),
    ("polished_granite", 4, "AA/AA", &[('A', "granite")]),
    ("raw_copper_block", 1, "CCC/CCC/CCC", &[('C', "raw_copper")]),
    ("bow", 1, " SX/S X/ SX", &[('S', "stick"), ('X', "string")]),
    ("melon_seeds", 1, "M", &[('M', "melon_slice")]),
    ("fishing_rod", 1, "  S/ SX/S X", &[('S', "stick"), ('X', "string")]),
    ("arrow", 4, "F/S/E", &[('F', "flint"), ('S', "stick"), ('E', "feather")]),
    ("glass_bottle", 3, "G G/ G ", &[('G', "glass")]),
    ("golden_helmet", 1, "GGG/G G", &[('G', "gold_ingot")]),
    ("golden_boots", 1, "G G/G G", &[('G', "gold_ingot")]),
    ("shears", 1, " I/I ", &[('I', "iron_ingot")]),
    ("blue_dye", 1, "F", &[('F', "cornflower")]),
    ("red_dye", 1, "F", &[('F', "poppy")]),
    ("yellow_dye", 1, "F", &[('F', "dandelion")]),
    ("pink_dye", 1, "F", &[('F', "pink_tulip")]),
    ("blue_wool", 1, "WF", &[('W', "white_wool"), ('F', "blue_dye")]),
    ("red_wool", 1, "WF", &[('W', "white_wool"), ('F', "red_dye")]),
    ("yellow_wool", 1, "WF", &[('W', "white_wool"), ('F', "yellow_dye")]),
    ("pink_wool", 1, "WF", &[('W', "white_wool"), ('F', "pink_dye")]),
    ("blaze_powder", 2, "R", &[('R', "blaze_rod")]),
    ("brewing_stand", 1, " R /CCC", &[('R', "blaze_rod"), ('C', "cobblestone")]),
    ("magma_cream", 1, "PS", &[('P', "blaze_powder"), ('S', "slime_ball")]),
    ("golden_apple", 1, "GGG/GAG/GGG", &[('G', "gold_ingot"), ('A', "apple")]),
    ("iron_sword", 1, "I/I/S", &[('I', "iron_ingot"), ('S', "stick")]),
    ("smithing_table", 1, "II/PP/PP", &[('I', "iron_ingot"), ('P', "oak_planks")]),
    ("netherite_ingot", 1, "SSS/SGG/GG ", &[('S', "netherite_scrap"), ('G', "gold_ingot")]),
    // 要先有一個才能複製，所以缺的時候不會自己去做，見 smith.rs
    (crate::smith::TEMPLATE, 2, "DTD/DND/DDD", &[('D', "diamond"), ('T', crate::smith::TEMPLATE), ('N', "netherrack")]),
    ("ender_eye", 1, "PE", &[('P', "blaze_powder"), ('E', "ender_pearl")]),
    ("composter", 1, "S S/S S/SSS", &[('S', "oak_slab")]),
    ("iron_block", 1, "III/III/III", &[('I', "iron_ingot")]),
    ("anvil", 1, "BBB/ I /III", &[('B', "iron_block"), ('I', "iron_ingot")]),
    ("white_bed", 1, "WWW/PPP", &[('W', "white_wool"), ('P', "oak_planks")]),
    ("firework_rocket", 3, "PG", &[('P', "paper"), ('G', "gunpowder")]),
    ("beacon", 1, "GGG/GNG/OOO", &[('G', "glass"), ('N', "nether_star"), ('O', "obsidian")]),
];
/// 要用熔爐燒的：燒出什麼、拿什麼燒
pub const SMELT: [(&str, &str); 7] = [("brick", "clay_ball"), ("iron_ingot", "raw_iron"), ("glass", "sand"), ("stone", "cobblestone"), ("gold_ingot", "raw_gold"), ("netherite_scrap", "ancient_debris"), ("baked_potato", "potato")];
/// 自己知道去哪裡拿的原料。做得出來、又只要這些的才會等材料；其他的缺了也算蓋好，有了再補
const FOUND: [&str; 3] = ["oak_log", "cobblestone", "cobbled_deepslate"];

/// 身上的東西。煤和炭都算煤
pub fn bag(bot: &Client) -> azalea::Result<Pile> {
    let menu = bot.menu()?;
    let mut all = Pile::new();
    for s in menu.player_slots_range().filter_map(|i| menu.slot(i)).filter(|s| s.is_present()) { *all.entry(crate::boxes::name(s.kind())).or_default() += s.count(); }
    Ok(with(&all, &Pile::new()))
}
/// 兩堆加起來
pub fn with(a: &Pile, b: &Pile) -> Pile {
    let mut all = Pile::new();
    for (k, n) in a.iter().chain(b) { *all.entry(if k == "charcoal" { "coal" } else { k }.to_string()).or_default() += n; }
    all
}

fn recipe(what: &str) -> Option<&'static Recipe> { RECIPES.iter().find(|r| r.0 == what) }
/// 深板岩圓石也做得出石鎬。真的發生過：鵝卵石用光，箱子裡有 826 個深板岩圓石，還是做不出石鎬，就一直不去挖石頭
const DEEP: Recipe = ("stone_pickaxe", 1, "CCC/ S / S ", &[('C', "cobbled_deepslate"), ('S', "stick")]);
/// 做 times 次要照哪個配方：平常用第一個，鵝卵石不夠、深板岩圓石夠才換
fn suited(r: &'static Recipe, times: i32, have: &Pile) -> &'static Recipe {
    let enough = |r: &Recipe| have.get(r.3[0].1).copied().unwrap_or(0) >= 3 * times;
    if r.0 == DEEP.0 && !enough(r) && enough(&DEEP) { &DEEP } else { r }
}
/// 不用先有一個自己就做得出來的
fn fresh(what: &str) -> Option<&'static Recipe> { recipe(what).filter(|r| r.3.iter().all(|a| a.1 != what)) }
/// 會不會做
pub fn known(what: &str) -> bool { recipe(what).is_some() }
/// 做一次要用哪些、各幾個
fn uses(r: &Recipe) -> Vec<(&'static str, i32)> { r.3.iter().map(|&(c, k)| (k, r.2.chars().filter(|&x| x == c).count() as i32)).collect() }
/// 只要 FOUND 裡的原料就做得出來
pub fn common(what: &str) -> bool { FOUND.contains(&what) || SMELT.iter().any(|s| s.0 == what && common(s.1)) || fresh(what).is_some_and(|r| r.3.iter().all(|a| common(a.1))) }

/// 要拿出來用的、要做的（做幾個，照順序）、還缺的原料
#[derive(Default, Debug, PartialEq)]
pub struct Plan { pub take: Pile, pub make: Vec<(&'static str, i32)>, pub lack: Pile }

/// 從 stock 拿 n 個 what，不夠就用原料做。made 是各做幾個，lack 是還缺的原料
fn get(stock: &mut Pile, what: &str, n: i32, out: &mut (Pile, Pile, Pile)) {
    let had = stock.get(what).copied().unwrap_or(0).min(n);
    if had > 0 { *stock.get_mut(what).unwrap() -= had; *out.0.entry(what.into()).or_default() += had; }
    let n = n - had;
    if n == 0 { return; }
    let Some(r) = fresh(what) else { *out.2.entry(what.into()).or_default() += n; return };
    let times = (n + r.1 - 1) / r.1;
    let r = suited(r, times, stock);
    for (k, m) in uses(r) { get(stock, k, m * times, out); }
    *out.1.entry(what.into()).or_default() += times * r.1;
    *stock.entry(what.into()).or_default() += times * r.1 - n;
}
/// 要湊齊 need，have 是身上加箱子裡的。先把現成的分好，剩的才拿去當原料
pub fn plan(need: &Pile, have: &Pile) -> Plan {
    let (mut stock, mut out) = (have.clone(), Default::default());
    let mut rest = Pile::new();
    for (k, &n) in need { let had = stock.get(k).copied().unwrap_or(0).min(n); if had > 0 { get(&mut stock, k, had, &mut out); } if n > had { rest.insert(k.clone(), n - had); } }
    for (k, n) in rest { get(&mut stock, &k, n, &mut out); }
    // 做的時候多出來、後面又用掉的，不是從箱子拿的
    for (k, n) in out.1.iter() { if let Some(t) = out.0.get_mut(k) { *t = (*t).min(have.get(k).copied().unwrap_or(0)); if *t == 0 && *n > 0 { out.0.remove(k); } } }
    Plan { take: out.0, make: RECIPES.iter().filter_map(|r| out.1.get(r.0).map(|&n| (r.0, n))).collect(), lack: out.2 }
}
/// 照順序看每一塊，手上的材料做得出來的挑出來，最多 most 塊
pub fn afford<'a>(all: impl IntoIterator<Item = &'a str>, have: &Pile, most: i32) -> Pile {
    let (mut stock, mut got, mut n, mut no) = (have.clone(), Pile::new(), 0, std::collections::HashSet::new());
    for k in all {
        if n >= most { break; }
        if no.contains(k) { continue; }
        let (mut left, mut out) = (stock.clone(), Default::default());
        get(&mut left, k, 1, &mut out);
        if !out.2.is_empty() { no.insert(k); continue; }
        (stock, n) = (left, n + 1);
        *got.entry(k.to_string()).or_default() += 1;
    }
    got
}

/// 正在蓋的還缺哪些原料，背包滿了也不要丟
pub static WANT: std::sync::Mutex<Vec<ItemKind>> = std::sync::Mutex::new(vec![]);

/// 一次最多做幾份。每份要點一下，太多的話一次送出去的點擊會太多
const BULK: i32 = 16;
/// 做 n 個 what，材料要先在身上。2×2 排得下的用背包做，其他的用旁邊的工作台
pub async fn make(bot: &Client, what: &str, n: i32) -> Try {
    let r = recipe(what).ok_or("不知道怎麼做")?;
    let k: ItemKind = what.parse().map_err(|_| "沒有這種東西")?;
    let of = || act::count(bot, &vec![k].into());
    let (want, mut miss) = (of()? + n, 0);
    while of()? < want {
        let times = ((want - of()? + r.1 - 1) / r.1).min(BULK);
        let Err(e) = batch(bot, suited(r, times, &bag(bot)?), k, times).await else { miss = 0; continue };
        // 伺服器慢的時候會沒拿到，最多連續試 4 次
        miss += 1;
        if miss >= 4 || e.to_string() == SHORT { return Err(e); }
        bot.wait_ticks(20).await;
    }
    println!("        做好 {n} 個 {what}");
    Ok(())
}
const SHORT: &str = "材料不夠";
async fn batch(bot: &Client, r: &Recipe, k: ItemKind, times: i32) -> Try { serve(bot, r, times, || act::count(bot, &vec![k].into())).await }
/// 照 r 排好做 times 份。of 是身上有幾個成品，變多了才算做好
pub async fn serve(bot: &Client, r: &Recipe, times: i32, of: impl Fn() -> azalea::Result<i32>) -> Try {
    let before = of()?;
    let small = r.2.split('/').count() <= 2 && r.2.split('/').all(|row| row.len() <= 2);
    let did = if small {
        let bag = bot.open_inventory()?;
        press(bot, &bag, r, times, 2, 1, 0).await
    } else {
        let at = table(bot)?.ok_or("旁邊沒有工作台")?;
        act::face(bot, act::aim(bot, at, false)?.ok_or("點不到工作台")?).await?;
        let table = bot.open_crafting_table_at_with_timeout_ticks(at, Some(40)).await?;
        press(bot, &table, r, times, 3, 1, 0).await
    };
    // 視窗關好才能做下一件事，剩在格子裡的會自己回到背包
    while bot.get_container()?.id() != 0 { bot.get_container()?.send_close(); bot.wait_ticks(1).await; }
    bot.wait_ticks(3).await;
    did?;
    for _ in 0..20 { if of()? > before { return Ok(()); } bot.wait_ticks(1).await; }
    Err("做好的東西沒進背包".into())
}
/// 把材料一個一個點進格子，再一次全部拿出來。wide 是格子幾格寬，first 是第一格，out 是成品那格
async fn press(bot: &Client, open: &ContainerHandleRef, r: &Recipe, times: i32, wide: usize, first: usize, out: usize) -> Try {
    bot.wait_ticks(2).await; // 等裡面的東西送來
    let menu = open.menu()?;
    let slots: Vec<usize> = menu.player_slots_range().collect();
    let mut left: Vec<(ItemKind, i32)> = slots.iter().map(|&i| menu.slot(i).map_or((ItemKind::Air, 0), |s| (s.kind(), s.count()))).collect();
    for (y, row) in r.2.split('/').enumerate() { for (x, c) in row.chars().enumerate() {
        let Some(&(_, what)) = r.3.iter().find(|a| a.0 == c) else { continue };
        let ok = |k: ItemKind| { let k = k.to_str().trim_start_matches("minecraft:"); k == what || what == "coal" && k == "charcoal" };
        // 一格裡只能放同一種，煤和炭不能混
        let kind = left.iter().find(|a| ok(a.0) && left.iter().filter(|b| b.0 == a.0).map(|b| b.1).sum::<i32>() >= times).ok_or(SHORT)?.0;
        let mut need = times;
        for (n, slot) in slots.iter().enumerate() {
            if need == 0 { break; }
            if left[n].0 != kind || left[n].1 == 0 { continue; }
            let put = left[n].1.min(need);
            open.left_click(*slot);
            for _ in 0..put { open.right_click(first + y * wide + x); }
            if left[n].1 > put { open.left_click(*slot); }
            left[n].1 -= put;
            need -= put;
        }
        bot.wait_ticks(1).await;
    } }
    // 成品要等伺服器算出來
    for _ in 0..40 {
        bot.wait_ticks(1).await;
        if open.menu()?.slot(out).is_some_and(|s| s.is_present()) { bot.wait_ticks(1).await; open.shift_click(out); bot.wait_ticks(4).await; return Ok(()); }
    }
    Err("沒有出現成品".into())
}
/// 手邊的工作台
fn table(bot: &Client) -> azalea::Result<Option<BlockPos>> {
    use azalea::registry::builtin::BlockKind;
    let me = crate::see::block_at(bot.position()?);
    let world = bot.world()?;
    let world = world.read();
    Ok((-4..=4).flat_map(|x| (-2..=3).flat_map(move |y| (-4..=4).map(move |z| me + BlockPos::new(x, y, z)))).filter(|&p| world.get_block_state(p).is_some_and(|s| BlockKind::from(s) == BlockKind::CraftingTable)).min_by_key(|p| (*p - me).length_squared()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pile(all: &[(&str, i32)]) -> Pile { all.iter().map(|&(k, n)| (k.to_string(), n)).collect() }
    /// 每個配方：字母都有說是什麼，用到的都排在前面，名字都是真的東西，排得進 3×3
    #[test]
    fn recipes_are_in_order() {
        for (i, r) in RECIPES.iter().enumerate() {
            assert!(r.0.parse::<ItemKind>().is_ok(), "{}", r.0);
            assert!(r.2.split('/').count() <= 3 && r.2.split('/').all(|w| w.len() <= 3));
            assert!(r.2.chars().all(|c| "/ ".contains(c) || r.3.iter().any(|a| a.0 == c)), "{}", r.0);
            for (k, n) in uses(r) { assert!(n > 0 && k.parse::<ItemKind>().is_ok(), "{k}"); assert!((k == r.0 || RECIPES.iter().position(|a| a.0 == k).is_none_or(|j| j < i)), "{} 要先有 {k}", r.0); }
        }
    }
    /// 跟遊戲自己的配方比對，一個都不能抄錯
    #[test]
    fn recipes_match_the_game() {
        use azalea::registry::holder::{default::{VANILLA_REGISTRY_CONTENTS, VANILLA_TAGS}, recipe::RecipeData};
        for r in RECIPES.iter().chain([&DEEP]) {
            let is = |a: &azalea::registry::holder::recipe::Ingredient, k: &str| a.allowed.contains(k.parse::<ItemKind>().unwrap(), &VANILLA_TAGS);
            let name = format!("{:?}", r.0.parse::<ItemKind>().unwrap());
            let gives = |t: &dyn std::fmt::Debug| { let t = format!("{t:?}"); t.contains(&format!(": {name},")) || t.contains(&format!("({name})")) };
            let ok = VANILLA_REGISTRY_CONTENTS.recipe.map.values().any(|d| match d {
                RecipeData::CraftingShaped { pattern, result, .. } => gives(result) && format!("{result:?}").contains(&format!("count: {}", r.1)) && pattern.pattern.join("/").len() == r.2.len()
                    && pattern.pattern.join("/").chars().zip(r.2.chars()).all(|(a, b)| if "/ ".contains(a) || "/ ".contains(b) { a == b } else { is(&pattern.key[&a], r.3.iter().find(|x| x.0 == b).unwrap().1) }),
                RecipeData::CraftingShapeless { ingredients, result, .. } => gives(result) && format!("{result:?}").contains(&format!("count: {}", r.1)) && {
                    let mut left: Vec<&str> = uses(r).iter().flat_map(|&(k, n)| vec![k; n as usize]).collect();
                    ingredients.len() == left.len() && ingredients.iter().all(|a| left.iter().position(|k| is(a, k)).map(|i| left.remove(i)).is_some())
                },
                _ => false,
            });
            assert!(ok, "{} 跟遊戲的配方不一樣：{:?}", r.0, VANILLA_REGISTRY_CONTENTS.recipe.map.values().filter(|d| format!("{d:?}").contains(&name)).take(3).collect::<Vec<_>>());
        }
    }
    /// 鵝卵石用光了就拿深板岩圓石做石鎬；鵝卵石夠就照舊，兩種都不夠就說缺鵝卵石
    #[test]
    fn makes_pickaxes_from_deepslate() {
        let want = pile(&[("stone_pickaxe", 2)]);
        let of = |all: &[(&str, i32)]| { let p = plan(&want, &pile(all)); (p.take, p.lack) };
        assert_eq!(of(&[("cobbled_deepslate", 826), ("cobblestone", 5), ("stick", 19)]), (pile(&[("cobbled_deepslate", 6), ("stick", 4)]), pile(&[])));
        assert_eq!(of(&[("cobbled_deepslate", 826), ("cobblestone", 6), ("stick", 19)]), (pile(&[("cobblestone", 6), ("stick", 4)]), pile(&[])));
        assert_eq!(of(&[("cobbled_deepslate", 5), ("stick", 19)]).1, pile(&[("cobblestone", 6)]));
    }
    #[test]
    fn plans_the_steps() {
        // 12 個柵欄：4 次，要 16 片木板和 8 根木棒，木棒再 4 片，一共 5 根原木
        let p = plan(&pile(&[("oak_fence", 12)]), &pile(&[("oak_log", 3)]));
        assert_eq!(p, Plan { take: pile(&[("oak_log", 3)]), make: vec![("oak_planks", 20), ("stick", 8), ("oak_fence", 12)], lack: pile(&[("oak_log", 2)]) });
        // 深板岩磚要先磨過
        assert_eq!(plan(&pile(&[("deepslate_bricks", 5)]), &pile(&[])).lack, pile(&[("cobbled_deepslate", 8)]));
        // 要直接拿來蓋的原木先留好，不會都做成木板
        let p = plan(&pile(&[("oak_log", 4), ("oak_planks", 8)]), &pile(&[("oak_log", 5)]));
        assert_eq!((p.lack, p.make), (pile(&[("oak_log", 1)]), vec![("oak_planks", 8)]));
        assert!(plan(&pile(&[("chest", 1)]), &pile(&[("chest", 2)])).make.is_empty());
    }
    #[test]
    fn knows_what_it_can_afford() {
        let have = pile(&[("oak_log", 1), ("cobblestone", 1)]);
        // 一根原木 4 片木板，石頭只有一個，玻璃沒有
        assert_eq!(afford(["cobblestone", "cobblestone", "glass", "oak_planks", "oak_planks", "oak_planks", "oak_planks", "oak_planks"], &have, 99), pile(&[("cobblestone", 1), ("oak_planks", 4)]));
        assert_eq!(afford(["cobblestone", "oak_planks"], &have, 1), pile(&[("cobblestone", 1)]));
        // 書櫃湊到 3 張皮革就先做一個；甘蔗夠的話只缺皮革
        let have = pile(&[("leather", 7), ("sugar_cane", 291), ("oak_log", 64)]);
        assert_eq!(afford(["bookshelf"; 15], &have, 99), pile(&[("bookshelf", 2)]));
        assert_eq!(plan(&pile(&[("bookshelf", 15)]), &have).lack, pile(&[("leather", 38)]));
        // 半磚一次做 6 個，剩的下一塊接著用
        assert_eq!(afford(vec!["cobblestone_slab"; 8], &pile(&[("cobblestone", 3)]), 99), pile(&[("cobblestone_slab", 6)]));
    }
    #[test]
    fn waits_only_for_what_it_can_find() {
        for k in ["oak_door", "stone_bricks", "deepslate_bricks", "furnace", "ladder", "barrel"] { assert!(common(k), "{k}"); }
        for k in ["glass_pane", "torch", "bookshelf", "blue_wool", "oak_leaves"] { assert!(!common(k), "{k}"); }
    }
}
