//! 藥水：打架、著火、掉進岩漿的時候喝身上有的；有地獄疙瘩的話，在附魔區的釀造台自己釀。
//! 補血藥水在 act.rs 的 drink，這裡管其他的。有料理（feast.rs）就先吃料理，藥水比較難做
use crate::{act::{self, Try}, boxes, build, enchant, feast, hell, home, see::{self, Fence}, stock};
use azalea::entity::ActiveEffects;
use azalea::inventory::Menu;
use azalea::prelude::*;
use azalea::registry::builtin::{BlockKind, ItemKind, MenuKind, MobEffect, Potion};
use azalea::registry::item::{ItemComponentsExt, ItemStack, components::PotionContents};
use azalea::BlockPos;

/// 這瓶主要的效果。商店的藥水把效果寫在 custom_effects
fn effect(i: &ItemStack) -> Option<MobEffect> {
    if !matches!(i.kind(), ItemKind::Potion | ItemKind::SplashPotion) { return None; }
    let p = i.get_component::<PotionContents>()?;
    if let Some(e) = p.custom_effects.first() { return Some(e.id); }
    Some(match p.potion? {
        Potion::FireResistance | Potion::LongFireResistance => MobEffect::FireResistance,
        Potion::Strength | Potion::LongStrength | Potion::StrongStrength => MobEffect::Strength,
        Potion::Regeneration | Potion::LongRegeneration | Potion::StrongRegeneration => MobEffect::Regeneration,
        Potion::Swiftness | Potion::LongSwiftness | Potion::StrongSwiftness => MobEffect::Speed,
        Potion::TurtleMaster | Potion::LongTurtleMaster | Potion::StrongTurtleMaster => MobEffect::Resistance,
        Potion::SlowFalling | Potion::LongSlowFalling => MobEffect::SlowFalling,
        _ => return None,
    })
}
/// 現在的情況：會燒到、要打一場硬的、血不多、在往下掉
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Plight { pub hot: bool, pub tough: bool, pub weak: bool, pub falling: bool }
/// 該喝哪一種。have 是身上有的，on 是已經有的效果，有了就不再喝
fn pick(have: &[MobEffect], on: &[MobEffect], p: Plight) -> Option<MobEffect> {
    use MobEffect::*;
    [(FireResistance, p.hot), (SlowFalling, p.falling), (Regeneration, p.weak), (Resistance, p.weak && p.tough), (Strength, p.tough), (Speed, p.weak && p.tough)]
        .into_iter().filter(|a| a.1).map(|a| a.0).find(|e| have.contains(e) && !on.contains(e))
}
/// 照現在的情況吃一個料理或喝一瓶。回傳有了什麼效果
pub async fn sip(bot: &Client, p: Plight) -> Try<Option<MobEffect>> {
    let menu = bot.menu()?;
    let mut have: Vec<MobEffect> = menu.player_slots_range().filter_map(|n| effect(menu.slot(n)?)).collect();
    // 平常在地面燒到一下不值得吃掉一份
    let food = if p.tough || hell::inside(bot)? || bot.physics()?.is_in_lava() { feast::held(bot)? } else { vec![] };
    have.extend(food.iter().flat_map(|d| d.gives));
    if have.is_empty() { return Ok(None); }
    let on: Vec<MobEffect> = bot.component::<ActiveEffects>()?.0.keys().copied().collect();
    let Some(e) = pick(&have, &on, p) else { return Ok(None) };
    if let Some(d) = food.iter().find(|d| d.gives.contains(&e)) { feast::taste(bot, d).await?; return Ok(Some(e)); }
    act::quaff(bot, |i| effect(i) == Some(e)).await?;
    println!("        喝了藥水：{e:?}，血 {:.1}", bot.health()?);
    Ok(Some(e))
}

