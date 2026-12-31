//! 鐵砧：快壞的鑽石裝用鑽石補，附魔書合到裝備上。鐵錠夠多才做一個，放在工作台旁邊用，用完收回來。
//! 合不合得上、要幾級都是伺服器算的，這裡只看結果：原本的附魔一個都不能少，也不能太貴
use crate::{act::{self, Try}, boxes, build, enchant, manor, see, smith, stock::{self, Pile}};
use azalea::container::handle::ContainerHandle;
use azalea::inventory::{Menu, Player};
use azalea::prelude::*;
use azalea::registry::builtin::{ItemKind, MenuKind};
use azalea::registry::item::{ItemComponentsExt, ItemStack, components::{Damage, MaxDamage}};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 用久了會裂，裂了還能用
const ANVILS: [(ItemKind, &str); 3] = [(ItemKind::DamagedAnvil, "damaged_anvil"), (ItemKind::ChippedAnvil, "chipped_anvil"), (ItemKind::Anvil, "anvil")];
/// 一次最多放幾顆鑽石
const GEMS: i32 = 3;
/// 做一個要 31 個鐵錠，做完還要留幾個補裝備
const IRON: i32 = 31 + 36;
/// 一次最多花幾級
const DEAR: u16 = 12;
/// 剩不到這麼多才補。一顆鑽石補四分之一
const WORN: f32 = 0.25;

/// 什麼都沒做成的話，隔這麼久才再試。書合不上的時候才不會每次回家都試一遍
const AGAIN: Duration = Duration::from_secs(3600);
static IDLE: Mutex<Option<Instant>> = Mutex::new(None);

/// 可以拿去鐵砧的：鑽石和獄髓的，還有弓。有名字的是伺服器的特殊東西，不動。數字小的先
fn rank(i: &ItemStack) -> Option<usize> {
    if !i.is_present() || crate::menu::title(i).is_some() { return None; }
    enchant::rank(i.kind()).filter(|r| r.1 || i.kind() == ItemKind::Bow).map(|r| r.0)
}
/// 還剩幾成
fn whole(i: &ItemStack) -> f32 { i.get_component::<MaxDamage>().map_or(1., |m| 1. - i.get_component::<Damage>().map_or(0, |d| d.amount) as f32 / m.amount.max(1) as f32) }
/// 該用鑽石補了
fn worn(i: &ItemStack) -> bool { rank(i).is_some() && boxes::name(i.kind()).starts_with("diamond_") && whole(i) < WORN }
/// 可以合附魔書的。還沒附魔、家裡又有附魔台的先留著：合過書就不能再上附魔台
fn takes(i: &ItemStack, table: bool) -> bool { rank(i).is_some() && !(table && enchant::plain(i)) }
/// 伺服器給的結果可不可以要：等級夠、不太貴，原本的附魔都還在，沒有多詛咒，而且有變好
fn good(old: &ItemStack, new: &ItemStack, cost: u16, level: u32) -> bool {
    let (had, has) = (act::magic(old), act::magic(new));
    let sum = |a: &[(String, i32)]| a.iter().map(|e| e.1).sum::<i32>();
    new.is_present() && new.kind() == old.kind() && cost > 0 && cost <= DEAR && cost as u32 <= level
        && had.iter().all(|(k, n)| has.iter().any(|(j, m)| j == k && m >= n)) && has.iter().all(|(k, _)| !k.ends_with("_curse") || had.iter().any(|h| h.0 == *k)) && (sum(&has) > sum(&had) || whole(new) > whole(old) + 0.1)
}
/// 有沒有得做。gear 是身上的裝備，have 是身上加箱子裡的
fn wants<'a>(mut gear: impl Iterator<Item = &'a ItemStack>, have: &Pile, table: bool) -> bool {
    let of = |k: &str| have.get(k).copied().unwrap_or(0);
    gear.any(|i| of("diamond") > 0 && worn(i) || of("enchanted_book") > 0 && takes(i, table))
}

