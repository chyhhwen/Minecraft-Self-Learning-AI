//! 最好的裝備：金蘋果、獄髓裝。缺多少金子和遠古遺骸也在這裡算，挖是 dig.rs 的事。
//! 鑽石裝升級成獄髓裝，一件要一個獄髓錠和一個升級模板。模板原版只有堡壘遺跡的箱子有，去拿見 blaze.rs 的 Goal::Loot；
//! 有了第一個以後，每次先用 7 顆鑽石複製，留一個種
use crate::{act::{self, Try}, manor, see, stock::{self, Pile}};
use azalea::inventory::Menu;
use azalea::prelude::*;
use azalea::registry::builtin::{BlockKind, ItemKind, MenuKind};
use azalea::{BlockPos, block::BlockState, physics::collision::BlockWithShape};

pub const TEMPLATE: &str = "netherite_upgrade_smithing_template";
/// 先升級保命的，再來是劍和鎬
const SUIT: [&str; 6] = ["chestplate", "leggings", "helmet", "boots", "sword", "pickaxe"];
/// 複製一個模板要幾顆鑽石
const COPY: i32 = 7;
/// 金蘋果備幾個
const APPLES: i32 = 4;
/// 金錠平常留幾個做金靴子
const BOOTS: i32 = 4;

/// 接下來能做什麼
#[derive(Clone, Copy, Debug, PartialEq)]
enum Job { Copy, Ingot, Forge(&'static str) }
fn of(have: &Pile, k: &str) -> i32 { have.get(k).copied().unwrap_or(0) }
/// left 是還有哪幾件鑽石的可以升級，照 SUIT 的順序
fn next(have: &Pile, left: &[&'static str]) -> Option<Job> {
    let &first = left.first()?;
    if of(have, "netherite_ingot") == 0 && of(have, "netherite_scrap") >= 4 && of(have, "gold_ingot") >= 4 { return Some(Job::Ingot); }
    match of(have, TEMPLATE) {
        0 => None,
        // 只剩一個，還有好幾件要升級：先複製，不然用掉就沒了
        1 if left.len() > 1 => (of(have, "diamond") >= COPY && of(have, "netherrack") >= 1).then_some(Job::Copy),
        _ => (of(have, "netherite_ingot") >= 1).then_some(Job::Forge(first)),
    }
}
/// 還要挖幾塊遠古遺骸。沒有模板先湊一個錠就好，多的用不到
fn debris(have: &Pile, left: usize) -> i32 {
    let want = if of(have, TEMPLATE) == 0 { left.min(1) } else { left } as i32;
    ((want - of(have, "netherite_ingot")) * 4 - of(have, "netherite_scrap") - of(have, "ancient_debris")).max(0)
}
/// 還缺幾個金子，錠和粗金都算：金蘋果看有幾顆蘋果，獄髓錠看有幾個碎片
pub fn gold(have: &Pile, left: usize) -> i32 {
    // 一顆蘋果都沒有也先挖一份：有金子才會去打樹葉找蘋果，兩邊互相等就永遠做不成
    let apples = (APPLES - of(have, "golden_apple")).clamp(0, of(have, "apple").max(1));
    let ingots = if left > 0 { (of(have, "netherite_scrap") + of(have, "ancient_debris")) / 4 } else { 0 };
    (apples * 8 + ingots * 4 + BOOTS - of(have, "gold_ingot") - of(have, "raw_gold")).max(0)
}
/// 有金子卻沒蘋果，砍橡樹的時候多打一點樹葉
pub fn hungry(have: &Pile) -> bool { of(have, "golden_apple") < APPLES && of(have, "apple") == 0 && of(have, "gold_ingot") + of(have, "raw_gold") >= 8 }
/// 這次要燒的：有多少生鐵、粗金和遺骸就燒多少，最後變成什麼、幾個。
/// 真的發生過：生鐵收進箱子就沒再燒，鐵錠湊不到 12 個，一直在找鐵，不去挖蓋房子的石頭
pub fn smelts(have: &Pile) -> Pile { [("iron_ingot", "raw_iron"), ("gold_ingot", "raw_gold"), ("netherite_scrap", "ancient_debris")].into_iter().filter(|a| of(have, a.1) > 0).map(|a| (a.0.to_string(), of(have, a.1))).collect() }

/// 身上和背包裡還是鑽石的、沒有自己名字的（有名字的是伺服器的特殊東西，不動）
pub fn left(bot: &Client) -> azalea::Result<Vec<&'static str>> {
    let menu = bot.menu()?;
    let all: Vec<String> = menu.slots()[1..].iter().filter(|i| i.is_present() && crate::menu::title(i).is_none()).map(|i| crate::boxes::name(i.kind())).collect();
    Ok(SUIT.into_iter().filter(|s| all.contains(&format!("diamond_{s}"))).collect())
}
fn have(bot: &Client) -> azalea::Result<Pile> { Ok(stock::with(&stock::bag(bot)?, &crate::boxes::all())) }
/// 該不該去挖遠古遺骸，還要幾塊。要有鑽石鎬，和可以升級的鑽石裝
pub fn wants(bot: &Client) -> azalea::Result<i32> {
    let (have, left) = (have(bot)?, left(bot)?);
    if !left.contains(&"pickaxe") && of(&have, "netherite_pickaxe") == 0 && of(&have, "diamond_pickaxe") == 0 { return Ok(0); }
    Ok(debris(&have, left.iter().filter(|s| **s != "pickaxe").count()))
}
/// 該不該去堡壘遺跡找第一個模板：有鑽石裝可以升級、一個模板都沒有，又有金裝或做得出金靴子
pub fn seeks(bot: &Client) -> azalea::Result<bool> { Ok(lost(&have(bot)?, left(bot)?.len())) }
fn lost(have: &Pile, left: usize) -> bool { left > 0 && of(have, TEMPLATE) == 0 && (of(have, "gold_ingot") >= BOOTS || of(have, "golden_boots") + of(have, "golden_helmet") > 0) }
/// 站在家裡：做金蘋果，能升級的都升級。回傳做了什麼
pub async fn work(bot: &Client) -> Try {
    let mut pile = have(bot)?;
    let n = (APPLES - of(&pile, "golden_apple")).min(of(&pile, "apple")).min(of(&pile, "gold_ingot") / 8);
    // 已經有的也算在裡面，craft 才會真的多做
    if n > 0 { manor::craft(bot, &[("golden_apple".to_string(), of(&pile, "golden_apple") + n)].into()).await?; pile = have(bot)?; }
    for _ in 0..12 {
        let Some(job) = next(&pile, &left(bot)?) else { return Ok(()) };
        println!("        獄髓裝：{job:?}");
        match job {
            Job::Ingot => manor::craft(bot, &[("netherite_ingot".to_string(), 1)].into()).await?,
            Job::Copy => {
                manor::craft(bot, &[(TEMPLATE.to_string(), 1), ("diamond".to_string(), COPY), ("netherrack".to_string(), 1)].into()).await?;
                manor::bench(bot).await?;
                stock::make(bot, TEMPLATE, 1).await?;
            }
            Job::Forge(what) => forge(bot, what).await?,
        }
        let now = have(bot)?;
        if now == pile { return Err("材料沒變，先不做了".into()); }
        pile = now;
    }
    Ok(())
}
/// 在旁邊放一個工作用的方塊（鍛造台、鐵砧、堆肥桶），用完用 lift 收回來。上次沒收成、還在旁邊的就直接用
pub async fn set(bot: &Client, item: ItemKind) -> Try<BlockPos> {
    let is = |s: BlockState| BlockKind::from(s).to_str() == item.to_str();
    let me = see::block_at(bot.position()?);
    let at = {
        let world = bot.world()?;
        let world = world.read();
        let at = |p| world.get_block_state(p);
        [me.north(1), me.south(1), me.east(1), me.west(1)].into_iter().find(|&p| at(p).is_some_and(is)).or_else(|| spot(at, me)).ok_or_else(|| format!("旁邊沒地方放 {}", item.to_str()))?
    };
    if is(act::block(bot, at)?) { return Ok(at); }
    bot.hold(item)?;
    act::face(bot, act::aim(bot, at.down(1), true)?.ok_or("看不到地板")?).await?;
    bot.block_interact(at.down(1));
    for _ in 0..40 { bot.wait_ticks(1).await; if is(act::block(bot, at)?) { return Ok(at); } }
    Err(format!("{} 放不下去", item.to_str()).into())
}
/// 把 set 放的收回來，掉在旁邊的走過去撿。收不回來只印出來，不擋後面的事
pub async fn lift(bot: &Client, at: BlockPos) -> Try {
    let s = act::block(bot, at)?;
    if s.is_air() { return Ok(()); }
    let what = BlockKind::from(s).to_str();
    if let Err(e) = act::break_block(bot, at).await { println!("        {what} 收不回來：{e}"); }
    // 床會掉在枕頭那一格，離人兩格，站著不動撿不到
    for _ in 0..30 { act::fetch(bot, &see::Fence::default(), |k| k.to_str() == what)?; bot.wait_ticks(1).await; }
    act::press(bot, (None, false));
    Ok(())
}
/// 旁邊一格可以暫時放鍛造台的地方
fn spot(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos) -> Option<BlockPos> {
    [me.north(1), me.south(1), me.east(1), me.west(1)].into_iter().find(|&p| at(p).is_some_and(|s| s.is_air()) && at(p.up(1)).is_some_and(|s| s.is_collision_shape_empty()) && at(p.down(1)).is_some_and(|s| s.is_collision_shape_full()))
}
async fn forge(bot: &Client, what: &'static str) -> Try {
    manor::craft(bot, &[(TEMPLATE.to_string(), 1), ("netherite_ingot".to_string(), 1), ("smithing_table".to_string(), 1)].into()).await?;
    manor::bench(bot).await?;
    upgrade(bot, what).await
}
/// 在旁邊放一個鍛造台，把一件鑽石的升級，再把鍛造台收回來。材料要都在身上
pub async fn upgrade(bot: &Client, what: &str) -> Try {
    let (old, new): (ItemKind, ItemKind) = (format!("diamond_{what}").parse().map_err(|_| "沒有這種東西")?, format!("netherite_{what}").parse().map_err(|_| "沒有這種東西")?);
    if act::room(bot)? < 2 { return Err("背包太滿，不能換裝備".into()); }
    let me = see::block_at(bot.position()?);
    let at = set(bot, ItemKind::SmithingTable).await?;
    let did = async {
        // 台子放好了才脫，前面哪一步沒做成，盔甲都還穿著
        act::doff(bot, old).await?;
        let open = act::unbox(bot, at).await?;
        let work = async {
            if open.kind()? != Some(MenuKind::Smithing) { return Err("打開的不是鍛造台".into()); }
            act::put(&open, TEMPLATE.parse::<ItemKind>().map_err(|_| "沒有這種東西")?, Menu::SMITHING_TEMPLATE_SLOT, 1)?;
            act::put(&open, old, Menu::SMITHING_BASE_SLOT, 1)?;
            act::put(&open, ItemKind::NetheriteIngot, Menu::SMITHING_ADDITIONAL_SLOT, 1)?;
            for _ in 0..40 { bot.wait_ticks(1).await; if open.menu()?.slot(Menu::SMITHING_RESULT_SLOT).is_some_and(|i| i.kind() == new) { open.shift_click(Menu::SMITHING_RESULT_SLOT); bot.wait_ticks(5).await; return Try::Ok(()); } }
            Err("鍛造台沒有做出來".into())
        }.await;
        open.close(); // 沒做成的話，放進去的會自己回到背包
        bot.wait_ticks(5).await;
        work
    }.await;
    lift(bot, at).await?;
    act::wear(bot, me).await?; // 做成或沒做成都要穿回去
    did?;
    println!("        做好 {}", new.to_str());
    crate::mood::say(bot, crate::mood::Mood::Made);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pile(all: &[(&str, i32)]) -> Pile { all.iter().map(|&(k, n)| (k.to_string(), n)).collect() }
    /// 材料、模板、鑽石、還剩幾件的每一種組合：不會把最後一個模板用掉，也不會叫她做材料不夠的事
    #[test]
    fn every_mix_of_materials_is_safe() {
        let (mut n, mut seen) = (0, std::collections::HashSet::new());
        for t in 0..4 { for ingot in 0..3 { for scrap in 0..9 { for gold in [0, 3, 4, 9] { for gem in [0, 6, 7, 20] { for rack in 0..2 { for left in 0..=SUIT.len() {
            let have = pile(&[(TEMPLATE, t), ("netherite_ingot", ingot), ("netherite_scrap", scrap), ("gold_ingot", gold), ("diamond", gem), ("netherrack", rack)]);
            let job = next(&have, &SUIT[..left]);
            match job {
                Some(Job::Copy) => assert!(t >= 1 && gem >= COPY && rack >= 1 && left > 1),
                Some(Job::Ingot) => assert!(scrap >= 4 && gold >= 4 && ingot == 0 && left > 0),
                Some(Job::Forge(k)) => assert!(ingot >= 1 && (t >= 2 || t == 1 && left == 1) && k == SUIT[0], "{have:?} {left}"),
                None => assert!(left == 0 || t == 0 || ingot == 0 || t == 1 && left > 1),
            }
            seen.insert(job.map(|j| std::mem::discriminant(&j)));
            n += 1;
        } } } } } } }
        println!("試了 {n} 種組合");
        assert_eq!(seen.len(), 4, "每一種都要出現過");
    }
    /// 從一個模板開始，材料夠就能把六件全部升級完，最後一件才用掉種
    #[test]
    fn finishes_the_whole_suit() {
        let mut have = pile(&[(TEMPLATE, 1), ("netherite_scrap", 24), ("gold_ingot", 24), ("diamond", 35), ("netherrack", 64)]);
        let (mut left, mut n) = (SUIT.to_vec(), 0);
        while let Some(job) = next(&have, &left) {
            let mut add = |k: &str, n: i32| *have.entry(k.to_string()).or_default() += n;
            match job {
                Job::Copy => { add("diamond", -COPY); add("netherrack", -1); add(TEMPLATE, 1); }
                Job::Ingot => { add("netherite_scrap", -4); add("gold_ingot", -4); add("netherite_ingot", 1); }
                Job::Forge(k) => { assert_eq!(k, left.remove(0)); add("netherite_ingot", -1); add(TEMPLATE, -1); }
            }
            n += 1;
            assert!(n < 50 && have.values().all(|&n| n >= 0), "{have:?}");
        }
        assert!(left.is_empty(), "{left:?} {have:?}");
        assert_eq!(of(&have, "diamond"), 0);
    }
    /// 要挖多少金子和遺骸
    #[test]
    fn knows_how_much_to_mine() {
        assert_eq!(debris(&pile(&[]), 5), 4, "沒有模板先湊一個錠");
        assert_eq!(debris(&pile(&[(TEMPLATE, 1)]), 5), 20);
        assert_eq!(debris(&pile(&[(TEMPLATE, 1), ("netherite_ingot", 1), ("netherite_scrap", 3), ("ancient_debris", 2)]), 5), 11);
        assert_eq!((debris(&pile(&[]), 0), debris(&pile(&[("netherite_ingot", 9)]), 5)), (0, 0));
        assert_eq!(gold(&pile(&[]), 5), BOOTS + 8, "沒有蘋果也先挖一份");
        assert!(gold(&pile(&[]), 0) >= manor::GOLD, "不會一直不去挖");
        assert_eq!(gold(&pile(&[("golden_apple", 4)]), 0), BOOTS);
        assert_eq!(gold(&pile(&[("apple", 2), ("raw_gold", 3), ("gold_ingot", 1)]), 5), 16);
        assert_eq!(gold(&pile(&[("apple", 9), ("golden_apple", 4), ("netherite_scrap", 4)]), 5), 8);
        assert!(hungry(&pile(&[("raw_gold", 8)])) && !hungry(&pile(&[("raw_gold", 8), ("apple", 1)])) && !hungry(&pile(&[("raw_gold", 7)])));
    }
    /// 沒有模板才去找；拿到第一個以後就不再去，複製就好
    #[test]
    fn looks_for_only_the_first_template() {
        assert!(lost(&pile(&[("gold_ingot", 4)]), 1) && lost(&pile(&[("golden_boots", 1)]), 5));
        assert!(!lost(&pile(&[("gold_ingot", 3)]), 5) && !lost(&pile(&[("gold_ingot", 9)]), 0) && !lost(&pile(&[("gold_ingot", 9), (TEMPLATE, 1)]), 5));
    }
    #[test]
    fn names_are_real() {
        for k in [TEMPLATE, "netherite_ingot", "netherite_scrap", "ancient_debris", "golden_apple", "smithing_table"] { assert!(k.parse::<ItemKind>().is_ok(), "{k}"); }
        for s in SUIT { for m in ["diamond", "netherite"] { assert!(format!("{m}_{s}").parse::<ItemKind>().is_ok()); } }
    }
}