/// 釀什麼：加什麼進「粗製的藥水」。越前面越想要
const BREWS: [(&str, Potion); 4] = [("magma_cream", Potion::FireResistance), ("ghast_tear", Potion::Regeneration), ("blaze_powder", Potion::Strength), ("sugar", Potion::Swiftness)];
/// 一次釀三瓶，每一步 20 秒
const STEP: usize = 440;
/// 材料夠的話，這次釀哪一種。have 是身上加箱子裡的，had 是已經有幾瓶這種藥水
fn choose(have: &stock::Pile, had: impl Fn(Potion) -> usize) -> Option<(&'static str, Potion)> {
    let of = |k: &str| have.get(k).copied().unwrap_or(0);
    let powder = of("blaze_powder") + of("blaze_rod") * 2;
    if of("nether_wart") < 1 || powder < 1 || of("glass_bottle") + of("glass") / 3 * 3 < 3 { return None; }
    BREWS.into_iter().find(|&(k, p)| had(p) < 3 && match k {
        "blaze_powder" => powder >= 2, // 一個當燃料
        "magma_cream" => of(k) > 0 || of("slime_ball") > 0 && powder >= 2,
        "sugar" => of(k) > 0 || of("sugar_cane") > 0,
        _ => of(k) > 0,
    })
}
fn held(bot: &Client, p: Potion) -> usize { bot.menu().map_or(0, |m| m.player_slots_range().filter(|&n| m.slot(n).and_then(|i| i.get_component::<PotionContents>()).is_some_and(|c| c.potion == Some(p))).count()) }
fn stand(bot: &Client) -> Option<BlockPos> { build::placed("brewing_stand").into_iter().find(|&p| act::block(bot, p).is_ok_and(|s| BlockKind::from(s) == BlockKind::BrewingStand)) }