/// 站在家裡：有要補的或有附魔書才做
pub async fn work(bot: &Client) -> Try {
    let have = stock::with(&stock::bag(bot)?, &boxes::all());
    let of = |k: &str| have.get(k).copied().unwrap_or(0);
    let menu = bot.menu()?;
    if IDLE.lock().unwrap().is_some_and(|t| t.elapsed() < AGAIN) || bot.experience()?.level == 0 || act::room(bot)? < 6 || !wants(menu.slots()[1..].iter(), &have, enchant::table(bot).is_some()) { return Ok(()); }
    let name = match ANVILS.iter().find(|a| of(a.1) > 0) {
        Some(a) => a.1,
        None if act::lacks(bot)?.is_empty() && of("iron_ingot") + of("iron_block").min(3) * 9 >= IRON => "anvil",
        None => { println!("        有東西要用鐵砧，但是還沒有鐵砧，鐵錠要 {IRON} 個才做"); return Ok(()); }
    };
    // 鐵砧要用鎬才收得回來
    if act::picks_left(bot)? == 0 { return Ok(()); }
    let mut need: Pile = [(name.to_string(), 1)].into();
    if of("diamond") > 0 { need.insert("diamond".into(), of("diamond").min(GEMS)); }
    manor::craft(bot, &need).await?;
    if boxes::holds("enchanted_book") > 0 { boxes::some(bot, &build::boxes(bot)?.unwrap_or_default(), "enchanted_book", 4).await?; }
    manor::bench(bot).await?;
    let did = mend(bot).await;
    if !matches!(did, Ok(1..)) { *IDLE.lock().unwrap() = Some(Instant::now()); }
    did.map(|_| ())
}
/// 在旁邊放鐵砧，能補的補、能合的合，再收回來。材料要都在身上。回傳做了幾件
pub async fn mend(bot: &Client) -> Try<u32> {
    let kind = ANVILS.iter().map(|a| a.0).find(|&k| act::count(bot, &k.into()).is_ok_and(|n| n > 0)).ok_or("沒有鐵砧")?;
    let at = smith::set(bot, kind).await?;
    let did = async {
        // 穿著的先脫下來，做完再穿回去
        let menu = bot.menu()?;
        for k in Player::ARMOR_SLOTS.into_iter().filter_map(|n| menu.slot(n).filter(|i| rank(i).is_some()).map(|i| i.kind())) { act::doff(bot, k).await?; }
        let open = act::unbox(bot, at).await?;
        let did = if open.kind()? == Some(MenuKind::Anvil) { every(bot, &open).await } else { Err("打開的不是鐵砧".into()) };
        open.close(); // 沒做成的話，放進去的會自己回到背包
        bot.wait_ticks(5).await;
        did
    }.await;
    smith::lift(bot, at).await?;
    act::wear(bot, see::block_at(bot.position()?)).await?;
    did
}
async fn every(bot: &Client, open: &ContainerHandle) -> Try<u32> {
    let mut did = 0;
    let all = |f: &dyn Fn(&ItemStack) -> bool| -> Try<Vec<ItemStack>> { let m = open.menu()?; Ok(m.player_slots_range().filter_map(|n| m.slot(n).filter(|i| f(i)).cloned()).collect()) };
    let table = enchant::table(bot).is_some();
    if let Some(old) = all(&worn)?.first() && let Some(gem) = all(&|i| i.kind() == ItemKind::Diamond && crate::menu::title(i).is_none())?.first() { did += one(bot, open, old, gem).await? as u32; }
    // 有名字的書是伺服器的東西，不用
    for book in all(&|i| i.kind() == ItemKind::EnchantedBook && crate::menu::title(i).is_none())? {
        let mut gear = all(&|i| takes(i, table))?;
        gear.sort_by_key(rank);
        for old in gear { if one(bot, open, &old, &book).await? { did += 1; break; } }
    }
    Ok(did)
}
/// 把這件裝備和鑽石或附魔書放上去，結果好才拿。回傳有沒有做。
/// 每次都照內容重新找在哪一格：沒做成的放回去會換位置
async fn one(bot: &Client, open: &ContainerHandle, old: &ItemStack, with: &ItemStack) -> Try<bool> {
    let find = |what: &ItemStack| -> Try<usize> { let m = open.menu()?; Ok(m.player_slots_range().find(|&n| m.slot(n) == Some(what)).ok_or("要用的東西不見了")?) };
    *enchant::COST.lock().unwrap() = [0; 3];
    open.shift_click(find(old)?);
    bot.wait_ticks(3).await;
    let from = find(with)?;
    // 鑽石一次多放幾顆：用過一次就會變貴，分開補不划算
    for (i, right) in [(from, false)].into_iter().chain((0..with.count().min(GEMS)).map(|_| (Menu::ANVIL_SECOND_SLOT, true))).chain([(from, false)]) { if right { open.right_click(i) } else { open.left_click(i) } }
    let (mut new, mut cost) = (ItemStack::Empty, 0);
    for _ in 0..20 {
        bot.wait_ticks(1).await;
        (new, cost) = (open.menu()?.slot(Menu::ANVIL_RESULT_SLOT).cloned().unwrap_or(ItemStack::Empty), enchant::COST.lock().unwrap()[0]);
        if new.is_present() && cost > 0 { break; }
    }
    let ok = good(old, &new, cost, bot.experience()?.level);
    if ok {
        open.shift_click(Menu::ANVIL_RESULT_SLOT);
        bot.wait_ticks(10).await;
        println!("        鐵砧：{} 弄好了，花 {cost} 級", boxes::name(old.kind()));
    }
    for i in [Menu::ANVIL_FIRST_SLOT, Menu::ANVIL_SECOND_SLOT] { if open.menu()?.slot(i).is_some_and(|s| s.is_present()) { open.shift_click(i); bot.wait_ticks(3).await; } }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use azalea::registry::{data::Enchantment, item::components::{CustomName, Enchantments}};
    fn item(k: ItemKind, hurt: i32) -> ItemStack { ItemStack::from(k).with_component(Damage { amount: hurt }) }
    /// 只動沒有名字的鑽石、獄髓裝備和弓；快壞的鑽石裝才補
    #[test]
    fn touches_only_its_own_gear() {
        use ItemKind::*;
        for (k, ok) in [(DiamondSword, true), (NetheriteChestplate, true), (Bow, true), (IronSword, false), (StonePickaxe, false), (Shield, false), (Bread, false)] { assert_eq!(rank(&item(k, 0)).is_some(), ok, "{k:?}"); }
        // 鑽石鎬能用 1561 次
        for (k, hurt, ok) in [(DiamondPickaxe, 1485, true), (DiamondPickaxe, 1171, true), (DiamondPickaxe, 1170, false), (DiamondPickaxe, 0, false), (NetheritePickaxe, 2000, false), (IronPickaxe, 249, false)] { assert_eq!(worn(&item(k, hurt)), ok, "{k:?} {hurt}"); }
    }
    fn magic(i: ItemStack, all: &[(Enchantment, i32)]) -> ItemStack { i.with_component(Enchantments { levels: all.iter().cloned().collect() }) }
    /// 有名字的是伺服器的東西，不管多好、多破都不動
    #[test]
    fn leaves_named_gear_alone() {
        let named = item(ItemKind::DiamondPickaxe, 1485).with_component(CustomName { name: "神話鎬".into() });
        assert!(rank(&named).is_none() && !worn(&named) && !takes(&named, false));
    }
    /// 原本的附魔一個都不能少、等級不能變低；詛咒不要；還沒附魔的先留給附魔台
    #[test]
    fn never_loses_an_enchantment() {
        use Enchantment::*;
        let of = |all: &[(Enchantment, i32)]| magic(item(ItemKind::DiamondSword, 0), all);
        let old = of(&[(Sharpness, 3), (Looting, 1)]);
        for (new, ok) in [(of(&[(Sharpness, 3), (Looting, 1), (Unbreaking, 1)]), true), (of(&[(Sharpness, 4), (Looting, 1)]), true), (of(&[(Sharpness, 3), (Unbreaking, 3)]), false), (of(&[(Sharpness, 2), (Looting, 3)]), false), (of(&[(Sharpness, 3), (Looting, 1)]), false), (of(&[(Sharpness, 4), (Looting, 1), (VanishingCurse, 1)]), false)] { assert_eq!(good(&old, &new, 3, 30), ok, "{:?}", act::magic(&new)); }
        let bad = of(&[(VanishingCurse, 1)]);
        assert!(good(&bad, &of(&[(VanishingCurse, 1), (Mending, 1)]), 3, 30), "本來就有的詛咒不管");
        assert!(takes(&old, true) && takes(&item(ItemKind::DiamondSword, 0), false) && !takes(&item(ItemKind::DiamondSword, 0), true));
    }
    /// 等級不夠、太貴、沒有變好、換成別的東西都不要
    #[test]
    fn takes_only_a_better_result() {
        use ItemKind::*;
        let (old, new) = (item(DiamondPickaxe, 1485), item(DiamondPickaxe, 1095));
        assert!(good(&old, &new, 1, 5));
        assert!(!good(&old, &new, 0, 5), "還沒算好");
        assert!(!good(&old, &new, 6, 5) && good(&old, &new, DEAR, 30) && !good(&old, &new, DEAR + 1, 30));
        assert!(!good(&old, &old, 1, 5) && !good(&new, &old, 1, 5) && !good(&old, &ItemStack::Empty, 1, 5) && !good(&old, &item(DiamondSword, 0), 1, 5));
    }
    /// 有鑽石才補，有書才合
    #[test]
    fn works_only_when_there_is_something_to_do() {
        let pile = |all: &[(&str, i32)]| -> Pile { all.iter().map(|&(k, n)| (k.to_string(), n)).collect() };
        let (old, new) = ([item(ItemKind::DiamondPickaxe, 1485)], [item(ItemKind::DiamondPickaxe, 0)]);
        for (gear, have, ok) in [(&old, pile(&[]), false), (&old, pile(&[("diamond", 1)]), true), (&new, pile(&[("diamond", 1)]), false), (&new, pile(&[("enchanted_book", 1)]), true)] { assert_eq!(wants(gear.iter(), &have, false), ok); }
        assert!(!wants(new.iter(), &pile(&[("enchanted_book", 1)]), true), "還沒附魔的先留給附魔台");
        assert!(!wants([item(ItemKind::IronSword, 0)].iter(), &pile(&[("enchanted_book", 9)]), false));
    }
    /// 做鐵砧的鐵，配方加起來真的是 31 個
    #[test]
    fn an_anvil_takes_31_iron() {
        let p = stock::plan(&[("anvil".to_string(), 1)].into(), &Pile::new());
        assert_eq!(p.lack, [("iron_ingot".to_string(), 31)].into());
    }
}