/// 在家裡先把材料帶上，沒做好的先做。回傳等一下要釀什麼
pub async fn pack(bot: &Client) -> Try<Option<(&'static str, Potion)>> {
    if stand(bot).is_none() { return Ok(None); }
    let have = stock::with(&stock::bag(bot)?, &boxes::all());
    let Some((k, p)) = choose(&have, |p| held(bot, p)) else { return Ok(None) };
    let mut need: stock::Pile = [("nether_wart".to_string(), 1), ("glass_bottle".to_string(), 3), ("blaze_powder".to_string(), 1)].into();
    *need.entry(k.to_string()).or_default() += 1;
    crate::manor::craft(bot, &need).await?;
    Ok(Some((k, p)))
}
/// 站在釀造台前面：三瓶水變成粗製的，再加 k 變成 want。中間等 40 秒
async fn brew(bot: &Client, k: &str, want: Potion) -> Try { brew_at(bot, stand(bot).ok_or("沒有釀造台")?, k, want).await }
pub async fn brew_at(bot: &Client, at: BlockPos, k: &str, want: Potion) -> Try {
    let open = act::unbox(bot, at).await?;
    if open.kind()? != Some(MenuKind::BrewingStand) { open.close(); return Err("打開的不是釀造台".into()); }
    let did = async {
        let find = |f: &dyn Fn(&ItemStack) -> bool| -> Try<Option<usize>> { let m = open.menu()?; Ok(m.player_slots_range().find(|&i| m.slot(i).is_some_and(|s| s.is_present() && f(s)))) };
        for _ in 0..3 { if let Some(i) = find(&|s| s.kind() == ItemKind::Potion && s.get_component::<PotionContents>().is_some_and(|c| c.potion == Some(Potion::Water)))? { open.shift_click(i); bot.wait_ticks(3).await; } }
        act::put(&open, ItemKind::BlazePowder, Menu::BREWING_STAND_FUEL_SLOT, 1)?;
        bot.wait_ticks(5).await;
        let more: ItemKind = k.parse().map_err(|_| "沒有這種東西")?;
        for what in [ItemKind::NetherWart, more] {
            act::put(&open, what, Menu::BREWING_STAND_INGREDIENT_SLOT, 1)?;
            let mut done = false;
            for t in 0..STEP { bot.wait_ticks(1).await; if t > 20 && open.menu()?.slot(Menu::BREWING_STAND_INGREDIENT_SLOT).is_none_or(|s| s.is_empty()) { done = true; break; } }
            if !done { return Err("釀了 22 秒還沒好".into()); }
            bot.wait_ticks(5).await;
        }
        Try::Ok(())
    }.await;
    for i in Menu::BREWING_STAND_BOTTLES_SLOTS.chain([Menu::BREWING_STAND_INGREDIENT_SLOT]) { open.shift_click(i); bot.wait_ticks(3).await; }
    open.close();
    bot.wait_ticks(10).await;
    did?;
    println!("        釀好 {} 瓶 {want:?}", held(bot, want));
    if held(bot, want) == 0 { Err("釀出來的不對".into()) } else { Ok(()) }
}
/// 出門以後順便去附魔區：能附魔就附，能釀就釀。gear 和 potion 是在家裡 pack 的時候決定的
pub async fn visit(bot: &Client, fence: &Fence, gear: bool, potion: Option<(&'static str, Potion)>) -> Try {
    if !gear && potion.is_none() { return Ok(()); }
    let table = enchant::table(bot).or_else(|| build::placed("enchanting_table").into_iter().next()).ok_or("沒有附魔區")?;
    if potion.is_some() { crate::farm::bottle(bot, fence, 3).await?; }
    enchant::enter(bot, table).await?;
    let did = async {
        if gear && let Err(e) = enchant::work(bot, table).await { println!("        附魔：{e}"); }
        if let Some((k, p)) = potion { brew(bot, k, p).await?; }
        Try::Ok(())
    }.await;
    // 走不出來就傳送回家，再從大門出去
    if enchant::exit(bot, table).await.is_err() { home::warp(bot).await?; build::leave(bot).await?; }
    let _ = act::halt(bot, see::block_at(bot.position()?)).await;
    did
}

#[cfg(test)]
mod tests {
    use super::*;
    use MobEffect::*;
    /// 著火先喝抗火；已經有的不重複喝；平常不喝
    #[test]
    fn drinks_what_helps_now() {
        let all = [Strength, FireResistance, Regeneration, Speed];
        let p = Plight { hot: true, tough: true, weak: true, falling: false };
        assert_eq!(pick(&all, &[], p), Some(FireResistance));
        assert_eq!(pick(&all, &[FireResistance], p), Some(Regeneration));
        assert_eq!(pick(&all, &[], Plight { tough: true, ..Default::default() }), Some(Strength));
        assert_eq!(pick(&all, &[Strength], Plight { tough: true, ..Default::default() }), None);
        assert_eq!(pick(&all, &[], Plight::default()), None);
        assert_eq!(pick(&[Speed], &[], Plight { hot: true, ..Default::default() }), None);
    }
    /// 先釀抗火藥水；粉末要留一個當燃料；已經有三瓶就換下一種
    #[test]
    fn brews_with_what_it_has() {
        let pile = |all: &[(&str, i32)]| -> stock::Pile { all.iter().map(|&(k, n)| (k.to_string(), n)).collect() };
        let base = [("nether_wart", 3), ("glass_bottle", 3)];
        let with = |more: &[(&str, i32)]| choose(&pile(&[&base[..], more].concat()), |_| 0).map(|a| a.0);
        assert_eq!(with(&[("blaze_rod", 1), ("magma_cream", 1)]), Some("magma_cream"));
        assert_eq!(with(&[("blaze_rod", 1), ("slime_ball", 1)]), Some("magma_cream"), "自己做岩漿球");
        assert_eq!(with(&[("blaze_rod", 1)]), Some("blaze_powder"));
        assert_eq!(with(&[("blaze_powder", 1)]), None, "只夠當燃料");
        assert_eq!(with(&[("blaze_powder", 1), ("sugar_cane", 1)]), Some("sugar"));
        assert_eq!(with(&[]), None);
        assert_eq!(choose(&pile(&[("nether_wart", 1), ("glass", 3), ("blaze_rod", 2), ("magma_cream", 1)]), |p| if p == Potion::FireResistance { 3 } else { 0 }).map(|a| a.0), Some("blaze_powder"));
    }
}
