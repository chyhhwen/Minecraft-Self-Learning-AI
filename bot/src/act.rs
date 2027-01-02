//! 把 AI 選的動作在真遊戲裡做出來。每個動作都有時限，做不到就說原因，不會卡住。
use crate::see::{self, Fence};
use azalea::block::{BlockState, fluid_state::{FluidKind, FluidState}};
use azalea::bot::direction_looking_at;
use azalea::container::handle::{ContainerHandle, ContainerHandleRef};
use azalea::core::direction::Direction;
use azalea::ecs::query::With;
use azalea::entity::{LookDirection, metadata::{Item, ItemItem}};
use azalea::interact::pick::pick_block;
use azalea::inventory::{Menu, Player, operations::ThrowClick};
use azalea::mining::StopMiningBlockEvent;
use azalea::physics::collision::BlockWithShape;
use azalea::prelude::*;
use azalea::protocol::packets::game::{ServerboundPlayerAction, ServerboundUseItem, s_interact::InteractionHand, s_player_action};
use azalea::core::attribute_modifier_operation::AttributeModifierOperation;
use azalea::registry::item::{ItemComponentsExt, ItemStack, components::{AttributeModifier, AttributeModifiers, Enchantments, EquipmentSlot, EquipmentSlotGroup, Equippable, PotionContents}};
use azalea::registry::{HolderSet, builtin::{Attribute, MenuKind, MobEffect, Potion}, holder::default::VANILLA_TAGS, tags::blocks as tag};
use azalea::world::ChunkStorage;
use azalea::{BlockPos, EntityRef, SprintDirection, Vec3, WalkDirection};
use mc_self_learn::world::*;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

pub type Try<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
type Kinds = HolderSet<ItemKind>;

/// 沒做成的原因。shut 是問題出在哪一格，之後先避開，才不會一直試同一個地方
pub struct Fail { pub why: String, pub shut: Option<BlockPos> }

/// 上下左右各是幾度
const YAW: [f32; 4] = [180., 0., 90., -90.];
const AXES: [ItemKind; 4] = [ItemKind::DiamondAxe, ItemKind::IronAxe, ItemKind::StoneAxe, ItemKind::WoodenAxe];
const PICKS: [ItemKind; 3] = [ItemKind::IronPickaxe, ItemKind::StonePickaxe, ItemKind::WoodenPickaxe];
/// y 0 以下的石頭很硬，或沒有別的鎬了，鑽石鎬還能用這麼多次以上才拿來挖，不然留著挖黑曜石
pub const KEEP: u32 = 400;
/// 沒有別的鎬的時候，鑽石鎬可以用到剩這麼多次。黑曜石一個門只要 10 次
const LAST: u32 = 100;
/// 做不出新的鎬，鑽石鎬就用到剩這麼多次，還是留得住一個門的黑曜石
const DREGS: u32 = 20;
/// 沒有鎬了
pub const BARE: &str = "沒有鎬了，不用手挖石頭";
/// 正在當場做鎬。做的時候要挖一格放工作台，不能又跑去做鎬
static FORGING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
struct Forging;
impl Drop for Forging { fn drop(&mut self) { FORGING.store(false, Relaxed); } }
/// 做鎬的時候也會挖東西，繞回來會算不出型別，所以裝在盒子裡
fn smithy(bot: &Client, me: BlockPos) -> std::pin::Pin<Box<dyn Future<Output = Try> + Send + '_>> { Box::pin(crate::trek::picks(bot, me)) }
/// 要挖石頭，手上卻沒有鎬：先當場做，做不出來才用鑽石鎬。真的發生過：地底狩獵把石鎬挖斷了，
/// 鵝卵石、木棒、工作台都有，還是一直用手敲
async fn rearm(bot: &Client) -> Try {
    let gem = || see::lasts(bot, ItemKind::DiamondPickaxe).is_ok_and(|n| n > DREGS) && bot.hold(ItemKind::DiamondPickaxe).is_ok();
    let any = || PICKS.iter().any(|&p| bot.hold(p).is_ok());
    if FORGING.swap(true, Relaxed) { gem(); return Ok(()); }
    let _done = Forging;
    if let Err(e) = smithy(bot, see::block_at(bot.position()?)).await { println!("        {e}"); }
    // 還沒有家的時候什麼都沒有，只能用手
    if any() || gem() || crate::build::door().is_none() { Ok(()) } else { Err(BARE.into()) }
}
/// 石鎬和鐵鎬還能挖幾次
pub fn picks_left(bot: &Client) -> azalea::Result<u32> { see::total(bot, &PICKS) }

/// 拿著這個一秒能打多少傷害。看的是伺服器寫在東西上的數字，因為商店賣的木劍可能比鐵劍還強。空手是 2，鐵劍是 9.6
fn power(i: &impl ItemComponentsExt) -> f64 {
    // 怪物被打後半秒內不會再受傷，所以一秒最多算兩下
    sum(i, Attribute::AttackDamage, 1., true) * sum(i, Attribute::AttackSpeed, 4., true).min(2.)
}
/// 本來是 base，拿在手上（hand）或穿上以後變成多少
fn sum(i: &impl ItemComponentsExt, what: Attribute, base: f64, hand: bool) -> f64 {
    let (mut add, mut more, mut times) = (base, 0., 1.);
    for m in i.get_component::<AttributeModifiers>().iter().flat_map(|a| &a.modifiers) {
        let on = match m.slot {
            EquipmentSlotGroup::Any => true,
            EquipmentSlotGroup::Mainhand | EquipmentSlotGroup::Hand => hand,
            EquipmentSlotGroup::Offhand => false,
            _ => !hand,
        };
        if m.kind != what || !on { continue; }
        match m.modifier.operation {
            AttributeModifierOperation::AddValue => add += m.modifier.amount,
            AttributeModifierOperation::AddMultipliedBase => more += m.modifier.amount,
            AttributeModifierOperation::AddMultipliedTotal => times *= 1. + m.modifier.amount,
        }
    }
    add * (1. + more) * times
}
/// 這件護甲多能保命。韌性和加的血量算一半。附魔沒算
fn tough(i: &impl ItemComponentsExt) -> f64 {
    // 百分比的加成要有底才算得出來：生命本來是 20，護甲當成 15。真的發生過：底是 0，整套新春裝都被算成比較差
    let more = |what, base: f64| sum(i, what, base, false) - base;
    more(Attribute::Armor, 15.) + (more(Attribute::ArmorToughness, 4.) + more(Attribute::MaxHealth, 20.)) / 2.
}
/// 身上每件護甲的數值：護甲、韌性、生命、抗擊退，和算出來多能保命
pub fn gear(bot: &Client) -> azalea::Result<Vec<String>> {
    let show = |i: &ItemStack| format!("{}：護甲 {:.1}，韌性 {:.1}，生命 {:.1}，抗擊退 {:.2}，總分 {:.2}", crate::menu::title(i).unwrap_or(i.kind().to_str().into()), sum(i, Attribute::Armor, 0., false), sum(i, Attribute::ArmorToughness, 0., false), sum(i, Attribute::MaxHealth, 0., false), sum(i, Attribute::KnockbackResistance, 0., false), tough(i));
    Ok(bot.menu()?.slots().iter().filter(|i| i.is_present() && ["_helmet", "_chestplate", "_leggings", "_boots"].iter().any(|e| i.kind().to_str().ends_with(e))).map(show).collect())
}
/// k 跟這件鐵甲是不是穿同一個地方
fn same_place(k: ItemKind, iron: ItemKind) -> bool {
    let end = |k: ItemKind| k.to_str().rsplit('_').next().unwrap_or("").to_string();
    k == iron || iron != ItemKind::Shield && worn_at(iron).is_some() && end(k) == end(iron)
}
/// 這次連線試過戴不上的帽子
static NOHAT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(vec![]);
/// 指定不能收走的東西，一行一個名字（寫一部分就行）。護甲和武器不看這個，看哪個好
const WEAR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/wear.txt");
fn picked(i: &ItemStack) -> bool { crate::menu::title(i).is_some_and(|t| std::fs::read_to_string(WEAR).unwrap_or_default().lines().map(str::trim).any(|l| !l.is_empty() && t.contains(l))) }
/// 護甲、韌性、血量上限：伺服器給的底和每一項加成
pub type Body = [(f64, Vec<AttributeModifier>); 3];
pub const BODY: [Attribute; 3] = [Attribute::Armor, Attribute::ArmorToughness, Attribute::MaxHealth];
/// 這些數字一共能承受多少傷害。用遊戲的公式，一下 5、10、20 點的平均
fn stands(armor: f64, tough: f64, hp: f64) -> f64 {
    [5., 10., 20.].iter().map(|d| hp / (1. - (armor - d / (2. + tough / 4.)).max(armor * 0.2).min(20.) / 25.)).sum::<f64>() / 3.
}
/// 這件穿著的時候，對第 n 個數字的加成
fn adds(i: &ItemStack, n: usize) -> Vec<AttributeModifier> {
    i.get_component::<AttributeModifiers>().iter().flat_map(|a| &a.modifiers).filter(|m| m.kind == BODY[n] && !matches!(m.slot, EquipmentSlotGroup::Mainhand | EquipmentSlotGroup::Hand | EquipmentSlotGroup::Offhand)).map(|m| m.modifier.clone()).collect()
}
/// 是哪一套的，說明裡寫的
fn suit(i: &ItemStack) -> Option<String> { crate::menu::lore(i).iter().find(|l| l.contains("套裝")).map(|l| l.split_whitespace().next().unwrap_or("").to_string()) }
/// 伺服器有 RPG 裝備，所以四件同一套的一定贏過散裝，兩套之間才比耐打。湊不齊一套就穿最耐打的搭配
const SUIT: f64 = 1e6;
/// 印出來的時候把上面加的分拿掉
fn real(score: f64) -> f64 { if score >= SUIT { score / SUIT } else { score } }
fn whole(on: &[&ItemStack]) -> f64 { if on.len() == 4 && suit(on[0]).is_some_and(|s| on.iter().all(|i| suit(i).as_ref() == Some(&s))) { SUIT } else { 1. } }
/// 給人看的附魔，[中文名字, 等級]。伺服器自己加的沒有中文，就照原本的名字
pub fn enchants(i: &ItemStack) -> Vec<(String, i32)> {
    const NAMES: [(&str, &str); 42] = [("protection", "保護"), ("fire_protection", "火焰保護"), ("blast_protection", "爆炸保護"), ("projectile_protection", "投射物保護"), ("feather_falling", "輕盈"), ("respiration", "水中呼吸"), ("aqua_affinity", "親水性"), ("thorns", "尖刺"), ("depth_strider", "深海漫遊"), ("frost_walker", "冰霜行者"), ("soul_speed", "靈魂疾走"), ("swift_sneak", "迅捷潛行"), ("sharpness", "鋒利"), ("smite", "不死剋星"), ("bane_of_arthropods", "節肢剋星"), ("knockback", "擊退"), ("fire_aspect", "燃燒"), ("looting", "掠奪"), ("sweeping_edge", "橫掃之刃"), ("efficiency", "效率"), ("silk_touch", "絲綢之觸"), ("unbreaking", "耐久"), ("fortune", "幸運"), ("mending", "修補"), ("power", "強力"), ("punch", "衝擊"), ("flame", "火焰"), ("infinity", "無限"), ("density", "緻密"), ("breach", "破甲"), ("wind_burst", "風爆"), ("impaling", "魚叉"), ("riptide", "波濤"), ("loyalty", "忠誠"), ("channeling", "喚雷"), ("multishot", "分裂箭矢"), ("quick_charge", "快速上弦"), ("piercing", "貫穿"), ("lunge", "突刺"), ("luck_of_the_sea", "海洋的祝福"), ("lure", "魚餌"), ("vanishing_curse", "消失詛咒")];
    let mut all: Vec<_> = magic(i).into_iter().map(|(k, n)| (NAMES.iter().find(|a| a.0 == k).map_or(k.replace('_', " "), |a| a.1.into()), n)).collect();
    all.sort();
    all
}
/// 給人看的加成，像「生命 +12」「攻擊 +5%」
pub fn pluses(i: &ItemStack) -> Vec<String> {
    let name = |k: Attribute| match k { Attribute::Armor => "護甲".into(), Attribute::ArmorToughness => "韌性".into(), Attribute::MaxHealth => "生命".into(), Attribute::KnockbackResistance => "擊退抗性".into(), Attribute::MovementSpeed => "移動速度".into(), Attribute::AttackDamage => "攻擊".into(), Attribute::AttackSpeed => "攻擊速度".into(), Attribute::Luck => "幸運".into(), k => format!("{k:?}") };
    let show = |k: Attribute, m: &AttributeModifier| if m.operation != AttributeModifierOperation::AddValue || k == Attribute::KnockbackResistance { format!("{} {:+.0}%", name(k), m.amount * 100.) } else { format!("{} {}{}", name(k), if m.amount < 0. { "" } else { "+" }, (m.amount * 100.).round() / 100.) };
    i.get_component::<AttributeModifiers>().iter().flat_map(|a| &a.modifiers).filter(|m| m.modifier.amount != 0.).map(|m| show(m.kind, &m.modifier)).collect()
}
/// 附魔的名字和等級
pub fn magic(i: &ItemStack) -> Vec<(String, i32)> { i.get_component::<Enchantments>().iter().flat_map(|e| &e.levels).map(|(e, n)| (azalea::Identifier::from(e.clone()).path().to_string(), *n)).collect() }
/// 四件的「保護」加起來少受多少傷害：一級 4%，最多 80%。回傳能承受的傷害變幾倍
fn warded(levels: i32) -> f64 { 1. / (1. - levels.clamp(0, 20) as f64 * 0.04) }
fn shelter(on: &[&ItemStack]) -> f64 { warded(on.iter().flat_map(|i| magic(i)).filter(|m| m.0 == "protection").map(|m| m.1).sum()) * whole(on) }
/// 把 off 脫掉、換上 on，一共能承受多少傷害，整套的另外加分
fn suited(body: &Body, off: &[&ItemStack], on: &[&ItemStack]) -> f64 {
    let [a, t, h] = [0, 1, 2].map(|n| {
        let mut all = body[n].1.clone();
        // 伺服器會改掉編號，找不到同編號的就找一樣多的；也會把四件的合成一筆，那就直接扣掉。真的發生過：對不上，新春的加血算了兩次
        for mut m in off.iter().flat_map(|i| adds(i, n)) {
            if let Some(at) = all.iter().position(|a| a.id == m.id).or(all.iter().position(|a| a.operation == m.operation && (a.amount - m.amount).abs() < 0.001)) { all.remove(at); }
            else if m.operation == AttributeModifierOperation::AddValue && (!body[n].1.is_empty() || n == 2 && body[n].0 > 20. + m.amount) { m.amount = -m.amount; all.push(m); }
        }
        all.extend(on.iter().flat_map(|i| adds(i, n)));
        crate::most(body[n].0, &all)
    });
    stands(a, t, h) * shelter(on)
}
/// 好這麼多才換，免得差不多的一直換來換去
const BETTER: f64 = 1.03;
/// 這次連線換上去以後，伺服器給的數字反而變差的搭配
static POOR: std::sync::Mutex<Vec<Vec<String>>> = std::sync::Mutex::new(vec![]);
fn called(i: &ItemStack) -> String { crate::menu::title(i).unwrap_or(crate::boxes::name(i.kind())) }
/// 要換哪幾件，和換去哪個位置
type Change = Vec<(ItemKind, ItemStack)>;
/// 四件護甲怎麼搭配最耐打：現在的分數、最好的分數、要換哪幾件。身上、背包裡的和 more 都算
fn outfit(bot: &Client, more: &[ItemStack]) -> azalea::Result<(f64, f64, Change)> {
    let menu = bot.menu()?;
    let mut all: Vec<(ItemKind, Vec<Option<ItemStack>>)> = vec![];
    for (iron, ..) in GEAR {
        if iron == ItemKind::Shield || worn_at(iron).is_none() { continue; }
        let mut can = vec![Some(on(bot, iron)?).filter(|i| i.is_present())];
        can.extend(menu.player_slots_range().filter_map(|n| menu.slot(n)).chain(more).filter(|i| worn_as(i, iron) && !(iron == ItemKind::IronHelmet && NOHAT.lock().unwrap().contains(&called(i)))).map(|i| Some(i.clone())));
        // 太多件的話，只比單件看起來最好的幾件，不然搭配太多算不完
        can[1..].sort_by(|a, b| b.as_ref().map_or(0., tough).total_cmp(&a.as_ref().map_or(0., tough)));
        can.truncate(6);
        all.push((iron, can));
    }
    Ok(mix(&crate::BODY.lock().unwrap().clone(), &all, &POOR.lock().unwrap()))
}
/// 每個位置有哪幾件可以選（第一件是身上的），挑最耐打的搭配。poor 是試過會變差的
fn mix(body: &Body, all: &[(ItemKind, Vec<Option<ItemStack>>)], poor: &[Vec<String>]) -> (f64, f64, Change) {
    let off: Vec<&ItemStack> = all.iter().filter_map(|a| a.1[0].as_ref()).collect();
    let now = suited(body, &off, &off);
    let mut best = (now, vec![]);
    for n in 1..all.iter().map(|a| a.1.len()).product::<usize>() {
        let mut left = n;
        let pick: Vec<usize> = all.iter().map(|a| { let i = left % a.1.len(); left /= a.1.len(); i }).collect();
        let on: Vec<&ItemStack> = all.iter().zip(&pick).filter_map(|(a, &i)| a.1[i].as_ref()).collect();
        let change = || all.iter().zip(&pick).filter(|(_, i)| **i > 0).filter_map(|(a, &i)| Some((a.0, a.1[i].clone()?))).collect::<Vec<_>>();
        let good = suited(body, &off, &on);
        // 空著的位置，有得穿就穿
        if good > best.0 && (good > now * BETTER || off.len() < on.len()) && !poor.contains(&change().iter().map(|c| called(&c.1)).collect()) { best = (good, change()); }
    }
    (now, best.0, best.1)
}
/// 是不是護甲
pub fn armor(i: &ItemStack) -> bool { GEAR.iter().any(|g| g.0 != ItemKind::Shield && worn_as(i, g.0)) }
/// 箱子裡的護甲合起來看，該拿哪幾件出來穿。身上是完整一套的話，一件一件比永遠都比較差。
/// 真的發生過：180,400 金幣買的神話套裝，四件都被收進箱子，三個多小時沒穿
pub fn wanted(bot: &Client, boxed: &[ItemStack]) -> azalea::Result<Vec<ItemStack>> {
    let menu = bot.menu()?;
    let mine = |i: &ItemStack| menu.player_slots_range().any(|n| menu.slot(n) == Some(i));
    Ok(outfit(bot, boxed)?.2.into_iter().map(|c| c.1).filter(|i| !mine(i)).collect())
}
/// 只換這一件的話，會不會比現在穿的耐打
fn beats(bot: &Client, iron: ItemKind, i: &ItemStack) -> azalea::Result<bool> {
    let worn = GEAR.iter().map(|g| g.0).filter(|&k| k != ItemKind::Shield && worn_at(k).is_some()).map(|k| Ok((k, on(bot, k)?))).collect::<azalea::Result<Vec<_>>>()?;
    if worn.iter().all(|w| w.0 != iron || w.1.is_empty()) { return Ok(true); }
    let of = |new: bool| worn.iter().map(|w| if new && w.0 == iron { i } else { &w.1 }).filter(|i| i.is_present()).collect::<Vec<_>>();
    let body = crate::BODY.lock().unwrap().clone();
    let off = of(false);
    Ok(suited(&body, &off, &of(true)) > suited(&body, &off, &off) * BETTER)
}
/// 這個東西能不能穿在這件鐵甲的位置。伺服器的裝備外型可能是別的東西，所以也看它寫著穿哪裡
fn worn_as(i: &ItemStack, iron: ItemKind) -> bool {
    if !i.is_present() { return false; }
    let armor = ["_helmet", "_chestplate", "_leggings", "_boots"].iter().any(|e| i.kind().to_str().ends_with(e));
    same_place(i.kind(), iron) || !armor && crate::menu::title(i).is_some() && i.get_component::<Equippable>().is_some_and(|e| sent(e.slot) == Some(iron))
}
/// 伺服器送來的穿戴位置是哪一件。遊戲的編號是手 0、腳 1、腿 2、胸 3、頭 4、左手 5，函式庫卻照手、左手、腳、腿、胸、頭的順序讀，差了一格。
/// 真的發生過：戰盔被當成胸甲，穿不上去
fn sent(slot: EquipmentSlot) -> Option<ItemKind> {
    match slot { EquipmentSlot::Chest => Some(ItemKind::IronHelmet), EquipmentSlot::Legs => Some(ItemKind::IronChestplate), EquipmentSlot::Feet => Some(ItemKind::IronLeggings), EquipmentSlot::Offhand => Some(ItemKind::IronBoots), _ => None }
}
/// 出門帶幾把武器
const ARMS: usize = 2;
/// 是不是武器。鎬不算；伺服器的武器外型可能是別的東西，夠強就算
fn arm(i: &ItemStack) -> bool {
    let s = i.kind().to_str();
    i.is_present() && (["_sword", "_axe", "_spear"].iter().any(|e| s.ends_with(e)) || matches!(i.kind(), ItemKind::Mace | ItemKind::Trident) || crate::menu::title(i).is_some() && !s.ends_with("_pickaxe") && power(i) >= GOOD)
}
/// 每把武器是（第幾格, 多強, 是不是斧頭），哪幾格不用帶。留最強兩把；兩把都不是斧頭的話，多留一把砍樹
fn extra_arms(all: &[(usize, f64, bool)]) -> Vec<usize> {
    let mut all = all.to_vec();
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut rest = all.split_off(ARMS.min(all.len()));
    if !all.iter().any(|a| a.2) && let Some(n) = rest.iter().position(|a| a.2) { rest.remove(n); }
    rest.into_iter().map(|a| a.0).collect()
}
/// 背包裡不用帶出門的裝備在哪幾格：第三把以後的武器，和沒穿的護甲。先 wear 過，剩下的就是比較差的
pub fn spares(bot: &Client) -> azalea::Result<Vec<usize>> {
    let menu = bot.menu()?;
    let bag = || menu.player_slots_range().filter_map(|n| menu.slot(n).filter(|i| i.is_present()).map(|i| (n, i)));
    let mut out = extra_arms(&bag().filter(|a| arm(a.1)).map(|(n, i)| (n, power(i), i.kind().to_str().ends_with("_axe"))).collect::<Vec<_>>());
    out.extend(bag().filter(|(_, i)| GEAR.iter().any(|&(iron, ..)| iron != ItemKind::Shield && worn_as(i, iron) && on(bot, iron).is_ok_and(|now| now.is_present()))).map(|a| a.0));
    Ok(out)
}
/// 伺服器的裝備裡，比身上穿的還好，或排得進最強兩把武器的：不能收進箱子。boxed 是它現在在箱子裡，一樣強就不用換
pub fn prized(bot: &Client, i: &ItemStack, boxed: bool) -> azalea::Result<bool> {
    if !i.is_present() || crate::menu::title(i).is_none() { return Ok(false); }
    let menu = bot.menu()?;
    if armor(i) { return Ok(outfit(bot, if boxed { std::slice::from_ref(i) } else { &[] })?.2.iter().any(|c| c.1 == *i)); }
    if !arm(i) { return Ok(picked(i)); }
    let mine = power(i);
    Ok(mine >= GOOD && menu.player_slots_range().filter_map(|n| menu.slot(n)).filter(|a| arm(a) && if boxed { power(*a) >= mine } else { power(*a) > mine }).count() < ARMS)
}
/// 背包裡最強的兩把武器是什麼，太弱的不算。強的在前面
pub fn arms(bot: &Client) -> azalea::Result<Vec<ItemKind>> {
    let menu = bot.menu()?;
    let mut all: Vec<_> = menu.player_slots_range().filter_map(|n| menu.slot(n)).filter(|i| arm(i)).map(|i| (i.kind(), power(i))).filter(|a| a.1 >= GOOD).collect();
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    all.truncate(ARMS);
    Ok(all.into_iter().map(|a| a.0).collect())
}
/// 至少要這麼強才敢正面打，鐵劍剛好可以
const GOOD: f64 = 9.;
/// 背包裡最強的武器在哪一格、多強。比空手好才算
fn weapon(bot: &Client) -> azalea::Result<Option<(usize, f64)>> {
    let menu = bot.menu()?;
    Ok(menu.player_slots_range().filter_map(|n| menu.slot(n).filter(|i| i.is_present()).map(|i| (n, power(i)))).filter(|w| w.1 > 2.1).max_by(|a, b| a.1.total_cmp(&b.1)))
}
/// 拿起最強的武器，回傳是不是本來就拿著
pub fn wield(bot: &Client) -> Try<bool> {
    let Some((slot, best)) = weapon(bot)? else { return Ok(true) };
    if power(&bot.get_held_item()?) >= best { return Ok(true); }
    let hotbar = *bot.menu()?.hotbar_slots_range().start();
    grab(bot, slot, hotbar)?;
    Ok(false)
}
/// 進技能模式以前，把最好的武器放在第 9 格拿著，希望冷卻的時候還有武器可以用。
/// 這台伺服器做不到：看過 14 次，第 9 格都跟前 8 格一樣換成書。所以打精英怪不用魔法，見 magic::NINTH
pub fn ninth(bot: &Client) -> Try {
    let Some((slot, _)) = weapon(bot)? else { return Ok(()) };
    let last = *bot.menu()?.hotbar_slots_range().end();
    if slot != last { bot.open_inventory()?.hotbar_swap(slot, 8); }
    bot.set_selected_hotbar_slot(8);
    Ok(())
}
/// 現在手上拿的是像樣的武器
pub fn wielding(bot: &Client) -> azalea::Result<bool> { Ok(power(&bot.get_held_item()?) >= GOOD) }
/// 技能冷卻的時候，用手上的武器和盾牌打。不喝藥、不換東西，因為背包是鎖住的
pub async fn parry(bot: &Client, at: BlockPos) -> Try<u32> {
    let mut up = false;
    let did = bout(bot, at, &mut up).await;
    if up { lower(bot); }
    did
}
/// 把背包第 slot 格拿到手上
pub fn grab(bot: &Client, slot: usize, hotbar: usize) -> Try {
    if slot >= hotbar { bot.set_selected_hotbar_slot((slot - hotbar) as u8); }
    else { bot.open_inventory()?.hotbar_swap(slot, bot.selected_hotbar_slot()?); }
    Ok(())
}
/// 是不是補血藥水：喝的或丟的都算。商店的藥水把效果寫在 custom_effects
fn cure(i: &ItemStack) -> bool {
    matches!(i.kind(), ItemKind::Potion | ItemKind::SplashPotion) && i.get_component::<PotionContents>().is_some_and(|p| {
        matches!(p.potion, Some(Potion::Healing | Potion::StrongHealing)) || p.custom_effects.iter().any(|e| e.id == MobEffect::InstantHealth)
    })
}
/// 血剩一半以下、又有補血藥水就用一瓶。回傳有沒有用
pub async fn drink(bot: &Client) -> Try<bool> {
    if bot.health()? > HURT { return Ok(false); }
    quaff(bot, cure).await
}
/// 用一瓶 f 說可以的藥水，喝的或丟的都行。沒有就回傳 false
pub async fn quaff(bot: &Client, f: impl Fn(&ItemStack) -> bool) -> Try<bool> {
    let menu = bot.menu()?;
    let Some(slot) = menu.player_slots_range().find(|&n| menu.slot(n).is_some_and(&f)) else { return Ok(false) };
    let splash = menu.slot(slot).is_some_and(|i| i.kind() == ItemKind::SplashPotion);
    // 喝完會少一瓶；可以喝好幾次的，是說明變了
    let all = || bot.menu().map(|m| { let mut all: Vec<ItemStack> = m.slots()[m.player_slots_range()].iter().filter(|i| f(i)).cloned().collect(); all.sort_by_key(|i| format!("{i:?}")); all });
    let (before, now) = (all()?, bot.direction()?);
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    grab(bot, slot, *menu.hotbar_slots_range().start())?;
    // 丟的要丟在自己腳下
    bot.set_direction(now.y_rot(), if splash { 90. } else { now.x_rot() });
    bot.wait_ticks(2).await;
    let d = bot.direction()?;
    bot.write_packet(ServerboundUseItem { hand: InteractionHand::MainHand, seq: 0, y_rot: d.y_rot(), x_rot: d.x_rot() });
    let mut used = false;
    for _ in 0..50 {
        bot.wait_ticks(1).await;
        used = all()? != before;
        if used { break; }
    }
    bot.set_direction(now.y_rot(), now.x_rot());
    if used { Ok(true) } else { Err("藥水用不了".into()) }
}
/// 左手該換成什麼。血剩不到四成五就拿不死圖騰，會死的那一下能救回來；補到七成五再換回盾牌
fn left(now: ItemKind, hp: f32, totem: bool, shield: bool) -> Option<ItemKind> {
    match now {
        ItemKind::TotemOfUndying => (hp >= 0.75 && shield).then_some(ItemKind::Shield),
        _ => (hp < 0.45 && totem).then_some(ItemKind::TotemOfUndying),
    }
}
/// 照血量換左手拿的東西。回傳有沒有換
pub async fn ward(bot: &Client) -> Try<bool> {
    let menu = bot.menu()?;
    let find = |k: ItemKind| menu.player_slots_range().find(|&n| menu.slot(n).is_some_and(|i| i.is_present() && i.kind() == k));
    let now = menu.slot(Player::OFFHAND_SLOT).map_or(ItemKind::Air, |i| i.kind());
    let hp = bot.health()? / *crate::MOST.lock().unwrap();
    if hp <= 0. { return Ok(false); }
    let Some(k) = left(now, hp, find(ItemKind::TotemOfUndying).is_some(), find(ItemKind::Shield).is_some()) else { return Ok(false) };
    let from = find(k).ok_or("東西不見了")?;
    let bag = bot.open_inventory()?;
    for n in [from, Player::OFFHAND_SLOT, from] { bag.left_click(n); }
    bot.wait_ticks(3).await;
    println!("        左手換成 {}，血 {:.1}", k.to_str(), bot.health()?);
    Ok(true)
}
/// 要做的裝備和各要幾個鐵錠。劍和盾牌便宜又最能保命，先做；再來是最擋傷害的。都齊了才用鑽石做更好的，見 gems
const GEAR: [(ItemKind, ItemKind, u32); 7] = [
    (ItemKind::IronSword, ItemKind::DiamondSword, 2),
    (ItemKind::Shield, ItemKind::Shield, 1),
    (ItemKind::IronChestplate, ItemKind::DiamondChestplate, 8),
    (ItemKind::IronLeggings, ItemKind::DiamondLeggings, 7),
    (ItemKind::IronHelmet, ItemKind::DiamondHelmet, 5),
    (ItemKind::IronBoots, ItemKind::DiamondBoots, 4),
    (ItemKind::Bucket, ItemKind::WaterBucket, 3),
];
/// 做這件裝備還要幾片木板
pub fn planks_for(what: ItemKind) -> u32 { if what == ItemKind::Shield { 6 } else { 0 } }
/// 穿在背包畫面的哪一格，盾牌拿在左手，劍和水桶不用穿
fn worn_at(what: ItemKind) -> Option<usize> {
    let head = *Player::ARMOR_SLOTS.start();
    Some(head + match what {
        ItemKind::IronHelmet => 0,
        ItemKind::IronChestplate => 1,
        ItemKind::IronLeggings => 2,
        ItemKind::IronBoots => 3,
        ItemKind::Shield => return Some(Player::OFFHAND_SLOT),
        _ => return None,
    })
}

/// 現在穿著的這件，沒穿就是空的。開著箱子的時候，Client::menu 前幾格是箱子的東西，所以一定要看背包畫面。
/// 真的發生過：把箱子裡的當成身上穿的，同一頂頭盔每次回家都拿出來又收回去
fn on(bot: &Client, what: ItemKind) -> azalea::Result<ItemStack> {
    bot.query_self::<&azalea::entity::inventory::Inventory, _>(|i| worn_at(what).and_then(|n| i.inventory_menu.slot(n)).cloned().unwrap_or(ItemStack::Empty))
}
/// 打架要的都齊了：劍、盾牌和四件護甲。水桶不算，少一個水桶不用躲怪物
pub fn armored(bot: &Client) -> azalea::Result<bool> { Ok(lacks(bot)?.iter().all(|l| l.0 == ItemKind::Bucket)) }
/// 用最好的武器，一秒大約打多少。邊退邊打的時候跳砍比較少，就不多算
pub fn might(bot: &Client) -> azalea::Result<f64> { Ok(weapon(bot)?.map_or(2., |w| w.1)) }
/// 還沒有的裝備，照順序，和各要幾個鐵錠
pub fn lacks(bot: &Client) -> azalea::Result<Vec<(ItemKind, u32)>> { Ok(absent(bot)?.iter().map(|g| (g.0, g.2)).collect()) }
/// 還沒有的裝備：鐵的和鑽石的各是什麼
pub fn missing(bot: &Client) -> azalea::Result<Vec<(ItemKind, ItemKind)>> { Ok(absent(bot)?.iter().map(|g| (g.0, g.1)).collect()) }
fn absent(bot: &Client) -> azalea::Result<Vec<(ItemKind, ItemKind, u32)>> {
    let menu = bot.menu()?;
    let has = |&(iron, gem, _): &(ItemKind, ItemKind, u32)| {
        // 商店買的或撿到的，不比鐵的差就不用再做
        let good = |i: &ItemStack| i.is_present() && (i.kind() == iron || i.kind() == gem || iron == ItemKind::IronSword && arm(i) && power(i) >= power(&iron));
        menu.slots()[menu.player_slots_range()].iter().any(good) || on(bot, iron).is_ok_and(|i| good(&i) || worn_as(&i, iron) && !beats(bot, iron, &ItemStack::from(iron)).unwrap_or(true))
    };
    Ok(GEAR.into_iter().filter(|g| !has(g)).collect())
}

/// 鐵的都齊了，鑽石又夠，就做更好的：先劍（2 顆），再胸甲（8 顆）、護腿、頭盔、靴子，一共 26 顆。已經有一樣好或更好的就不做。n 是有幾顆鑽石，沒有木頭就先不做劍
pub fn gems(bot: &Client, n: u32) -> azalea::Result<Option<ItemKind>> {
    let menu = bot.menu()?;
    let any = |f: &dyn Fn(ItemKind) -> bool| menu.slots()[1..].iter().any(|i| i.is_present() && f(i.kind()));
    let wood = any(&|k| k == ItemKind::Stick || k.to_str().ends_with("_log")) || planks(bot)?.is_some();
    // 商店買的、獄髓的，不比鑽石的差就不用再做
    let better = |k: ItemKind| menu.slots()[1..].iter().any(|i| i.is_present() && same_slot(i.kind(), k) && if k == ItemKind::DiamondSword { power(i) >= power(&k) } else { tough(i) >= tough(&k) });
    // 穿著的伺服器裝備外型可能不是護甲，備用的又都在箱子裡，都要算。不然會一直花鑽石重做
    let worn = |k: ItemKind| GEAR.iter().filter(|g| g.1 == k).any(|&(iron, ..)| menu.slots()[1..].iter().any(|i| if iron == ItemKind::IronSword { arm(i) && power(i) >= power(&k) } else { false }) || iron != ItemKind::IronSword && !beats(bot, iron, &ItemStack::from(k)).unwrap_or(true));
    Ok(pick(n, wood, |k| any(&|i| i == k) || better(k) || worn(k) || crate::boxes::holds(&crate::boxes::name(k)) > 0))
}
/// 是同一種劍，或穿在同一個地方
fn same_slot(a: ItemKind, b: ItemKind) -> bool { let end = |k: ItemKind| k.to_str().rsplit('_').next().unwrap_or("").to_string(); end(a) == end(b) }
/// 有 2 片以上的木板是哪一種
fn planks(bot: &Client) -> azalea::Result<Option<ItemKind>> {
    Ok(bot.menu()?.slots()[1..].iter().find(|i| i.count() >= 2 && i.kind().to_str().ends_with("_planks")).map(|i| i.kind()))
}
fn pick(n: u32, wood: bool, has: impl Fn(ItemKind) -> bool) -> Option<ItemKind> {
    GEMS.iter().filter(|g| !has(g.0) && (wood || g.0 != ItemKind::DiamondSword)).find(|g| g.1 <= n).map(|g| g.0)
}
/// 鐵的都齊了，就用家裡的工作台把鑽石做成裝備
pub async fn upgrade(bot: &Client, table: BlockPos) -> Try {
    while lacks(bot)?.is_empty() && let Some(what) = gems(bot, count(bot, &ItemKind::Diamond.into())? as u32)? {
        if what == ItemKind::DiamondSword && count(bot, &ItemKind::Stick.into())? == 0 {
            if planks(bot)?.is_none() {
                let log = bot.menu()?.slots()[1..].iter().find(|i| i.is_present() && i.kind().to_str().ends_with("_log")).map(|i| i.kind()).ok_or("沒有木頭")?;
                let made: Vec<ItemKind> = [(ItemKind::OakLog, ItemKind::OakPlanks), (ItemKind::BirchLog, ItemKind::BirchPlanks), (ItemKind::SpruceLog, ItemKind::SprucePlanks), (ItemKind::DarkOakLog, ItemKind::DarkOakPlanks)].iter().filter(|p| p.0 == log).map(|p| p.1).collect();
                craft(bot, made, None).await?;
            }
            craft(bot, ItemKind::Stick, None).await?;
        }
        craft(bot, what, Some(table)).await?;
        println!("        用鑽石做好 {}", what.to_str());
        crate::mood::say(bot, crate::mood::Mood::Made);
    }
    Ok(())
}
const GEMS: [(ItemKind, u32); 5] = [(ItemKind::DiamondSword, 2), (ItemKind::DiamondChestplate, 8), (ItemKind::DiamondLeggings, 7), (ItemKind::DiamondHelmet, 5), (ItemKind::DiamondBoots, 4)];

/// 用身邊的工作台做一件裝備
pub async fn forge(bot: &Client, w: &World, me: BlockPos, what: ItemKind) -> Try {
    halt(bot, me).await?;
    let table = station(bot, w, Block::Table)?.ok_or("點不到工作台")?;
    let did = tokio::time::timeout(Duration::from_secs(8), craft(bot, what, Some(table))).await;
    if let Ok(open) = bot.get_container() && open.id() != 0 { open.send_close(); }
    did.unwrap_or_else(|_| Err("8 秒內沒做完".into()))
}

/// 穿上最耐打的搭配，左手空著就拿盾牌。換完看伺服器給的數字，反而變差就換回來。回傳穿了幾件
pub async fn wear(bot: &Client, me: BlockPos) -> Try<u32> {
    let menu = bot.menu()?;
    let mut held = 0;
    if menu.slot(Player::OFFHAND_SLOT).is_some_and(|i| i.is_empty()) && let Some(i) = menu.player_slots_range().filter_map(|n| menu.slot(n)).find(|i| i.kind() == ItemKind::Shield) { held = put_on(bot, me, vec![(ItemKind::Shield, i.clone())]).await?; }
    let (now, good, change) = outfit(bot, &[])?;
    // 每次上線印一次身上每件的數字，才知道要不要換
    static SHOWN: std::sync::Once = std::sync::Once::new();
    SHOWN.call_once(|| {
        println!("        身上這套能承受的傷害：{:.0}", real(now));
        for i in Player::ARMOR_SLOTS.filter_map(|n| menu.slot(n)).filter(|i| i.is_present()) {
            println!("          {}：{}；附魔 {}", called(i), pluses(i).join("、"), enchants(i).iter().map(|m| format!("{} {}", m.0, m.1)).collect::<Vec<_>>().join("、"));
        }
    });
    if change.is_empty() { return Ok(held); }
    let old: Vec<(ItemKind, ItemStack)> = change.iter().filter_map(|c| Some((c.0, menu.slot(worn_at(c.0)?)?.clone()))).collect();
    let score = || { let b = crate::BODY.lock().unwrap(); let [a, t, h] = [0, 1, 2].map(|n| crate::most(b[n].0, &b[n].1)); stands(a, t, h) * bot.menu().map_or(1., |m| shelter(&Player::ARMOR_SLOTS.filter_map(|n| m.slot(n)).filter(|i| i.is_present()).collect::<Vec<_>>())) };
    let was = score();
    println!("        整套能承受的傷害：現在 {:.0}，換 {} 會變 {:.0}", real(now), change.iter().map(|c| called(&c.1)).collect::<Vec<_>>().join("、"), real(good));
    let n = put_on(bot, me, change.clone()).await?;
    if old.iter().any(|o| o.1.is_empty()) { return Ok(n + held); }
    bot.wait_ticks(100).await; // 套裝的加成過一下才會算好
    let then = score();
    println!("        伺服器的數字：{:.0} 變 {:.0}", real(was), real(then));
    // 有幾件穿不上去，整套就散了，也會變差
    if then >= was { return Ok(n + held); }
    println!("        反而變差，換回來");
    POOR.lock().unwrap().push(change.iter().map(|c| called(&c.1)).collect());
    put_on(bot, me, old).await?;
    Ok(held)
}
/// 把背包裡的這幾件穿上。回傳穿了幾件
async fn put_on(bot: &Client, me: BlockPos, all: Vec<(ItemKind, ItemStack)>) -> Try<u32> {
    let (mut n, mut failed) = (0, vec![]);
    for (iron, want) in all {
        let Some(to) = worn_at(iron) else { continue };
        let menu = bot.menu()?;
        let Some(now) = menu.slot(to) else { continue };
        let swap = now.is_present();
        let Some(from) = menu.player_slots_range().find(|&n| menu.slot(n) == Some(&want)) else { continue };
        let what = menu.slot(from).map(|i| crate::menu::title(i).unwrap_or(crate::boxes::name(i.kind()))).unwrap_or_default();
        let hat = iron == ItemKind::IronHelmet && menu.slot(from).is_some_and(|i| !same_place(i.kind(), iron));
        // 戴帽子要有一格空的放換下來的。試過不行的，這次連線就不再試，不然每次回家都要脫一次
        if hat && (room(bot)? == 0 || NOHAT.lock().unwrap().contains(&what)) { continue; }
        halt(bot, me).await?;
        let stuck = |bot: &Client| -> Try<bool> { Ok(bot.menu()?.slot(to).is_none_or(|i| i.is_empty() || swap && i == now)) };
        crate::claim::listen();
        let mut from = from;
        // 外型不是頭盔的，拿在手上打 /hat 戴，換下來的會回到手上
        if hat {
            if swap {
                bot.open_inventory()?.shift_click(to);
                bot.wait_ticks(10).await;
                if bot.menu()?.slot(to).is_some_and(|i| i.is_present()) { println!("        頭上的 {} 脫不下來", crate::menu::words(now)); }
            }
            let first = *menu.hotbar_slots_range().start();
            grab(bot, from, first)?;
            bot.wait_ticks(5).await;
            from = first + bot.selected_hotbar_slot()? as usize;
            crate::ticket::run(bot, "/hat");
            bot.wait_ticks(40).await;
        }
        if stuck(bot)? && bot.menu()?.slot(from).is_some_and(|i| worn_as(i, iron)) {
            let bag = bot.open_inventory()?;
            bag.left_click(from);
            bag.left_click(to);
            if swap { bag.left_click(from); } // 換下來的放回背包
        }
        bot.wait_ticks(10).await; // 伺服器不同意的話，這時會改回去
        // 外型不是護甲的有時放不進那一格，拿在手上按右鍵也能戴，換下來的會回到手上
        if stuck(bot)? && bot.menu()?.slot(from).is_some_and(|i| worn_as(i, iron) && !same_place(i.kind(), iron)) {
            grab(bot, from, *menu.hotbar_slots_range().start())?;
            bot.wait_ticks(5).await;
            use_held(bot)?; // 只用手上的，不會點到面前的箱子
            bot.wait_ticks(20).await;
        }
        let said = crate::claim::heard();
        if stuck(bot)? {
            println!("        {what} 穿不上去");
            if let Some(i) = bot.menu()?.slots().iter().find(|i| crate::menu::title(i).as_ref() == Some(&what)) { println!("          它的說明：{}，位置 {:?}", crate::menu::lore(i).join("｜"), i.get_component::<Equippable>().map(|e| e.slot)); }
            for l in said { println!("          伺服器：{l}"); }
            // 舊的頭盔戴回去，不要光著頭
            if hat && bot.menu()?.slot(to).is_none_or(|i| i.is_empty()) {
                let m = bot.menu()?;
                if let Some(old) = m.player_slots_range().find(|&n| m.slot(n) == Some(now)) { bot.open_inventory()?.shift_click(old); bot.wait_ticks(10).await; }
            }
            if hat { NOHAT.lock().unwrap().push(what.clone()); }
            failed.push(what);
            continue; // 一件不行，其他的照樣穿
        }
        println!("        穿上 {what}");
        n += 1;
    }
    if n == 0 && !failed.is_empty() { Err("護甲穿不上去".into()) } else { Ok(n) }
}

/// 身上穿著金的
pub fn gilded(bot: &Client) -> azalea::Result<bool> { Ok(GEAR.iter().filter(|g| g.0 != ItemKind::Shield).any(|g| on(bot, g.0).is_ok_and(|i| i.kind().to_str().contains("golden_")))) }
/// 把背包裡的這件護甲穿上，換下來的放回背包。不管好不好
pub async fn don(bot: &Client, what: ItemKind) -> Try {
    let iron = GEAR.iter().map(|g| g.0).find(|&g| same_place(what, g)).ok_or("那不是護甲")?;
    let to = worn_at(iron).ok_or("那不是護甲")?;
    let menu = bot.menu()?;
    let from = menu.player_slots_range().find(|&n| menu.slot(n).is_some_and(|i| i.kind() == what)).ok_or("背包裡沒有")?;
    let bag = bot.open_inventory()?;
    bag.left_click(from);
    bag.left_click(to);
    bag.left_click(from);
    bot.wait_ticks(10).await;
    if bot.menu()?.slot(to).is_some_and(|i| i.kind() == what) { Ok(()) } else { Err("穿不上去".into()) }
}
/// 身上穿著的這件脫下來放進背包。沒穿著就不用動
pub async fn doff(bot: &Client, what: ItemKind) -> Try {
    let menu = bot.menu()?;
    let Some(at) = Player::ARMOR_SLOTS.into_iter().find(|&n| menu.slot(n).is_some_and(|i| i.kind() == what)) else { return Ok(()) };
    bot.open_inventory()?.shift_click(at);
    bot.wait_ticks(10).await;
    if bot.menu()?.slot(at).is_none_or(|i| i.is_empty()) { Ok(()) } else { Err("脫不下來".into()) }
}
/// 背包快滿的時候可以丟掉哪幾格：用不到的石頭和雜物，還有留夠了以後多的鵝卵石和土。不在名單上的都不丟。
/// want 是正在蓋的還缺的原料，也不丟。每格是什麼、幾個、有沒有自己的名字。有名字的是伺服器的特殊東西，用打火石、羽毛、腐肉當外觀，不能丟
fn rubbish(slots: &[(ItemKind, i32, bool)], want: &[ItemKind]) -> Vec<usize> {
    use ItemKind::*;
    if slots.iter().filter(|s| s.1 == 0).count() >= ROOM { return vec![]; }
    let (mut stone, mut soil, mut path, mut flint, mut young, mut plume) = (0, 0, 0, 0, 0, 0);
    slots.iter().enumerate().filter(|&(_, &(k, n, named))| n > 0 && !named && !want.contains(&k) && match see::item(k) {
        Some(COBBLE) => { stone += n; stone - n >= 128 }
        Some(DIRT) => { soil += n; soil - n >= 64 }
        _ if k == Andesite => { path += n; path - n >= 64 } // 石頭路要用安山岩
        _ if k == OakSapling => { young += n; young - n >= 64 } // 橡樹園要種
        _ if k == Flint => { flint += n; flint - n >= 32 } // 打火石和箭要用燧石
        _ if k == Feather => { plume += n; plume - n >= 32 } // 做箭要用
        _ => matches!(k, Diorite | Granite | Tuff | Calcite | SmoothBasalt | Gravel | Sand | RedSand | ClayBall | LeafLitter | Egg // 皮革做書要用，不丟。剛連上還沒算缺什麼的時候，也不會丟錯
            | BirchSapling | SpruceSapling | JungleSapling | AcaciaSapling | DarkOakSapling | CherrySapling | RottenFlesh | PoisonousPotato),
    }).map(|(i, _)| i).collect()
}
/// 背包至少要空幾格，不然合成和撿東西都會失敗
const ROOM: usize = 4;

/// 伺服器的垃圾桶打不開的話，到這個 tick 以前先不要再試
static SHUT: AtomicU32 = AtomicU32::new(0);
/// 用 /trash 打開伺服器的垃圾桶，把背包的這幾格放進去再關掉。東西會永遠消失，不會像丟在地上又撿回來。
/// 回傳有沒有放進去：剛打過架，或帳號沒有權限就打不開
pub async fn bin(bot: &Client, junk: &[(usize, ItemKind)]) -> Try<bool> {
    let now = crate::TICKS.load(Relaxed);
    if now < SHUT.load(Relaxed) { return Ok(false); }
    crate::ticket::run(bot, "/trash");
    let mut open = None;
    for _ in 0..30 {
        bot.wait_ticks(1).await;
        if let Ok(o) = bot.get_container() && o.id() != 0 { open = Some(o); break; }
    }
    let Some(open) = open else { SHUT.store(now + 1200, Relaxed); return Ok(false) };
    let did = fill(bot, &open, junk).await;
    open.send_close();
    for _ in 0..20 { bot.wait_ticks(1).await; if bot.get_container().is_ok_and(|o| o.id() == 0) { break; } }
    did
}
async fn fill(bot: &Client, open: &ContainerHandleRef, junk: &[(usize, ItemKind)]) -> Try<bool> {
    bot.wait_ticks(5).await; // 等裡面的東西送來
    let menu = open.menu()?;
    let (size, first) = (menu.slots().len() - 36, *menu.player_slots_range().start());
    let inside = |menu: &Menu| -> Vec<(usize, ItemKind)> { (0..size).filter_map(|i| menu.slot(i).filter(|s| s.is_present()).map(|s| (i, s.kind()))).collect() };
    // 垃圾桶剛打開是空的。有東西就不是垃圾桶，或是有按鈕，不要亂放
    if !inside(&menu).is_empty() { return Err("打開的不是空的垃圾桶".into()); }
    for &(i, k) in junk.iter().take(size) {
        if menu.slot(first + i).is_none_or(|s| s.kind() != k) { return Err("背包的位置對不上，不丟".into()); }
        open.shift_click(first + i);
        bot.wait_ticks(2).await;
    }
    bot.wait_ticks(10).await;
    // 關掉就拿不回來了，不該在裡面的先拿回來
    for (i, k) in inside(&open.menu()?) { if !junk.iter().any(|j| j.1 == k) { println!("        {} 不是垃圾，拿回來", k.to_str()); open.shift_click(i); bot.wait_ticks(2).await; } }
    Ok(!inside(&open.menu()?).is_empty())
}

/// 背包還空幾格
pub fn room(bot: &Client) -> azalea::Result<usize> { let m = bot.menu()?; Ok(m.player_slots_range().filter(|&i| m.slot(i).is_none_or(|s| s.is_empty())).count()) }
/// 這種疊得到 64 個的普通東西還撿得進背包嗎：有空格，或有一格還沒疊滿
pub fn takes(bot: &Client, k: ItemKind) -> azalea::Result<bool> {
    let m = bot.menu()?;
    Ok(m.player_slots_range().any(|i| m.slot(i).is_none_or(|s| s.is_empty() || s.kind() == k && s.count() < 64 && crate::menu::title(s).is_none())))
}
/// 背包快滿了，該回家放箱子
pub fn crowded(bot: &Client) -> azalea::Result<bool> { Ok(room(bot)? < ROOM) }
/// 背包一格都不空，撿不了新的東西
pub fn full(bot: &Client) -> azalea::Result<bool> { let m = bot.menu()?; Ok(m.player_slots_range().all(|i| m.slot(i).is_some_and(|s| s.is_present()))) }
/// 背包快滿了就把垃圾丟進伺服器的垃圾桶，打不開就往 dir 的背後丟。回傳丟了哪幾種
pub async fn tidy(bot: &Client, dir: usize, me: BlockPos) -> Try<Vec<&'static str>> {
    let menu = bot.menu()?;
    let slots: Vec<usize> = menu.player_slots_range().collect();
    let junk = rubbish(&slots.iter().map(|&i| menu.slot(i).map_or((ItemKind::Air, 0, false), |s| (s.kind(), s.count(), crate::menu::title(s).is_some()))).collect::<Vec<_>>(), &crate::stock::WANT.lock().unwrap());
    if junk.is_empty() { return Ok(vec![]); }
    halt(bot, me).await?;
    let what: Vec<(usize, ItemKind)> = junk.iter().filter_map(|&n| menu.slot(slots[n]).map(|s| (n, s.kind()))).collect();
    let names = what.iter().map(|a| a.1.to_str().trim_start_matches("minecraft:")).collect();
    match bin(bot, &what).await { Ok(true) => { println!("        丟進伺服器的垃圾桶"); return Ok(names); } Ok(false) => {} Err(e) => println!("        垃圾桶：{e}") }
    let now = bot.direction()?;
    bot.set_direction(YAW[dir] + 180., -20.);
    bot.wait_ticks(2).await;
    let bag = bot.open_inventory()?;
    for n in junk { bag.click(ThrowClick::All { slot: slots[n] as u16 }); }
    bot.wait_ticks(5).await;
    bot.set_direction(now.y_rot(), now.x_rot());
    Ok(names)
}

/// 每個動作最多幾秒
fn limit(w: &World, a: usize) -> u64 { match a { 0..=3 => 4, 4 if fells(w) => 140, 4 | DOWN | UP => 20, 11 => 16, _ => 8 } }
/// 前面是不是樹。面向是 w.dir，不能拿動作的編號去查
fn fells(w: &World) -> bool { let (x, y) = w.front_of(w.dir); w.at(x, y) == Block::Tree }

/// 做動作 a。w 是 AI 選的當下看到的樣子，me 是那時站的格子
pub async fn act(bot: &Client, w: &World, fence: &Fence, me: BlockPos, a: usize) -> Result<(), Fail> {
    let fail = |e: Box<dyn std::error::Error + Send + Sync>| Fail { why: e.to_string(), shut: None };
    // 下水、游泳、上岸。到了也先不放開，下一步接著游才不會停在水裡往下沉
    if a < 4 && (w.swims(w.front_of(a).0, w.front_of(a).1, w.z).is_some() || crate::go::afloat(bot).map_err(|e| fail(e.into()))?.is_some()) {
        let ((x, y), spot) = (w.front_of(a), me + BlockPos::new(DIRS[a].0, 0, DIRS[a].1));
        let level = w.swims(x, y, w.z).or_else(|| w.free(x, y).then(|| w.from(x, y, w.z)).flatten().map(|f| f.1));
        let Some(level) = level else { bot.set_direction(YAW[a], 0.); return Err(Fail { why: "游不過去".into(), shut: Some(spot) }) };
        let did = tokio::time::timeout(Duration::from_secs(5), crate::go::swim(bot, spot.up(level - w.z))).await.unwrap_or_else(|_| Err("5 秒內沒游到".into()));
        if did.is_err() || w.swims(x, y, w.z).is_none() { bot.walk(WalkDirection::None); bot.set_jumping(false); }
        return did.map_err(|e| Fail { why: e.to_string(), shut: Some(spot) });
    }
    // 上一步可能還在往前走。同一個方向就接著走，不然先回到那一格停好
    if !going(bot, a).map_err(|e| fail(e.into()))? {
        // 只是要轉彎就不用完全停住
        let turn = a < 4 && matches!(tokio::time::timeout(Duration::from_secs(3), glide(bot, me, None, false)).await, Ok(Ok(())));
        if !turn { halt(bot, me).await.map_err(fail)?; }
    }
    if a < 4 && smooth(w, a) {
        let to = me + BlockPos::new(DIRS[a].0, 0, DIRS[a].1);
        if let Ok(Ok(())) = tokio::time::timeout(Duration::from_secs(4), stroll(bot, to, a)).await { return Ok(()); }
        halt(bot, me).await.map_err(fail)?;
    }
    let spot = spot(bot, w, a).unwrap_or(None);
    // 砍樹是砍完整棵，要久一點。自己 90 秒就會停手下來
    let secs = limit(w, a);
    let did = tokio::time::timeout(Duration::from_secs(secs), run(bot, w, fence, a, spot)).await;
    // 不管成不成都把手腳放開，面向轉回 AI 以為的方向
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    if bot.is_mining() { bot.ecs.write().write_message(StopMiningBlockEvent { entity: bot.entity }); }
    if let Ok(open) = bot.get_container() && open.id() != 0 { open.send_close(); } // 開著的話，背包裡就不能合成
    bot.set_direction(YAW[if a < 4 { a } else { w.dir }], 0.);
    bot.wait_ticks(1).await;
    did.unwrap_or_else(|_| Err(format!("{secs} 秒內沒做完").into())).map_err(|e| Fail { why: e.to_string(), shut: spot })
}

/// 照規則可以、但真的做不到的動作：工作台或熔爐點不到；前面比較低，放下去會變成地板，AI 看不到；
/// 前面有火把、花這類東西，要先弄壞才放得下，那可能是別人放的
pub fn cannot(bot: &Client, w: &World) -> azalea::Result<u32> {
    let mut m = 0;
    if station(bot, w, Block::Table)?.is_none() { m |= 1 << 8 | 1 << 9 | 1 << 10 | 1 << 12; }
    if station(bot, w, Block::Furnace)?.is_none() { m |= 1 << 11; }
    let front = front(bot, w.dir)?;
    let open = match ground(bot, front)? {
        None | Some(-2) => false,
        Some(y) => replaceable(block(bot, front.up(y + 1))?),
    };
    if !open { m |= 1 << 7 | 1 << 10; }
    Ok(m)
}

/// 動作 a 會碰到哪一格：前面那格，或要用的工作台、熔爐
fn spot(bot: &Client, w: &World, a: usize) -> azalea::Result<Option<BlockPos>> {
    Ok(match a {
        0..=3 => Some(front(bot, a)?),
        4 if w.cows.contains(&w.front()) || w.foe_at(w.front().0, w.front().1) => None, // 牠們會跑，不是那一格的問題
        4 | 7 | 10 => Some(front(bot, w.dir)?),
        8 | 9 | 12 => station(bot, w, Block::Table)?,
        11 => station(bot, w, Block::Furnace)?,
        _ => None,
    })
}

async fn run(bot: &Client, w: &World, fence: &Fence, a: usize, spot: Option<BlockPos>) -> Try {
    let to = || spot.ok_or(if a == 11 { "點不到熔爐" } else { "點不到工作台" });
    let (x, y) = if a < 4 { (w.x + DIRS[a].0, w.y + DIRS[a].1) } else { w.front() };
    match a {
        0..=3 if w.free(x, y) => {
            let to = to()?;
            glide(bot, to.up(ground(bot, to)?.ok_or("前面走不過去")? + 1), None, false).await
        }
        0..=3 => Ok(()), // 前面有東西就只轉身，面向最後一起轉
        4 if w.foe_at(x, y) => fight(bot, front(bot, w.dir)?).await,
        4 if w.cows.contains(&(x, y)) => hunt(bot, fence, front(bot, w.dir)?).await,
        4 => dig(bot, fence, to()?, w.at(x, y)).await,
        5 => craft(bot, items::PLANKS, None).await,
        6 => craft(bot, ItemKind::Stick, None).await,
        7 | 10 => {
            let item = if a == 7 { ItemKind::CraftingTable } else { ItemKind::Furnace };
            // 上次做好沒放成的先用掉
            if count(bot, &item.into())? == 0 {
                let table = if a == 10 { Some(station(bot, w, Block::Table)?.ok_or("點不到工作台")?) } else { None };
                craft(bot, item, table).await?;
            }
            place(bot, to()?, item).await
        }
        8 => craft(bot, ItemKind::WoodenPickaxe, Some(to()?)).await,
        9 => craft(bot, ItemKind::StonePickaxe, Some(to()?)).await,
        11 => smelt(bot, to()?).await,
        DOWN => down(bot).await,
        UP => up(bot).await,
        CAP => cap(bot).await,
        WAIT => { bot.wait_ticks(20).await; Ok(()) }
        _ => craft(bot, ItemKind::IronPickaxe, Some(to()?)).await,
    }
}

// ---------- 走路

/// 正在往方向 a 走
fn going(bot: &Client, a: usize) -> azalea::Result<bool> {
    let v = bot.physics()?.velocity;
    Ok(a < 4 && v.x * DIRS[a].0 as f64 + v.z * DIRS[a].1 as f64 > 0.05)
}
/// 還在動就回到 me 的正中央停好
pub async fn halt(bot: &Client, me: BlockPos) -> Try {
    let v = bot.physics()?.velocity;
    if v.x.hypot(v.z) < 0.01 && see::block_at(bot.position()?) == me { return Ok(()); }
    let did = tokio::time::timeout(Duration::from_secs(3), walk(bot, me)).await;
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    did.unwrap_or_else(|_| Err("停不下來".into()))
}
/// 往方向 a 走一格可以不用停：再過去兩格也走得過去，而且一樣高，走過頭也不會出事
fn smooth(w: &World, a: usize) -> bool {
    w.foes.is_empty() && (1..=3).all(|n| {
        let (x, y) = (w.x + DIRS[a].0 * n, w.y + DIRS[a].1 * n);
        w.free(x, y) && w.from(x, y, w.z).is_some_and(|f| f.1 == w.z)
    })
}
/// 往方向 a 走進 to 那格就算到了，不停下來，前進鍵也不放
async fn stroll(bot: &Client, to: BlockPos, a: usize) -> Try {
    loop {
        let (at, body) = (bot.position()?, bot.physics()?);
        if (to.center_bottom() - at).horizontal_distance() > 1.7 || (to.y as f64 - at.y).abs() > 0.6 { return Err("被推開了".into()); }
        let Some(keys) = cruise(at, body.velocity, to, a) else { return Ok(()) };
        press(bot, keys);
        bot.wait_ticks(1).await;
    }
}
/// 瞄準再過去一格的正中央，才不會在 to 煞車。進到 to 就是 None
fn cruise(at: Vec3, v: Vec3, to: BlockPos, a: usize) -> Option<(Option<f32>, bool)> {
    if see::block_at(at) == to { return None; }
    steer(at, v, true, (to + BlockPos::new(DIRS[a].0, 0, DIRS[a].1)).center_bottom())
}

/// 走到隔壁那格的正中央。to 是腳要站的那格
pub async fn walk(bot: &Client, to: BlockPos) -> Try {
    // 真的發生過：被工作台擋住，頂著它走了兩分多鐘。一格 6 秒還走不到就算了
    for _ in 0..120 {
        let (at, body, to) = (bot.position()?, bot.physics()?, to.center_bottom());
        // 隔壁那格最遠也只有這麼遠，再遠就是被怪打飛或掉下去了，不要硬走
        if (to - at).horizontal_distance() > 1.7 || (to.y - at.y).abs() > 1.5 { return Err("被推開了".into()); }
        // 到了一定要放開。真的發生過：從梯子走出來帶著速度，往回按一下剛好停住，前進鍵就一直按著，
        // 又走回梯子裡，頂著梯子爬到最上面，掛在那裡半分鐘
        let Some(keys) = steer(at, body.velocity, body.on_ground(), to) else { press(bot, (None, false)); return Ok(()) };
        press(bot, keys);
        bot.wait_ticks(1).await;
    }
    bot.walk(azalea::WalkDirection::None);
    bot.set_jumping(false);
    Err("被擋住，走不過去".into())
}

/// 走路有多快，裝備和藥水都算進去了，存的是 f64 的位元。伺服器說有變才改，見 main
pub static PACE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn pace() -> f64 { match PACE.load(std::sync::atomic::Ordering::Relaxed) { 0 => 0.1, b => f64::from_bits(b) } }
/// 在地上按一下前進就放開，總共會滑多遠：走路速度的這麼多倍
const TAP: f64 = 2.156;
/// 停在離正中央這麼近就算到了
const MIDDLE: f64 = 0.11;
/// 這一刻要往幾度按前進、要不要跳，才會剛好停在 to。不用按就讓它自己滑過去，到了就是 None
pub fn steer(at: Vec3, v: Vec3, on_ground: bool, to: Vec3) -> Option<(Option<f32>, bool)> { steer_at(at, v, on_ground, to, pace()) }
/// 同上，pace 是走路有多快。
/// 真的發生過：新戰靴快 5%，按一下滑 0.227 格，從哪一邊按都會超過一點，就一直來回抖。
/// 「停不下來」讓她在門口站了 65 秒，一個下午去挖石頭四次都沒挖成
fn steer_at(at: Vec3, v: Vec3, on_ground: bool, to: Vec3, pace: f64) -> Option<(Option<f32>, bool)> {
    let up = to.y - at.y;
    // 放開之後還會滑：地上每 tick 剩 0.546 倍，加起來 2.2 倍。往下走會有一段在空中，要更早放
    let slide = if up < -0.6 { 5. } else { 2.2 };
    let (x, z) = (to.x - at.x - v.x * slide, to.z - at.z - v.z * slide);
    let off = x.hypot(z);
    if on_ground && up.abs() < 0.6 && off < MIDDLE && v.x.hypot(v.z) < 0.01 { return None; }
    // 直直按一下會超過的話，就斜著按，讓剩下的剛好是一下的距離，下一下就停在正中央
    let tap = pace * TAP;
    let lean = if on_ground && off < tap - MIDDLE { (off / (2. * tap)).acos() } else { 0. };
    Some(((off > MIDDLE).then(|| ((-x).atan2(z) + lean).to_degrees() as f32), up > 0.6))
}

/// 走到 to，不用完全停住，這一刻要按什麼。on 是下一步也往同一個方向走的話，是哪個方向：直接走過去不減速。
/// 要轉彎或要停的話，放開後會滑到正中央附近就算到了
pub fn flow(at: Vec3, v: Vec3, on_ground: bool, to: BlockPos, on: Option<(i32, i32)>) -> Option<(Option<f32>, bool)> {
    let c = to.center_bottom();
    if let Some((dx, dz)) = on {
        let (dx, dz) = (dx as f64, dz as f64);
        let (left, side) = ((c.x - at.x) * dx + (c.z - at.z) * dz, (c.x - at.x) * dz - (c.z - at.z) * dx);
        if left < 0.35 && side.abs() < 0.3 && at.y > c.y - 0.1 { return None; }
        // 看著前面一點的地方走，才不會走過頭又回頭
        return Some((Some(direction_looking_at(at, Vec3 { x: c.x + dx, y: at.y, z: c.z + dz }).y_rot()), c.y - at.y > 0.6));
    }
    let (x, z) = (c.x - at.x - v.x * 2.2, c.z - at.z - v.z * 2.2);
    if on_ground && (c.y - at.y).abs() < 0.6 && x.hypot(z) < 0.2 && see::block_at(at) == to { return None; }
    steer(at, v, on_ground, c)
}
/// 接下來兩格都是同一個方向、一樣高，才可以衝刺，不然轉彎或下坡會衝出去。from 是上一格，路從 to 開始
pub fn level(from: BlockPos, ahead: &[BlockPos]) -> bool {
    let way = ahead[0] - from;
    way.y == 0 && ahead.len() >= 3 && ahead[1] - ahead[0] == way && ahead[2] - ahead[1] == way
}
/// 照 flow 走到 to。fast 是直線的地方用衝刺，轉彎和跳高還是用走的，才不會衝過頭
pub async fn glide(bot: &Client, to: BlockPos, on: Option<(i32, i32)>, fast: bool) -> Try {
    // 跟 walk 一樣，一格 6 秒還走不到就算了
    for _ in 0..120 {
        let (at, body, c) = (bot.position()?, bot.physics()?, to.center_bottom());
        // 連續下坡會來不及落地，所以可以比 to 高一點
        if (c - at).horizontal_distance() > 1.7 || !(-2.6..=1.5).contains(&(c.y - at.y)) { return Err("被推開了".into()); }
        let Some(keys) = flow(at, body.velocity, body.on_ground(), to, on) else { return Ok(()) };
        // 同一刻又叫 walk 又叫 sprint，衝刺會被取消，所以只能叫一個
        if let (true, Some(_), (Some(yaw), false)) = (fast, on, keys) {
            bot.set_direction(yaw, 0.);
            bot.set_jumping(false);
            bot.sprint(SprintDirection::Forward);
        } else { press(bot, keys); }
        bot.wait_ticks(1).await;
    }
    press(bot, (None, false));
    Err("被擋住，走不過去".into())
}
/// 照 steer 說的按
pub fn press(bot: &Client, (yaw, jump): (Option<f32>, bool)) {
    if let Some(yaw) = yaw { bot.set_direction(yaw, 0.); }
    bot.walk(if yaw.is_some() { WalkDirection::Forward } else { WalkDirection::None });
    bot.set_jumping(jump);
}

/// 往遠一點的地方走一 tick，追牛和撿東西用
fn toward(bot: &Client, fence: &Fence, to: Vec3) -> azalea::Result<()> {
    let (at, body, w) = (bot.position()?, bot.physics()?, see::look(bot, fence)?);
    let me = see::block_at(at);
    let next = closer(me, to, |c| {
        let d = c - me;
        if w.free(w.x + d.x, w.y + d.z) { ground(bot, c).ok().flatten() } else { None }
    });
    press(bot, steer(at, body.velocity, body.on_ground(), next.center_bottom()).unwrap_or_default());
    Ok(())
}

/// 自己這格和隔壁四格裡，站到哪一格離 to 最近。way 是走進那一格會踩在哪個高度，不能走就沒有
fn closer(me: BlockPos, to: Vec3, way: impl Fn(BlockPos) -> Option<i32>) -> BlockPos {
    let far = |c: &BlockPos| (to - c.center_bottom()).horizontal_distance();
    DIRS.iter().map(|&(x, z)| me + BlockPos::new(x, 0, z)).filter_map(|c| way(c).map(|y| c.up(y + 1)))
        .chain([me]).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap()
}

// ---------- 挖和撿

/// 挖掉前面的方塊，把掉的東西撿起來
async fn dig(bot: &Client, fence: &Fence, column: BlockPos, kind: Block) -> Try {
    let at = find(bot, column, kind)?.ok_or("那裡沒有東西可以挖")?;
    let (had, before) = (see::bag(bot)?, block(bot, at)?);
    if kind == Block::Tree { crate::fell::whole(bot, fence, at).await?; } else { break_block(bot, at).await?; }
    let Some(item) = drops(kind).filter(|_| kind != Block::Stone || had[WOOD_PICK..=IRON_PICK] != [0; 3]) else { return Ok(()) }; // 用手挖石頭不會掉東西
    for t in 0..60 {
        if see::bag(bot)?[item] > had[item] { return Ok(()); }
        // 伺服器不同意的話，方塊會變回來
        if t == 15 && block(bot, at)? == before { return Err(DENIED.into()); }
        if t >= 15 { fetch(bot, fence, |k| see::item(k) == Some(item))?; }
        bot.wait_ticks(1).await;
    }
    println!("        挖掉了，但東西沒撿到");
    Ok(())
}

/// 挖了會拿到什麼。土不用撿
fn drops(kind: Block) -> Option<usize> {
    Some(match kind { Block::Tree => LOG, Block::Stone => COBBLE, Block::Coal => COAL, Block::Iron => ORE, Block::Diamond => DIAMOND, _ => return None })
}

/// 身上有沒有斧頭
pub fn has_axe(bot: &Client) -> azalea::Result<bool> { Ok(count(bot, &AXES.to_vec().into())? > 0) }

/// 擋住準心的落葉和草最多清幾格
const VEILS: usize = 4;
/// 挖掉一個方塊
pub async fn break_block(bot: &Client, at: BlockPos) -> Try {
    if solid(block(bot, at)?) { return Err("這種方塊拆不掉".into()); }
    // 落葉和草擋住準心的話，先清掉
    for _ in 0..VEILS {
        if aim(bot, at, false)?.is_some() { break; }
        let eye = bot.eye_position()?;
        let Some(plant) = veil(&bot.world()?.read().chunks, eye, at) else { break };
        face(bot, aim(bot, plant, false)?.unwrap_or(plant.center_bottom())).await?;
        bot.start_mining(plant);
        for _ in 0..10 {
            bot.wait_ticks(1).await;
            if block(bot, plant)?.is_air() { break; }
        }
    }
    let point = aim(bot, at, false)?.ok_or(UNSEEN)?;
    let before = block(bot, at)?;
    // 石頭和礦拿最好的鎬，木頭拿斧頭；土不要用鎬，會白白磨損
    if VANILLA_TAGS[tag::NEEDS_DIAMOND_TOOL].contains(&before.into()) { if bot.hold(ItemKind::NetheritePickaxe).is_err() { bot.hold(ItemKind::DiamondPickaxe)?; } } // 黑曜石和遠古遺骸用鐵鎬挖什麼都不會掉，鑽石鎬只留著挖這些
    else if stony(before) {
        let gem = || see::lasts(bot, ItemKind::DiamondPickaxe).is_ok_and(|n| n > KEEP) && bot.hold(ItemKind::DiamondPickaxe).is_ok();
        // 挖蓋東西的石頭先用鐵鎬，沒有才用石鎬，不用鑽石鎬。鑽石和金礦要鐵鎬，用石鎬挖什麼都不會掉
        let fine = VANILLA_TAGS[tag::NEEDS_IRON_TOOL].contains(&before.into());
        let plain = crate::dig::PLAIN.load(Relaxed) && !fine;
        let armed = fine && [ItemKind::IronPickaxe, ItemKind::DiamondPickaxe].iter().any(|&p| bot.hold(p).is_ok()) || at.y < 0 && !plain && gem() || PICKS.iter().any(|&p| bot.hold(p).is_ok()) || gem()
            // 別的鎬都沒了，寧可用鑽石鎬也不用手敲
            || see::lasts(bot, ItemKind::DiamondPickaxe).is_ok_and(|n| n > LAST) && bot.hold(ItemKind::DiamondPickaxe).is_ok();
        if !armed { rearm(bot).await?; }
    }
    else if BlockKind::from(before).to_str().ends_with("_log") || BlockKind::from(before) == BlockKind::CraftingTable { AXES.iter().any(|&p| bot.hold(p).is_ok()); }
    else if tag_soil(before) { let _ = [ItemKind::DiamondShovel, ItemKind::IronShovel, ItemKind::StoneShovel].iter().any(|&p| bot.hold(p).is_ok()); }
    face(bot, point).await?;
    let hp = bot.health()?;
    bot.start_mining(at);
    bot.wait_ticks(2).await;
    let mut t = 2;
    while bot.is_mining() {
        bot.wait_ticks(1).await;
        t += 1;
        // 要挖很久的話，被打或怪物靠過來就先停。很快就挖好的不停，挖洞躲怪物才來得及
        if t > 20 && (bot.health()? < hp || close(bot)?.is_some() || bomb(bot)?) { return Err(DISTURBED.into()); }
    }
    bot.wait_ticks(4).await; // 伺服器不同意的話，方塊會變回來
    // 頭在水裡要挖五倍久，Azalea 沒算這個，會以為早就挖好了。伺服器會自己接著挖完，在旁邊等就好。
    // 真的發生過：在水裡挖黏土，六塊都說伺服器沒讓它挖掉，其實過一下就碎了，人已經走開
    let eye = bot.eye_position()?; // 要在拿地圖之前問，不然會互等鎖死
    if block(bot, at)? == before && { let world = bot.world()?; let world = world.read(); crate::swim::under(|p| world.get_block_state(p), eye) } {
        for _ in 0..soak(t) {
            bot.wait_ticks(1).await;
            if block(bot, at)? != before { return Ok(()); }
            if bot.health()? < hp || close(bot)?.is_some() || bomb(bot)? { return Err(DISTURBED.into()); }
        }
    }
    if block(bot, at)? == before { Err(DENIED.into()) } else { Ok(()) }
}

/// 在水裡挖，自己算花了 t 個 tick，伺服器還要多久：一共是五倍。最多等 12 秒，氣有 15 秒
fn soak(t: u32) -> u32 { (t * 4 + 10).min(240) }
/// 用鏟子挖比較快的
fn tag_soil(s: BlockState) -> bool { matches!(BlockKind::from(s), BlockKind::Dirt | BlockKind::GrassBlock | BlockKind::CoarseDirt | BlockKind::Podzol | BlockKind::Sand | BlockKind::RedSand | BlockKind::Gravel | BlockKind::Clay) }

/// 往腳下挖一格，掉下去站好，再等一下撿東西
pub async fn down(bot: &Client) -> Try {
    sink(bot).await?;
    bot.wait_ticks(10).await; // 東西剛掉的時候撿不起來
    Ok(())
}
/// 往腳下挖一格，掉下去站好
pub async fn sink(bot: &Client) -> Try {
    let at = see::block_at(bot.position()?);
    walk(bot, at).await?; // 站在正中央才掉得下去
    break_block(bot, at.down(1)).await?;
    while !bot.physics()?.on_ground() || see::block_at(bot.position()?).y >= at.y { bot.wait_ticks(1).await; }
    Ok(())
}

/// 這次連線自己放過的土和鵝卵石在哪裡，之後才知道可以挖開
static OWN: std::sync::Mutex<std::collections::BTreeSet<(i32, i32, i32)>> = std::sync::Mutex::new(std::collections::BTreeSet::new());
pub fn mark_own(p: BlockPos) { OWN.lock().unwrap().insert((p.x, p.y, p.z)); }
/// p 這塊鵝卵石是自己放的
pub fn own(p: BlockPos, s: BlockState) -> bool { matches!(BlockKind::from(s), BlockKind::Cobblestone | BlockKind::CobbledDeepslate | BlockKind::Blackstone | BlockKind::Netherrack) && OWN.lock().unwrap().contains(&(p.x, p.y, p.z)) }
/// 拿著要墊的東西，跟迷你世界一樣先用土
fn hold_fill(bot: &Client) -> Try {
    for k in pads() { if bot.hold(k).is_ok() { return Ok(()); } }
    Err("沒有可以墊的方塊".into())
}
fn pads() -> [Kinds; 4] { [dirt(), items::STONE_TOOL_MATERIALS.into(), ItemKind::Netherrack.into(), ItemKind::EndStone.into()] }
/// 拿來搭橋、圍牆的
pub fn filler() -> Kinds { vec![ItemKind::Dirt, ItemKind::CoarseDirt, ItemKind::Cobblestone, ItemKind::CobbledDeepslate, ItemKind::Blackstone, ItemKind::Netherrack, ItemKind::EndStone].into() }
pub fn dirt() -> Kinds { vec![ItemKind::Dirt, ItemKind::CoarseDirt].into() }

/// 封住頭頂：貼著旁邊的牆，在頭上那格放一塊
pub async fn cap(bot: &Client) -> Try {
    let me = see::block_at(bot.position()?);
    walk(bot, me).await?;
    let (eye, reach) = (bot.eye_position()?, bot.attributes()?.block_interaction_range.calculate());
    let (wall, point) = hook(&bot.world()?.read().chunks, eye, reach, me.up(2)).ok_or("頭頂旁邊沒有牆可以貼")?;
    hold_fill(bot)?;
    face(bot, point).await?;
    bot.block_interact(wall);
    for _ in 0..20 {
        bot.wait_ticks(1).await;
        if see::solid(block(bot, me.up(2))?).is_some() { mark_own(me.up(2)); return Ok(()); }
    }
    Err("伺服器沒讓它封起來".into())
}
/// 要在 at 放東西，可以點旁邊哪一塊、點哪裡。點的那一面要朝著 at
fn hook(chunks: &ChunkStorage, eye: Vec3, reach: f64, at: BlockPos) -> Option<(BlockPos, Vec3)> {
    DIRS.iter().map(|&(x, z)| (at + BlockPos::new(x, 0, z), at.center() + Vec3::new(x as f64 * 0.51, 0., z as f64 * 0.51))).find(|&(wall, p)| {
        let hit = pick_block(direction_looking_at(eye, p), eye, chunks, reach);
        !hit.miss && hit.block_pos == wall && hit.block_pos.offset_with_direction(hit.direction) == at
    })
}

/// 頭卡在哪一塊方塊裡，會一直扣血
fn smothered(bot: &Client) -> azalea::Result<Option<BlockPos>> {
    let eye = bot.eye_position()?;
    Ok(Some(head(eye)).filter(|&p| bot.world().is_ok_and(|w| w.read().get_block_state(p).is_some_and(chokes))))
}
fn head(eye: Vec3) -> BlockPos { BlockPos::new(eye.x.floor() as i32, eye.y.floor() as i32, eye.z.floor() as i32) }
/// 只有整塊的方塊會悶人
fn chokes(s: BlockState) -> bool { s.is_collision_shape_full() }
/// 頭被沙子或礫石埋住就挖開，上面可能還會一直掉，最多挖 20 塊。沒被埋就是 false
pub async fn unbury(bot: &Client) -> Try<bool> {
    let mut n = 0;
    while let Some(at) = smothered(bot)? {
        if n == 20 { return Err("頭被埋住，挖不開".into()); }
        n += 1;
        bot.walk(WalkDirection::None);
        bot.set_jumping(false);
        let before = block(bot, at)?;
        if stony(before) { PICKS.iter().any(|&p| bot.hold(p).is_ok()); }
        bot.set_direction(0., -90.);
        bot.wait_ticks(1).await;
        bot.start_mining(at);
        for _ in 0..100 {
            bot.wait_ticks(1).await;
            if block(bot, at)? != before { break; }
        }
        bot.wait_ticks(3).await; // 等上面的掉下來
    }
    if n > 0 { println!("        頭被埋住，挖開了 {n} 塊"); }
    Ok(n > 0)
}

/// 伺服器沒讓它墊上去
pub const REFUSED: &str = "伺服器沒讓它墊上去";
/// 放方塊沒放成的時候，手上拿什麼、兩格內有什麼生物。給人看的，下次才查得出原因
pub fn blame(bot: &Client, at: BlockPos) -> azalea::Result<String> {
    let hand = bot.get_held_item()?;
    let c = at.center_bottom();
    let me = bot.position()?;
    let near: Vec<String> = see::near::<()>(bot)?.iter().filter_map(|e| {
        let (p, k) = (e.position().ok()?, e.kind().ok()?);
        // 離自己不到 0.01 格的就是自己
        (p.distance_to(c) <= 3. && p.distance_to(me) > 0.01).then(|| format!("{k:?} {:.1} 格", p.distance_to(c)))
    }).take(4).collect();
    Ok(format!("手上 {}×{}，旁邊 {}", hand.kind().to_str().trim_start_matches("minecraft:"), hand.count(), if near.is_empty() { "沒有生物".into() } else { near.join("、") }))
}
/// 放了卻沒出現：最多等 1 秒看它會不會晚到。回傳等了幾個 tick 才出現，沒出現就是 None
pub async fn late(bot: &Client, there: impl Fn() -> azalea::Result<bool>) -> azalea::Result<Option<i32>> {
    for t in 0..20 { if there()? { return Ok(Some(t)); } bot.wait_ticks(1).await; }
    Ok(there()?.then_some(20))
}
/// 往上墊一格。伺服器沒讓放的話等 1 秒再試，最多三次；旁邊有怪物就不等。
/// 真的發生過：在角樓上連續四次墊不上去，馬上下樓跑去東城牆，100 秒後回來，同一個地方又墊得上去
pub async fn up(bot: &Client) -> Try {
    let from = see::block_at(bot.position()?);
    for n in 0..3 {
        let Err(e) = rise(bot).await else { return Ok(()) };
        if e.to_string() != REFUSED || close(bot)?.is_some() { return Err(e); }
        if n == 0 { println!("        墊不上去 {} {} {}：{}", from.x, from.y, from.z, blame(bot, from)?); }
        // 人還在原地，腳那格晚到的話會卡在方塊裡，被推到上面
        if let Some(t) = late(bot, || Ok(see::block_at(bot.position()?).y > from.y)).await? { println!("        晚了 {t} 個 tick 才墊上去"); mark_own(from); return Ok(()); }
        if see::block_at(bot.position()?) != from { return Err(e); }
    }
    Err(REFUSED.into())
}
/// 頭頂有東西就先挖掉，不然就跳起來在腳下放一塊
async fn rise(bot: &Client) -> Try {
    let at = see::block_at(bot.position()?);
    if see::solid(block(bot, at.up(2))?).is_some() { return break_block(bot, at.up(2)).await; }
    walk(bot, at).await?;
    // 地獄石蓋房子用不到，先拿來墊。真的發生過：帶 4 塊圓石去放牆頂，爬上去就全墊在腳下，四十幾次一塊都沒放
    if bot.hold(ItemKind::Netherrack).is_err() { hold_fill(bot)?; }
    bot.set_direction(0., 90.);
    bot.wait_ticks(2).await;
    bot.set_jumping(true);
    let mut t = 0;
    while !clear(bot.position()?.y, at.y) {
        // 正常 5 tick 就夠高了。跳不上去就是頭頂又掉東西下來，不能一直等，會悶死
        if t > 20 || smothered(bot)?.is_some() { bot.set_jumping(false); return Err("頭頂被擋住，跳不上去".into()); }
        bot.wait_ticks(1).await;
        t += 1;
    }
    bot.block_interact(at.down(1));
    bot.set_jumping(false);
    while !bot.physics()?.on_ground() { bot.wait_ticks(1).await; }
    if see::block_at(bot.position()?).y > at.y { mark_own(at); Ok(()) } else { Err(REFUSED.into()) }
}
/// 腳離開那一格了，放方塊才不會卡到自己
fn clear(feet: f64, floor: i32) -> bool { feet > floor as f64 + 1.02 }

/// 方塊變回來了，多半是受保護的地方
pub const DENIED: &str = "伺服器沒讓它挖掉";
pub const UNSEEN: &str = "看不到那個方塊";
/// 挖到一半有怪物，不是那一格的問題
pub const DISTURBED: &str = "有怪物，先不挖";

/// 現在就打得到的怪物裡最近的，在哪一格。斜的也算。苦力怕不算，靠近打會爆炸，照原本的躲
pub fn close(bot: &Client) -> azalea::Result<Option<BlockPos>> {
    Ok(target(bot, None)?.and_then(|(foe, ..)| foe.position().ok()).map(see::block_at))
}

/// 怪物身上離眼睛最近的一點。遊戲量打不打得到，是量到身體邊緣，不是中心
fn mark(eye: Vec3, feet: Vec3, width: f64, height: f64) -> Vec3 {
    let r = width / 2. - 0.05;
    Vec3 { x: eye.x.clamp(feet.x - r, feet.x + r), y: eye.y.clamp(feet.y + 0.05, feet.y + height - 0.05), z: eye.z.clamp(feet.z - r, feet.z + r) }
}

/// 打得到的怪物裡最近的，和要打哪一點。at 有指定就先打那一格的；苦力怕只有指定了才打
fn target(bot: &Client, at: Option<BlockPos>) -> azalea::Result<Option<(EntityRef, Kind, Vec3)>> {
    let eye = bot.eye_position()?;
    let mut best: Option<(f64, (EntityRef, Kind, Vec3))> = None;
    for (foe, kind) in see::foes(bot)? {
        let (Ok(feet), Ok(size)) = (foe.position(), foe.dimensions()) else { continue };
        let there = at.is_some_and(|at| { let d = see::block_at(feet) - at; d.x == 0 && d.z == 0 && d.y.abs() <= 1 });
        if kind == Kind::Creeper && !there { continue; }
        // 邊緣被方塊擋住就改看中間
        for p in [mark(eye, feet, size.width as f64, size.height as f64), feet.up(size.height as f64 / 2.)] {
            let far = eye.distance_to(p);
            let rank = if there { far - 10. } else { far };
            if far < 3. && best.as_ref().is_none_or(|b| rank < b.0) && reaches(bot, direction_looking_at(eye, p), far)? { best = Some((rank, (foe.clone(), kind, p))); break; }
        }
    }
    Ok(best.map(|b| b.1))
}

/// 身體有沒有碰到這一格。碰到的話方塊放不下去
fn fills(cell: BlockPos, feet: Vec3, width: f64, height: f64) -> bool {
    let (c, r) = (cell.center(), 0.5 + width / 2.);
    (feet.x - c.x).abs() < r && (feet.z - c.z).abs() < r && feet.y < cell.y as f64 + 1. && feet.y + height > cell.y as f64
}
/// 有怪物卡在頭頂要封的那一格
pub fn plugged(bot: &Client, me: BlockPos) -> azalea::Result<bool> {
    Ok(see::foes(bot)?.iter().any(|(e, _)| matches!((e.position(), e.dimensions()), (Ok(p), Ok(d)) if fills(me.up(2), p, d.width as f64, d.height as f64))))
}
/// 看得到人的苦力怕在 8 格內。站著慢慢挖的話，牠走過來就炸了
fn bomb(bot: &Client) -> azalea::Result<bool> { Ok(crate::magic::seen(bot)?.iter().any(|f| f.3 == Kind::Creeper && f.0 < 8.)) }
/// 6 格內有苦力怕，不能站著不動
pub fn creeper(bot: &Client) -> azalea::Result<bool> {
    let me = bot.position()?;
    Ok(see::foes(bot)?.iter().any(|(e, k)| *k == Kind::Creeper && e.position().is_ok_and(|p| p.distance_to(me) < 6.)))
}

/// 要放方塊在 at：點旁邊哪一塊的哪個位置。跟 hook 不同，上下的方塊也可以
pub fn grip(chunks: &ChunkStorage, eye: Vec3, reach: f64, at: BlockPos) -> Option<(BlockPos, Vec3)> {
    [(0, -1, 0), (1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, 1, 0)].into_iter().map(|(x, y, z)| (at + BlockPos::new(x, y, z), at.center() + Vec3::new(x as f64 * 0.51, y as f64 * 0.51, z as f64 * 0.51))).find(|&(wall, p)| {
        let hit = pick_block(direction_looking_at(eye, p), eye, chunks, reach);
        !hit.miss && hit.block_pos == wall && hit.block_pos.offset_with_direction(hit.direction) == at
    })
}
/// 圍起來要堵的格子：四面的腳和頭，從 first 那面開始，最後是頭頂
fn sides(me: BlockPos, first: usize) -> Vec<BlockPos> {
    let mut all: Vec<BlockPos> = [first, first ^ 2, first ^ 3, first ^ 1].iter().flat_map(|&d| [0, 1].map(|y| me + BlockPos::new(DIRS[d].0, y, DIRS[d].1))).collect();
    all.push(me.up(2));
    all
}
/// 野生的藤蔓和菇：身體穿得過去，可是佔著位子，放不了方塊，要先打掉
fn tangle(s: BlockState) -> bool {
    let k = BlockKind::from(s).to_str();
    s.is_collision_shape_empty() && !replaceable(s) && ["_vines", "_vines_plant", "_fungus", "_mushroom"].iter().any(|e| k.ends_with(e))
}
/// 在 at 放一塊土或鵝卵石。已經有東西，或怪物站在那裡就不放。回傳有沒有放成
pub async fn stuff(bot: &Client, at: BlockPos) -> Try<bool> {
    let hard = || -> azalea::Result<bool> { Ok(!block(bot, at)?.is_collision_shape_empty()) };
    if hard()? || see::foes(bot)?.iter().any(|(e, _)| matches!((e.position(), e.dimensions()), (Ok(p), Ok(d)) if fills(at, p, d.width as f64, d.height as f64))) { return Ok(false); }
    // 真的發生過：在地獄的緋紅森林，藤蔓佔著三格，圍不起來，82 秒就回家了
    if tangle(block(bot, at)?) && let Err(e) = break_block(bot, at).await { println!("        藤蔓打不掉：{e}"); }
    let (eye, reach) = (bot.eye_position()?, bot.attributes()?.block_interaction_range.calculate());
    let Some((wall, point)) = grip(&bot.world()?.read().chunks, eye, reach, at) else { return Ok(false) };
    hold_fill(bot)?;
    face(bot, point).await?;
    bot.block_interact(wall);
    for _ in 0..8 { bot.wait_ticks(1).await; if hard()? { mark_own(at); return Ok(true); } }
    Ok(false)
}
/// 用土或鵝卵石把自己圍起來，怪物來的那面先堵。回傳放了哪些，和四面是不是都堵住了。
/// 頭頂旁邊沒有東西可以貼的話就空著，牆有兩格高，怪物爬不進來
pub async fn shell(bot: &Client, me: BlockPos, first: usize) -> Try<(Vec<BlockPos>, bool)> {
    let _ = tokio::time::timeout(Duration::from_secs(1), walk(bot, me)).await;
    press(bot, (None, false));
    let mut put = vec![];
    for at in sides(me, first) { if stuff(bot, at).await? { put.push(at); } }
    let mut shut = true;
    for at in &sides(me, first)[..8] {
        let s = block(bot, *at)?;
        if !s.is_collision_shape_empty() { continue; }
        shut = false;
        let foe = see::foes(bot)?.iter().any(|(e, _)| matches!((e.position(), e.dimensions()), (Ok(p), Ok(d)) if fills(*at, p, d.width as f64, d.height as f64)));
        let under = block(bot, at.down(1))?;
        println!("        還差 {} {} {}，那格是 {}，底下是 {}{}，眼睛在 {:.2}", at.x, at.y, at.z, BlockKind::from(s), BlockKind::from(under), if foe { "，怪物站在那裡" } else { "" }, bot.eye_position()?);
    }
    Ok((put, shut))
}
/// 往下挖兩格以後，四面和腳下是不是都是實心的石頭
fn snug(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos) -> bool {
    let full = |p: BlockPos| at(p).is_some_and(|s| s.is_collision_shape_full());
    full(me.down(3)) && [1, 2].iter().all(|&d| full(me.down(d)) && DIRS.iter().all(|&(x, z)| full(me.down(d) + BlockPos::new(x, 0, z))))
}
/// 圍不起來的話，往腳下挖兩格躲進石頭裡，再封住頭頂。回傳封頭頂放了哪些，沒躲成是 None
pub async fn duck(bot: &Client) -> Try<Option<Vec<BlockPos>>> {
    let me = see::block_at(bot.position()?);
    if !{ let world = bot.world()?; let world = world.read(); snug(|p| world.get_block_state(p), me) } { return Ok(None); }
    let dug = tokio::time::timeout(Duration::from_secs(5), async { sink(bot).await?; sink(bot).await }).await;
    press(bot, (None, false));
    match dug { Ok(r) => r?, Err(_) => return Err("5 秒內沒躲進去".into()) }
    let now = see::block_at(bot.position()?);
    let (put, shut) = shell(bot, now, 0).await?;
    Ok((shut && see::solid(block(bot, now.up(2))?).is_some()).then_some(put))
}
/// 一次掉這麼多才是被打。中毒一次只掉 1 滴，不能因為這樣就跑出去：真的發生過，牆圍好了，自己挖開走出去被打死
pub fn struck(before: f32, now: f32) -> bool { before - now >= 2.5 }
/// 躲在裡面吃東西、等血回滿。被打就是還有洞，馬上回去處理。最多一分半
pub async fn mend(bot: &Client) -> Try {
    let mut hp = bot.health()?;
    for t in 0..1800 {
        let now = bot.health()?;
        if struck(hp, now) { return Err("圍起來了還是被打".into()); }
        hp = now;
        if drink(bot).await? { continue; }
        // 沒東西吃又餓就回不了血，等毒退了就走
        if t >= 200 && (hp >= *crate::MOST.lock().unwrap() - 1. || t >= 600 && bot.hunger()?.food < 18 && !has_food(bot)) { break; }
        if bot.hunger()?.food < 18 && has_food(bot) { eat(bot).await?; }
        bot.wait_ticks(1).await;
    }
    Ok(())
}
/// 精英怪多近就要躲
pub const WARY: f64 = 20.;
/// 出門找東西的時候，精英怪還在這麼遠以外就繞開，再近就逃
pub const CLOSE: f64 = 14.;
/// 這麼近有過得來的精英怪，就不用魔法打任何怪物，牠們 30 格內都會追過來。
/// 真的發生過：隔著 19 格打一隻，旁邊 18 隻一起追來；打起來以後不能傳送，被追了 50 格打死
pub const HORDE: f64 = 32.;
/// 有劍有盾有護甲、血有六成，附近也沒有要躲的精英怪：普通怪物打得贏，不用看到就躲
pub fn bold(bot: &Client) -> azalea::Result<bool> {
    Ok(bot.health()? >= *crate::MOST.lock().unwrap() * 0.6 && bot.hunger()?.food > 6 && armored(bot)? && strong(bot)? && crate::brawl::dread(bot, 24.)?.is_empty())
}
/// far 格內真的過得來的精英怪站在哪裡，關在洞穴裡的不算，躲在水裡的要算。近的在前
pub fn menace(bot: &Client, far: f64) -> azalea::Result<Vec<BlockPos>> {
    let (all, me) = (elites(bot, far)?, see::block_at(bot.position()?));
    let world = bot.world()?;
    let world = world.read();
    Ok(all.into_iter().filter(|&foe| see::threat(|p| world.get_block_state(p).map(see::dry), me, foe)).collect())
}
/// 附近有沒有取了名字的怪物，伺服器的精英怪都有名字。硬打會輸
pub fn elite(bot: &Client) -> azalea::Result<bool> {
    Ok(!elites(bot, 8.)?.is_empty())
}
/// far 格內的精英怪站在哪裡，近的排前面
pub fn elites(bot: &Client, far: f64) -> azalea::Result<Vec<BlockPos>> {
    let me = bot.position()?;
    Ok(see::foes(bot)?.iter().filter(|(e, _)| see::named(e)).filter_map(|(e, _)| e.position().ok()).filter(|p| p.distance_to(me) < far).map(see::block_at).collect())
}

/// 可以拿來練等級的怪物站在哪裡，近的排前面。有名字的精英怪不算，苦力怕也不找。
/// 關在洞穴裡的也不找：一段一段追下去會越走越深，精英怪都在下面
pub fn prey(bot: &Client) -> azalea::Result<Vec<BlockPos>> {
    let me = bot.position()?;
    let all: Vec<BlockPos> = see::foes(bot)?.iter().filter(|(e, k)| *k != Kind::Creeper && !see::named(e)).filter_map(|(e, _)| e.position().ok()).filter(|p| p.distance_to(me) < 32.).map(see::block_at).collect();
    let world = bot.world()?;
    let world = world.read();
    Ok(all.into_iter().filter(|&foe| see::threat(|p| world.get_block_state(p), see::block_at(me), foe)).collect())
}
/// 血少於這麼多就別再硬打
const FLEE: f32 = 10.;
/// 基岩、屏障這種生存模式拆不掉的。真的發生過：一直挖基岩，卡了兩分半
pub fn solid(s: BlockState) -> bool { s.to_trait().behavior().destroy_time < 0. }
/// 換成不會放出去的東西，沒有就算了
pub fn empty(bot: &Client) { let _ = PICKS.iter().any(|&p| bot.hold(p).is_ok()); }
/// 有劍，血也夠，可以站著打
pub fn strong(bot: &Client) -> azalea::Result<bool> {
    Ok(bot.health()? > FLEE && weapon(bot)?.is_some_and(|w| w.1 >= GOOD))
}
/// 怪物已經打得到了，原本要做動作 a，要不要改成打。above 是牠在頭頂上面，再往下挖就躲得掉
pub fn stand(a: usize, strong: bool, creeper: bool, above: bool) -> bool {
    match a {
        0..=3 | UP => strong && !creeper,
        CAP => false, // 封得起來才會選這個，封好就打不到了
        DOWN => strong && !creeper || !above,
        _ => true,
    }
}

/// 從高處落下來用重錘打中的傷害：前 3 格每格多 4，再 5 格每格多 2，之後每格多 1
fn smash(base: f64, fall: f64) -> f64 { if fall < 1.5 { base } else { base + fall.min(3.) * 4. + (fall - 3.).clamp(0., 5.) * 2. + (fall - 8.).max(0.) } }
/// 墊這麼高再跳下來。近戰的怪物打不到，掉下來打中了也不會受傷，沒打中只扣一點血
const PERCH: usize = 3;
/// 值不值得用重錘：只有一隻近戰的、血很多、頭上夠空、方塊夠
fn heavy(mace: bool, foes: usize, melee: bool, hp: f32, room: bool, blocks: i32) -> bool { mace && foes == 1 && melee && hp >= 30. && room && blocks >= PERCH as i32 }
/// 往下掉的時候什麼時候揮：掉超過 1.5 格、打得到，而且快要碰到牠了
fn swing(fall: f64, far: f64, above: f64) -> bool { fall >= 1.5 && far <= 2.9 && above <= 1.2 }
/// 墊高 3 格，等重錘好了、牠走到腳邊，就跳下去砸。回傳有沒有砸中
async fn plunge(bot: &Client, at: BlockPos) -> Try<bool> {
    if count(bot, &ItemKind::Mace.into())? == 0 { return Ok(false); }
    let me = see::block_at(bot.position()?);
    let near = see::foes(bot)?.into_iter().filter(|(e, _)| e.position().is_ok_and(|p| p.distance_to(me.center_bottom()) < 8.)).collect::<Vec<_>>();
    let Some((foe, kind)) = near.iter().find(|(e, _)| e.position().is_ok_and(|p| see::block_at(p).distance_squared_to(at) <= 4)) else { return Ok(false) };
    let room = { let world = bot.world()?; let world = world.read(); (2..=PERCH as i32 + 2).all(|n| world.get_block_state(me.up(n)).is_some_and(|s| s.is_collision_shape_empty())) };
    if !heavy(true, near.len(), *kind == Kind::Melee, foe.health().unwrap_or(0.), room, count(bot, &filler())?) || !bot.physics()?.on_ground() { return Ok(false); }
    println!("        墊高用重錘砸，牠的血 {:.1}", foe.health().unwrap_or(0.));
    for _ in 0..PERCH { up(bot).await?; }
    let top = bot.position()?.y;
    bot.hold(ItemKind::Mace)?;
    let was = foe.health().unwrap_or(0.);
    // 最多等 4 秒，牠不過來就算了
    let mut hit = false;
    for t in 0..120 {
        bot.wait_ticks(1).await;
        let Ok(p) = foe.position() else { break };
        let here = bot.position()?;
        let (flat, fall) = ((p.x - here.x).hypot(p.z - here.z), top - here.y);
        let d = direction_looking_at(bot.eye_position()?, p.up(1.));
        bot.set_direction(d.y_rot(), d.x_rot());
        if bot.physics()?.on_ground() {
            if fall > 0.5 { break; } // 已經落地了
            if t < 80 && (bot.attack_cooldown_remaining_ticks() > 0 || flat > 2.2) { continue; }
            if flat > 3.5 { break; }
            bot.walk(WalkDirection::Forward);
        } else if swing(bot.physics()?.fall_distance as f64, bot.eye_position()?.distance_to(p.up(1.)), here.y - p.y - 1.8) {
            foe.attack();
            hit = true;
            break;
        }
    }
    bot.walk(WalkDirection::None);
    for _ in 0..30 { bot.wait_ticks(1).await; if bot.physics()?.on_ground() { break; } }
    if see::block_at(bot.position()?).y > me.y { for _ in 0..PERCH { down(bot).await?; } }
    if hit { bot.wait_ticks(3).await; println!("        重錘砸中，牠的血 {was:.1} → {:.1}，算起來是 {:.0}", if foe.is_alive() { foe.health().unwrap_or(0.) } else { 0. }, smash(6., PERCH as f64)); }
    Ok(hit)
}

/// 打一下 at 那格的怪物
pub async fn fight(bot: &Client, at: BlockPos) -> Try {
    // 被圍住或血不多的時候，有藥水就先喝
    let (crowd, hp) = (see::foes(bot)?.iter().filter(|(e, _)| e.position().is_ok_and(|p| bot.position().is_ok_and(|m| p.distance_to(m) < 6.))).count(), bot.health()? / *crate::MOST.lock().unwrap());
    let boss = crate::brawl::nerve(bot)?;
    let hard = crowd >= 3 || boss;
    if let Err(e) = ward(bot).await { println!("        左手換不了：{e}"); }
    if (hard || hp < 0.6) && hp > 0.3 && let Err(e) = crate::potion::sip(bot, crate::potion::Plight { tough: hard, weak: hp < 0.6, ..Default::default() }).await { println!("        {e}"); }
    // 血不到一半，又還沒貼上來，就吃金蘋果
    if hp < 0.5 && !golden(bot)? && let Err(e) = gild(bot).await { println!("        金蘋果吃不下去：{e}"); }
    // 墊高要一秒多，精英怪會趁機打，所以對牠不用重錘
    // 重錘打中會把自己彈起來，在地獄可能落進岩漿，所以不用
    if !boss && hp > 0.5 && !crate::hell::inside(bot)? && plunge(bot, at).await? { return Ok(()); }
    let mut up = false;
    let did = bout(bot, at, &mut up).await;
    if up { lower(bot); } // 中途出錯也要放下盾牌，不然接著不能挖
    let hits = did?;
    if hits > 1 { println!("        連打 {hits} 下"); }
    if hits > 0 { Ok(()) } else { Err("打不到怪物".into()) }
}
fn lower(bot: &Client) {
    bot.write_packet(ServerboundPlayerAction { action: s_player_action::Action::ReleaseUseItem, pos: BlockPos::new(0, 0, 0), direction: Direction::Down, seq: 0 });
}
/// 盾牌要不要舉著。up 是現在舉著，room 是有地方退。有地方退就放下，舉著走不快；武器快好了才舉的話來不及放下
fn guard(up: bool, room: bool, ground: bool, left: usize) -> bool { !room && (up || ground && left > RISE) }
/// 這一刻該做什麼
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Beat { Wait, Jump, Hit }
/// 起跳到開始往下掉要這麼多 tick，所以武器快好的時候就先跳
const RISE: usize = 6;
/// 跳砍的節奏：往下掉的時候打中是暴擊，1.5 倍傷害。left 是武器還要幾 tick 才好，fall 是正在往下掉，
/// leap 是這一下可以用跳的。跳起來卻沒打到，落地就直接打，不會一直跳
pub fn beat(left: usize, ground: bool, fall: bool, leap: bool) -> Beat {
    match (ground, leap) {
        (false, _) if left == 0 && fall => Beat::Hit,
        (false, _) => Beat::Wait,
        (true, true) if left <= RISE => Beat::Jump,
        (true, false) if left == 0 => Beat::Hit,
        _ => Beat::Wait,
    }
}
/// 頭上有兩格空的、腳下不是水，才跳得起來
fn headroom(bot: &Client) -> azalea::Result<bool> {
    let (me, wet) = (see::block_at(bot.position()?), bot.physics()?.is_in_water());
    let world = bot.world()?;
    let world = world.read();
    Ok(!wet && [2, 3].iter().all(|&n| world.get_block_state(me.up(n)).is_some_and(|s| s.is_collision_shape_empty())))
}
/// 拿劍被三隻以上圍住時站著打，橫掃打得到全部；跳砍只打得到一隻
fn sweeps(bot: &Client) -> azalea::Result<bool> {
    if !bot.get_held_item()?.kind().to_str().ends_with("_sword") { return Ok(false); }
    let me = bot.position()?;
    Ok(see::foes(bot)?.iter().filter(|(e, _)| e.position().is_ok_and(|p| p.distance_to(me) < 3.)).count() >= 3)
}
/// 一直打，最多 6 秒，打精英怪 15 秒，回傳打了幾下。武器冷卻的時候往後退，讓牠搆不到（見 brawl.rs）；
/// 退不了就站著，能跳就跳砍，冷卻的時候舉盾牌，面向怪物才擋得到
async fn bout(bot: &Client, at: BlockPos, up: &mut bool) -> Try<u32> {
    let ready = wield(bot)?;
    let wait = if ready { 0 } else { 13 }; // 剛換成劍，伺服器會重新算冷卻，太早打沒力
    let shield = on(bot, ItemKind::Shield)?.kind() == ItemKind::Shield;
    let (mut hits, mut calm) = (0, 0);
    let mut leapt = false; // 這一下已經跳過了
    let mut last: Option<(EntityRef, f32, bool)> = None; // 剛打的那隻、打之前的血、是不是跳砍
    let mut hurt: [Vec<String>; 2] = Default::default(); // 站著打和跳砍各掉多少血，用來比哪個痛
    let mut gone: Option<f64> = None; // 上一 tick 離對手多遠
    let most = if crate::brawl::nerve(bot)? { 300 } else { 120 };
    for t in 0..most {
        if let Some((foe, was, crit)) = &last && let Ok(now) = foe.health() && now < *was { hurt[*crit as usize].push(format!("{:.1}", was - now)); last = None; }
        if hits > 0 && (bot.health()? <= FLEE || creeper(bot)?) { break; }
        // 精英怪打到一半不敢打了，馬上收手去逃
        if most > 120 && t % 5 == 0 && !crate::brawl::dread(bot, WARY)?.is_empty() { break; }
        // 腳步：苦力怕照舊打一下就跑，不繞著牠
        let foe = if creeper(bot)? { None } else { crate::brawl::rival(bot)? };
        crate::brawl::track(bot, foe.as_ref().map(|f| &f.0));
        let mut room = false; // 有地方退，就不用舉盾牌，舉著走不快
        let mut near = true;
        if let Some((_, kind, feet)) = &foe {
            let me = bot.position()?;
            let gap = (feet.x - me.x).hypot(feet.z - me.z);
            let left = bot.attack_cooldown_remaining_ticks();
            let step = crate::brawl::foot(gap, gone.unwrap_or(gap) - gap, left, *kind == Kind::Archer);
            let yaw = direction_looking_at(bot.eye_position()?, feet.up(1.)).y_rot();
            let way = { let world = bot.world()?; let world = world.read(); crate::brawl::keys(|p| world.get_block_state(p), me, yaw, step) };
            bot.walk(way.unwrap_or_default());
            // 射箭的，或已經被貼上來，才舉盾牌
            (room, near, gone) = (way.is_some() && *kind != Kind::Archer && gap >= crate::brawl::CAUGHT, gap <= crate::brawl::HOP, Some(gap));
        } else { bot.walk(WalkDirection::None); gone = None; }
        let Some((foe, kind, p)) = target(bot, Some(at))? else {
            // 還在追過來或退開的，看著牠等武器好
            if let Some((_, _, feet)) = &foe { let d = direction_looking_at(bot.eye_position()?, feet.up(1.)); bot.set_direction(d.y_rot(), d.x_rot()); }
            calm += if foe.is_some() && t % 4 != 0 { 0 } else { 1 };
            if calm > 10 { break; } // 半秒都打不到，就讓保命規則決定
            bot.wait_ticks(1).await;
            continue;
        };
        calm = 0;
        let d = direction_looking_at(bot.eye_position()?, p);
        bot.set_direction(d.y_rot(), d.x_rot());
        let (body, left) = (bot.physics()?, bot.attack_cooldown_remaining_ticks().max(wait.max(t) - t));
        let (ground, fall) = (body.on_ground(), body.velocity.y < 0. && body.fall_distance > 0.);
        let next = beat(left, ground, fall, !leapt && kind != Kind::Creeper && !(room && near) && headroom(bot)? && !sweeps(bot)?);
        if next != Beat::Wait {
            if *up { // 舉著盾牌不能打
                lower(bot);
                *up = false;
                bot.wait_ticks(1).await;
            }
            if next == Beat::Jump {
                leapt = true;
                bot.set_jumping(true);
                bot.wait_ticks(1).await;
                bot.set_jumping(false);
                continue;
            }
            last = foe.health().ok().map(|h| (foe.clone(), h, !ground));
            foe.attack();
            (hits, leapt) = (hits + 1, false);
            bot.wait_ticks(1).await;
            if kind == Kind::Creeper { break; }
        } else if shield && *up && !guard(true, room, ground, left) { lower(bot); *up = false;
        } else if shield && !*up && guard(false, room, ground, left) {
            bot.write_packet(ServerboundUseItem { hand: InteractionHand::OffHand, seq: 0, y_rot: d.y_rot(), x_rot: d.x_rot() });
            *up = true;
        }
        bot.wait_ticks(1).await;
    }
    bot.walk(WalkDirection::None);
    for _ in 0..20 { crate::brawl::track(bot, None); if bot.physics()?.on_ground() { break; } bot.wait_ticks(1).await; } // 落地了才做別的事
    if hurt.iter().any(|h| !h.is_empty()) { println!("        傷害：站著打 [{}]，跳砍 [{}]", hurt[0].join(" "), hurt[1].join(" ")); }
    Ok(hits)
}

/// 追面前 at 那格的動物、打死、撿肉。不能挑最近的，那可能是別人圈在柵欄裡的。吃是另外一件事，餓了才吃得下
pub async fn hunt(bot: &Client, fence: &Fence, at: BlockPos) -> Try {
    let here = |p: Vec3| { let d = see::block_at(p) - at; d.x == 0 && d.z == 0 && d.y.abs() <= 1 };
    let Some(cow) = see::animals(bot)?.into_iter().find(|e| e.position().is_ok_and(here)) else { return Err("動物走開了".into()) };
    PICKS.iter().any(|&p| bot.hold(p).is_ok()); // 沒有劍，鎬打起來也比空手快
    let before = count(bot, &meat())?;
    while let (true, Ok(feet), Ok(size)) = (cow.is_alive(), cow.position(), cow.dimensions()) {
        let (eye, body) = (bot.eye_position()?, feet.up(size.height as f64 / 2.));
        let (d, far) = (direction_looking_at(eye, body), eye.distance_to(body));
        if far < 3. && reaches(bot, d, far)? {
            press(bot, (None, false));
            bot.set_direction(d.y_rot(), d.x_rot());
            if !bot.has_attack_cooldown() { cow.attack(); }
        } else {
            toward(bot, fence, body)?;
        }
        bot.wait_ticks(1).await;
    }
    for _ in 0..80 {
        if count(bot, &meat())? > before { return Ok(()); }
        fetch(bot, fence, |k| meat().contains(k, &VANILLA_TAGS) || k == ItemKind::Leather)?;
        bot.wait_ticks(1).await;
    }
    Err("沒拿到肉".into())
}

fn meat() -> Kinds {
    use ItemKind::*;
    vec![Beef, CookedBeef, Porkchop, CookedPorkchop, Mutton, CookedMutton, Chicken, CookedChicken].into()
}
/// 吃得飽的東西：肉和麵包
pub fn food() -> Kinds {
    use ItemKind::*;
    vec![Bread, BakedPotato, Beef, CookedBeef, Porkchop, CookedPorkchop, Mutton, CookedMutton, Chicken, CookedChicken].into()
}
pub fn has_food(bot: &Client) -> bool { count(bot, &food()).is_ok_and(|n| n > 0) }

/// 金蘋果的效果還在
pub fn golden(bot: &Client) -> azalea::Result<bool> { Ok(bot.component::<azalea::entity::ActiveEffects>()?.0.contains_key(&MobEffect::Absorption)) }
/// 打架的時候吃一個金蘋果：血多 4 點，再慢慢補。要 1.6 秒，邊吃邊退。沒有就回傳 false。平常餓了不吃這個
pub async fn gild(bot: &Client) -> Try<bool> {
    let k: Kinds = vec![ItemKind::GoldenApple, ItemKind::EnchantedGoldenApple].into();
    let had = count(bot, &k)?;
    if had == 0 { return Ok(false); }
    bot.set_jumping(false);
    bot.hold(k.clone())?;
    bot.wait_ticks(2).await;
    use_held(bot)?;
    let mut ate = false;
    for _ in 0..45 {
        if let Some((_, _, feet)) = crate::brawl::rival(bot)? {
            let me = bot.position()?;
            let yaw = direction_looking_at(bot.eye_position()?, feet.up(1.)).y_rot();
            bot.set_direction(yaw, 0.);
            let way = { let world = bot.world()?; let world = world.read(); crate::brawl::keys(|p| world.get_block_state(p), me, yaw, crate::brawl::Step::Back) };
            bot.walk(way.unwrap_or_default());
        } else { bot.walk(WalkDirection::None); }
        bot.wait_ticks(1).await;
        if count(bot, &k)? < had { ate = true; break; }
    }
    bot.walk(WalkDirection::None);
    if ate { println!("        吃了金蘋果，血 {:.1}", bot.health()?); }
    Ok(ate)
}
/// 生的肉和煮熟變成什麼
const RAW: [(ItemKind, ItemKind); 4] = [
    (ItemKind::Beef, ItemKind::CookedBeef), (ItemKind::Porkchop, ItemKind::CookedPorkchop),
    (ItemKind::Mutton, ItemKind::CookedMutton), (ItemKind::Chicken, ItemKind::CookedChicken),
];
/// 飽食剩這麼少，還沒煮也先吃，不要餓到扣血
const STARVING: u32 = 6;
/// 走遠路時血剩這麼少，就先停下來吃東西
pub const HURT: f32 = 10.;
/// 血剩上限的幾成要先補：平常六成，已經在休息就等到九成，才不會在門檻上下一直停
pub fn low(most: f32, resting: bool) -> i32 { (most * if resting { 0.9 } else { 0.6 }) as i32 }
/// 一次最多煮幾塊，一塊要 10 秒
const BATCH: i32 = 4;

/// 朝現在看的方向用手上的東西，對著哪裡由伺服器自己算
pub fn use_held(bot: &Client) -> azalea::Result<()> {
    let d = bot.direction()?;
    bot.write_packet(ServerboundUseItem { hand: InteractionHand::MainHand, seq: 0, y_rot: d.y_rot(), x_rot: d.x_rot() });
    Ok(())
}

/// 有食物又吃得下就吃一個。熟的先吃，生的留著煮，快餓壞了才吃。回傳有沒有吃到
pub async fn eat(bot: &Client) -> Try<bool> {
    let (full, now) = (bot.hunger()?.food, bot.direction()?);
    let mut ready = vec![ItemKind::Bread, ItemKind::BakedPotato];
    ready.extend(RAW.map(|r| r.1));
    let mut what: Kinds = ready.into();
    if full <= STARVING && count(bot, &what)? == 0 { what = food(); }
    if full > 17 || count(bot, &what)? == 0 { return Ok(false); }
    // 點到方塊的話，遊戲會當成要用那個方塊，不會吃。找一個伸手碰不到東西的方向
    let mut look = [-90., -45., 0.].into_iter().flat_map(|x| YAW.map(|y| LookDirection::new(y, x)));
    let reach = bot.attributes()?.block_interaction_range.calculate();
    let open = look.find(|&d| reaches(bot, d, reach).unwrap_or(false));
    let d = open.unwrap_or(now);
    bot.hold(what)?;
    bot.set_direction(d.y_rot(), d.x_rot());
    bot.wait_ticks(2).await;
    // 在直井裡四面都是方塊，就直接跟伺服器說要用手上的東西
    if open.is_some() { bot.start_use_item(); } else { use_held(bot)?; }
    let ate = swallowed(bot, full).await;
    bot.set_direction(now.y_rot(), now.x_rot());
    ate
}
async fn swallowed(bot: &Client, food: u32) -> Try<bool> {
    for _ in 0..50 {
        if bot.hunger()?.food > food { return Ok(true); }
        bot.wait_ticks(1).await;
    }
    Err("東西吃不下去".into())
}

/// 往掉在附近的東西走一 tick。沒看到就站在原地，不然會照上一次按的一直往前走
pub fn fetch(bot: &Client, fence: &Fence, want: impl Fn(ItemKind) -> bool) -> azalea::Result<()> {
    let me = bot.position()?;
    let drop = see::near::<With<Item>>(bot)?.into_iter().find(|e| e.get_component::<ItemItem>().is_some_and(|i| want(i.0.kind())));
    let to = drop.and_then(|e| e.position().ok()).filter(|p| p.distance_to(me) < 6.);
    toward(bot, fence, to.unwrap_or(me))
}

// ---------- 合成、放東西、燒

/// 做一個東西。伺服器慢的時候成品會來不及出現，所以沒做成就等一下再試一次
pub async fn craft(bot: &Client, what: impl Into<Kinds>, table: Option<BlockPos>) -> Try {
    let what = what.into();
    let before = count(bot, &what)?;
    let Err(e) = craft_once(bot, &what, before, table).await else { return Ok(()) };
    bot.wait_ticks(10).await; // 等材料退回背包，也可能成品這時才到
    if count(bot, &what)? > before { return Ok(()); }
    println!("        合成沒成功，再試一次：{e}");
    craft_once(bot, &what, before, table).await
}

/// 合成一次。table 是工作台，沒有就用背包裡的 2×2
async fn craft_once(bot: &Client, what: &Kinds, before: i32, table: Option<BlockPos>) -> Try {
    // 做完不能馬上關，不然伺服器送來的背包修正會被丟掉。沒做成的時候也一樣
    let made = match table {
        Some(t) => {
            face(bot, aim(bot, t, false)?.ok_or("點不到工作台")?).await?;
            let table = bot.open_crafting_table_at_with_timeout_ticks(t, Some(40)).await?;
            let made = table.craft(what.clone()).await;
            bot.wait_ticks(3).await;
            made
        }
        None => {
            let bag = bot.open_inventory()?;
            let made = bag.craft(what.clone()).await;
            bot.wait_ticks(3).await;
            made
        }
    };
    // 視窗關好才能做下一件事，不然接著拿東西會點在關掉的視窗裡，伺服器不認，東西就放不下去
    while bot.get_container()?.id() != 0 { bot.get_container()?.send_close(); bot.wait_ticks(1).await; }
    bot.wait_ticks(2).await;
    made?;
    if count(bot, what)? > before { Ok(()) } else { Err("做好的東西沒進背包".into()) }
}

/// 把背包裡的方塊放在前面的地上
async fn place(bot: &Client, column: BlockPos, item: ItemKind) -> Try {
    let floor = column.up(ground(bot, column)?.ok_or("前面沒有地面")?);
    let at = floor.up(1);
    walk(bot, see::block_at(bot.position()?)).await?; // 身體超出自己這格會擋住，先站回正中央
    bot.hold(item)?;
    // 點地面；被草擋住就點草，東西會直接取代它
    let (on, point) = match aim(bot, floor, true)? {
        Some(p) => (floor, p),
        None => (at, aim(bot, at, false)?.ok_or("看不到前面的地面")?),
    };
    face(bot, point).await?;
    bot.block_interact(on);
    for _ in 0..40 {
        bot.wait_ticks(1).await;
        if matches!((item, block(bot, at)?.into()), (ItemKind::CraftingTable, BlockKind::CraftingTable) | (ItemKind::Furnace, BlockKind::Furnace)) {
            println!("        放在 {} {} {}", at.x, at.y, at.z);
            crate::reclaim::note(at); // 之後要收才找得到
            return Ok(());
        }
    }
    Err("伺服器沒讓它放下去".into())
}

/// 在身邊空著的地方放下工作台，四面都是石頭就先挖一格。回傳放在哪裡
pub async fn bench(bot: &Client, me: BlockPos) -> Try<BlockPos> {
    halt(bot, me).await?;
    let sides = [me.north(1), me.south(1), me.east(1), me.west(1)];
    let full = |p: BlockPos| -> azalea::Result<bool> { Ok(block(bot, p)?.is_collision_shape_full()) };
    let mut at = None;
    for p in sides { if block(bot, p)?.is_air() && full(p.down(1))? { at = Some(p); break; } }
    // 挖開以後旁邊不能是水或岩漿
    if at.is_none() { for p in sides {
        let ok = { let world = bot.world()?; let world = world.read(); crate::go::clear(|q| world.get_block_state(q), &[p], |_| false).is_some() && !crate::nether::beside(|q| world.get_block_state(q), p) };
        if ok && full(p.down(1))? && break_block(bot, p).await.is_ok() { at = Some(p); break; }
    } }
    let at = at.ok_or("旁邊沒地方放工作台")?;
    bot.hold(ItemKind::CraftingTable)?;
    face(bot, aim(bot, at.down(1), true)?.ok_or("看不到地面")?).await?;
    bot.block_interact(at.down(1));
    for _ in 0..40 { bot.wait_ticks(1).await; if BlockKind::from(block(bot, at)?) == BlockKind::CraftingTable { return Ok(at); } }
    Err("工作台放不下去".into())
}
/// 身上每種生肉有幾塊可以煮。做料理要用的先留著，沒有別的可以吃才一起煮
fn spare(bot: &Client) -> azalea::Result<[i32; RAW.len()]> {
    let mut ready = vec![ItemKind::Bread, ItemKind::BakedPotato];
    ready.extend(RAW.map(|r| r.1));
    let fed = count(bot, &ready.into())? >= 4;
    let mut all = [0; RAW.len()];
    for (n, r) in all.iter_mut().zip(RAW) { *n = (count(bot, &r.0.into())? - if fed { crate::feast::saved(r.0) } else { 0 }).max(0); }
    Ok(all)
}
/// 身上有幾塊生肉要煮
pub fn raw(bot: &Client) -> azalea::Result<i32> { Ok(spare(bot)?.iter().sum()) }
/// 煮 n 塊要放什麼燃料、放幾個：煤一個煮 8 塊，木板和原木一個煮 1 塊半
fn fuel(inv: &[u32; ITEMS], n: i32) -> Option<(Kinds, i32)> {
    let wood = (n * 2 + 2) / 3;
    if inv[COAL] > 0 { Some((items::COALS.into(), 1)) }
    else if inv[PLANK] as i32 >= wood { Some((items::PLANKS.into(), wood)) }
    else if inv[LOG] as i32 >= wood { Some((items::LOGS.into(), wood)) }
    else { None }
}
pub fn has_fuel(w: &World, n: i32) -> bool { fuel(&w.inv, n.min(BATCH)).is_some() }
/// 點得到的熔爐
pub fn furnace(bot: &Client, w: &World) -> azalea::Result<Option<BlockPos>> { station(bot, w, Block::Furnace) }

/// 一塊煤或炭加一根木棒，做 4 支火把。不用工作台
pub async fn torches(bot: &Client, me: BlockPos) -> Try {
    halt(bot, me).await?;
    let did = tokio::time::timeout(Duration::from_secs(8), craft(bot, ItemKind::Torch, None)).await;
    did.unwrap_or_else(|_| Err("8 秒內沒做完".into()))
}

/// 沒有煤也沒有炭的時候，一次把幾根原木燒成炭。一塊炭可以煮 8 塊肉，燒鐵錠也能用
const CHAR: i32 = 2;
/// 木頭夠燒炭：要燒的，加上當燃料的
pub fn can_char(w: &World) -> bool {
    let mut rest = w.inv;
    if rest[COAL] > 0 || rest[LOG] < CHAR as u32 { return false; }
    rest[LOG] -= CHAR as u32;
    fuel(&rest, CHAR).is_some()
}

/// 用身邊的熔爐煮肉，回傳煮熟幾塊。有怪物來就把東西拿回來，先不煮
pub async fn cook(bot: &Client, w: &World, me: BlockPos, at: BlockPos) -> Try<i32> {
    let (mut kind, mut n) = (RAW[0], 0);
    for (r, c) in RAW.into_iter().zip(spare(bot)?) { if c > n { (kind, n) = (r, c); } }
    burn(bot, w, me, at, kind.0.into(), kind.1, n.min(BATCH)).await
}
/// 用身邊的熔爐把原木燒成炭
pub async fn char(bot: &Client, w: &World, me: BlockPos, at: BlockPos) -> Try<i32> {
    burn(bot, w, me, at, items::LOGS.into(), ItemKind::Charcoal, CHAR).await
}
pub async fn burn(bot: &Client, w: &World, me: BlockPos, at: BlockPos, from: Kinds, to: ItemKind, n: i32) -> Try<i32> {
    halt(bot, me).await?;
    let did = tokio::time::timeout(Duration::from_secs(60), roast(bot, w, at, from, to.into(), n)).await;
    if let Ok(open) = bot.get_container() && open.id() != 0 { open.send_close(); }
    bot.wait_ticks(2).await;
    did.unwrap_or_else(|_| Err("60 秒內沒燒完".into()))
}
async fn roast(bot: &Client, w: &World, at: BlockPos, from: Kinds, done: Kinds, n: i32) -> Try<i32> {
    let (what, much) = fuel(&w.inv, n).ok_or("沒有燃料")?;
    let before = count(bot, &done)?;
    face(bot, aim(bot, at, false)?.ok_or("點不到熔爐")?).await?;
    let furnace = bot.open_container_at_with_timeout_ticks(at, Some(40)).await?;
    if furnace.kind()? != Some(MenuKind::Furnace) { return Err("那不是熔爐".into()); }
    bot.wait_ticks(2).await; // 等裡面的東西送過來
    let held = |i: usize| furnace.menu().map(|m| m.slot(i).map_or(0, |s| s.count()));
    if held(Menu::FURNACE_RESULT_SLOT)? > 0 || held(Menu::FURNACE_INGREDIENT_SLOT)? > 0 { return Err("熔爐裡有別的東西".into()); }
    put(&furnace, from, Menu::FURNACE_INGREDIENT_SLOT, n)?;
    bot.wait_ticks(1).await;
    let lit = held(Menu::FURNACE_FUEL_SLOT)? > 0 || put(&furnace, what, Menu::FURNACE_FUEL_SLOT, much).is_ok();
    let mut safe = true;
    while lit && safe && held(Menu::FURNACE_RESULT_SLOT)? < n {
        bot.wait_ticks(10).await;
        safe = see::look(bot, &Fence::default())?.foes.is_empty();
    }
    // 沒煮完的和剩下的燃料也拿回來
    for i in [Menu::FURNACE_RESULT_SLOT, Menu::FURNACE_INGREDIENT_SLOT, Menu::FURNACE_FUEL_SLOT] { if held(i)? > 0 { furnace.shift_click(i); } }
    bot.wait_ticks(5).await;
    let got = count(bot, &done)? - before;
    if got > 0 { Ok(got) } else if safe { Err(if lit { "燒好的東西沒進背包" } else { "燃料不夠" }.into()) } else { Err("有怪物，先不燒".into()) }
}

/// 不等的燒法：把燒好的拿出來，裡面空了就再放 n 個和 fuel 個煤。回傳裡面現在還有幾個在燒，和新的有沒有放進去。
/// 真的發生過：剩 4 個沒燒完火就熄了，沒有人補煤，那個熔爐卡了四個小時，石頭都沒有燒
pub async fn bake(bot: &Client, at: BlockPos, what: ItemKind, n: i32, fuel: i32) -> Try<(i32, bool)> {
    // 煤和木炭不能放在同一格，所以只算比較多的那種
    let coal = count(bot, &ItemKind::Coal.into())?.max(count(bot, &ItemKind::Charcoal.into())?);
    face(bot, aim(bot, at, false)?.ok_or("點不到熔爐")?).await?;
    let furnace = bot.open_container_at_with_timeout_ticks(at, Some(40)).await?;
    if furnace.kind()? != Some(MenuKind::Furnace) { return Err("那不是熔爐".into()); }
    bot.wait_ticks(5).await; // 等裡面的東西送過來
    let held = |i: usize| furnace.menu().map(|m| m.slot(i).map_or(0, |s| s.count()));
    if held(Menu::FURNACE_RESULT_SLOT)? > 0 { furnace.shift_click(Menu::FURNACE_RESULT_SLOT); bot.wait_ticks(3).await; }
    let stale = held(Menu::FURNACE_INGREDIENT_SLOT)?;
    let fresh = stale == 0 && n > 0;
    if fresh { put(&furnace, what, Menu::FURNACE_INGREDIENT_SLOT, n)?; bot.wait_ticks(1).await; }
    // 上次沒燒完的也要有煤，身上不夠就有幾個放幾個，下次再補
    let lit = || block(bot, at).map(|s| s.to_trait().property_map().get("lit").is_some_and(|v| *v == "true"));
    let more = if fresh { fuel } else if stale > 0 && !lit()? { (stale + 7) / 8 } else { 0 };
    let more = (more - held(Menu::FURNACE_FUEL_SLOT)?).min(coal);
    if more > 0 { put(&furnace, items::COALS, Menu::FURNACE_FUEL_SLOT, more)?; bot.wait_ticks(3).await; }
    let left = held(Menu::FURNACE_INGREDIENT_SLOT)?;
    furnace.close();
    bot.wait_ticks(5).await;
    Ok((left, fresh))
}

/// 燒一個鐵錠，要等 10 秒
async fn smelt(bot: &Client, at: BlockPos) -> Try {
    let ingot: Kinds = ItemKind::IronIngot.into();
    let before = count(bot, &ingot)?;
    face(bot, aim(bot, at, false)?.ok_or("點不到熔爐")?).await?;
    let furnace = bot.open_container_at_with_timeout_ticks(at, Some(40)).await?;
    if furnace.kind()? != Some(MenuKind::Furnace) { return Err("那不是熔爐".into()); }
    bot.wait_ticks(2).await; // 等裡面的東西送過來
    let empty = |i: usize| furnace.menu().map(|m| m.slot(i).is_none_or(|s| s.is_empty()));
    let mine = |i: usize, k: Kinds| furnace.menu().map(|m| m.slot(i).is_none_or(|s| s.is_empty() || k.contains(s.kind(), &VANILLA_TAGS)));
    if !mine(Menu::FURNACE_RESULT_SLOT, ingot.clone())? || !mine(Menu::FURNACE_INGREDIENT_SLOT, ItemKind::RawIron.into())? { return Err("熔爐裡是別人的東西".into()); }
    if empty(Menu::FURNACE_RESULT_SLOT)? {
        let lit = block(bot, at)?.to_trait().property_map().get("lit").is_some_and(|v| *v == "true");
        if empty(Menu::FURNACE_INGREDIENT_SLOT)? { put(&furnace, ItemKind::RawIron, Menu::FURNACE_INGREDIENT_SLOT, 1)?; }
        if !lit && empty(Menu::FURNACE_FUEL_SLOT)? { put(&furnace, items::COALS, Menu::FURNACE_FUEL_SLOT, 1)?; }
        while empty(Menu::FURNACE_RESULT_SLOT)? { bot.wait_ticks(1).await; }
    }
    furnace.shift_click(Menu::FURNACE_RESULT_SLOT);
    bot.wait_ticks(5).await;
    if count(bot, &ingot)? > before { Ok(()) } else { Err("鐵錠沒進背包".into()) }
}

/// 從背包拿 n 個放進容器的第 to 格。只拿同一種，樺木和橡木不能放在同一格
pub fn put(into: &ContainerHandle, what: impl Into<Kinds>, to: usize, n: i32) -> Try {
    let (menu, what) = (into.menu()?, what.into());
    let has = |k: ItemKind| menu.slots()[menu.player_slots_range()].iter().filter(|s| s.kind() == k).map(|s| s.count()).sum::<i32>();
    let kind = menu.slots()[menu.player_slots_range()].iter().map(|s| s.kind()).find(|&k| what.contains(k, &VANILLA_TAGS) && has(k) >= n).ok_or("材料不夠")?;
    let mut left = n;
    for from in menu.player_slots_range() {
        // 一格不夠就再拿下一格
        let have = menu.slot(from).filter(|s| s.kind() == kind).map_or(0, |s| s.count()).min(left);
        if have == 0 { continue; }
        into.left_click(from);
        for _ in 0..have { into.right_click(to); }
        into.left_click(from);
        left -= have;
    }
    Ok(())
}

// ---------- 看和數

pub fn block(bot: &Client, at: BlockPos) -> azalea::Result<BlockState> {
    Ok(bot.world()?.read().get_block_state(at).unwrap_or_default())
}

/// 要用鎬挖，身上卻沒有可以拿來挖的。用手挖很慢，又什麼都不會掉
pub fn bare(bot: &Client, at: BlockPos) -> azalea::Result<bool> { Ok(stony(block(bot, at)?) && see::total(bot, &PICKS)? == 0 && see::lasts(bot, ItemKind::DiamondPickaxe)? <= KEEP) }
/// 用鎬挖才快的
fn stony(s: BlockState) -> bool { VANILLA_TAGS[tag::MINEABLE_PICKAXE].contains(&s.into()) }

/// 空氣、雜草這些，放東西會直接取代掉
pub fn replaceable(s: BlockState) -> bool { VANILLA_TAGS[tag::REPLACEABLE].contains(&s.into()) }

/// 面向 dir 的時候前面那根柱子，高度是腳那格
fn front(bot: &Client, dir: usize) -> azalea::Result<BlockPos> {
    Ok(see::block_at(bot.position()?) + BlockPos::new(DIRS[dir].0, 0, DIRS[dir].1))
}

fn ground(bot: &Client, column: BlockPos) -> azalea::Result<Option<i32>> {
    let world = bot.world()?;
    let world = world.read();
    Ok(mc_self_learn::world::ground(|y| see::solid(world.get_block_state(column.up(y)).unwrap_or_default())))
}

/// 這根柱子裡 AI 看到的那個方塊：先看頭的高度，再看腳
fn find(bot: &Client, column: BlockPos, kind: Block) -> azalea::Result<Option<BlockPos>> {
    let world = bot.world()?;
    let world = world.read();
    Ok([1, 0].map(|y| column.up(y)).into_iter().find(|&p| world.get_block_state(p).and_then(see::solid) == Some(kind)))
}

/// 打開箱子。伺服器剛好在更新背包的話，函式庫會誤以為沒打開，所以多試幾次
pub async fn unbox(bot: &Client, at: BlockPos) -> Try<azalea::container::handle::ContainerHandle> {
    face(bot, aim(bot, at, false)?.ok_or("看不到箱子")?).await?;
    let mut why = None;
    for _ in 0..4 {
        match bot.open_container_at_with_timeout_ticks(at, Some(60)).await {
            Ok(chest) => { bot.wait_ticks(10).await; return Ok(chest); } // 等裡面的東西送來
            Err(e) => why = Some(e),
        }
        bot.wait_ticks(10).await;
        if let Ok(open) = bot.get_container() && open.id() != 0 { open.send_close(); bot.wait_ticks(5).await; }
    }
    Err(why.map_or("打不開箱子".into(), |e| e.into()))
}

/// 視野裡最近又點得到的工作台或熔爐
fn station(bot: &Client, w: &World, kind: Block) -> azalea::Result<Option<BlockPos>> {
    let me = see::block_at(bot.position()?);
    let mut all = vec![];
    for z in -RADIUS..=RADIUS { for x in -RADIUS..=RADIUS {
        if w.at(w.x + x, w.y + z) == kind && let Some(p) = find(bot, me + BlockPos::new(x, 0, z), kind)? { all.push((x * x + z * z, p)); }
    } }
    all.sort_by_key(|a| a.0);
    for (_, p) in all { if aim(bot, p, false)?.is_some() { return Ok(Some(p)); } }
    Ok(None)
}

/// 從現在的位置看得到那個方塊的哪一點，太遠或被擋住就沒有。top 是一定要點在頂面
pub fn aim(bot: &Client, at: BlockPos, top: bool) -> azalea::Result<Option<Vec3>> {
    let (eye, reach) = (bot.eye_position()?, bot.attributes()?.block_interaction_range.calculate());
    Ok(sight(&bot.world()?.read().chunks, eye, reach, at, top))
}

/// 一個方塊可以看的點：照它真正的形狀，每一塊的正中央和六個面。
/// 真的發生過：落葉只有一小片，看格子正中央會看到底下的土，那塊田就一直種不成
fn spots(chunks: &ChunkStorage, at: BlockPos) -> Vec<Vec3> {
    let points = |c: Vec3, x: f64, y: f64, z: f64| [c, c.up(y), c.north(z), c.south(z), c.east(x), c.west(x), c.down(y)];
    let shape = chunks.get_block_state(at).map(|s| s.outline_shape(at).to_aabbs()).unwrap_or_default();
    if shape.is_empty() { return points(at.center(), 0.49, 0.49, 0.49).into(); }
    let low = Vec3::new(at.x as f64, at.y as f64, at.z as f64);
    shape.iter().flat_map(|b| { let half = (b.max - b.min) * 0.49; points(low + b.get_center(), half.x, half.y, half.z) }).collect()
}
/// 從 eye 看 at 的正中央和六個面，哪一點沒被擋住
pub fn sight(chunks: &ChunkStorage, eye: Vec3, reach: f64, at: BlockPos, top: bool) -> Option<Vec3> {
    spots(chunks, at).into_iter().find(|&p| {
        let hit = pick_block(direction_looking_at(eye, p), eye, chunks, reach);
        !hit.miss && hit.block_pos == at && (!top || hit.direction == Direction::Up)
    })
}

/// 從 eye 看 at，被哪一格落葉或草擋住。身體穿得過去的才算，水和岩漿不算。
/// 每個面都要看：斜著看地上那格的正中央，會先碰到旁邊的地，看不到蓋在上面的落葉
fn veil(chunks: &ChunkStorage, eye: Vec3, at: BlockPos) -> Option<BlockPos> {
    spots(chunks, at).into_iter().find_map(|p| {
        let hit = pick_block(direction_looking_at(eye, p), eye, chunks, eye.distance_to(p));
        let s = chunks.get_block_state(hit.block_pos)?;
        (!hit.miss && hit.block_pos != at && !s.is_air() && s.is_collision_shape_empty() && FluidState::from(s).kind == FluidKind::Empty).then_some(hit.block_pos)
    })
}

/// 往那個方向 far 格以內都沒有方塊擋著
fn reaches(bot: &Client, d: LookDirection, far: f64) -> azalea::Result<bool> {
    Ok(pick_block(d, bot.eye_position()?, &bot.world()?.read().chunks, far).miss)
}

pub async fn face(bot: &Client, p: Vec3) -> azalea::Result<()> {
    let d = direction_looking_at(bot.eye_position()?, p);
    bot.set_direction(d.y_rot(), d.x_rot());
    bot.wait_ticks(2).await; // 等伺服器收到新的面向和手上的東西
    Ok(())
}

/// 背包裡有幾個
pub fn count(bot: &Client, what: &Kinds) -> azalea::Result<i32> {
    let menu = bot.menu()?;
    Ok(menu.slots()[menu.player_slots_range()].iter().filter(|i| what.contains(i.kind(), &VANILLA_TAGS)).map(|i| i.count()).sum())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use azalea::core::position::ChunkPos;
    use azalea::entity::{Jumping, Physics};
    use azalea::pathfinder::simulation::{SimulatedPlayerBundle, Simulation};
    use azalea::registry::holder::{default::VANILLA_REGISTRY_CONTENTS, recipe::RecipeData};
    use azalea::world::{Chunk, PartialChunkStorage};
    use azalea::{ClientMovementState, movement::{StartSprintEvent, StartWalkEvent}};

    /// 算得出來有幾塊的，都真的拿得出來墊。漏掉一種的話，會以為夠卻一直放不出來
    #[test]
    fn every_filler_can_be_held() {
        for k in [ItemKind::Dirt, ItemKind::CoarseDirt, ItemKind::Cobblestone, ItemKind::CobbledDeepslate, ItemKind::Blackstone, ItemKind::Netherrack, ItemKind::EndStone] {
            assert!(filler().contains(k, &VANILLA_TAGS) && pads().iter().any(|f| f.contains(k, &VANILLA_TAGS)), "{k:?}");
        }
    }
    #[test]
    fn ducks_only_into_solid_rock() {
        let me = BlockPos::new(5, 30, 5);
        let rock = |hole: Option<(BlockPos, BlockKind)>| move |p: BlockPos| Some(match hole { Some((h, k)) if h == p => k.into(), _ => if p.y < me.y { BlockKind::Stone.into() } else { BlockState::AIR } });
        assert!(snug(rock(None), me));
        for hole in [me.down(1), me.down(2), me.down(3), me.down(2) + BlockPos::new(1, 0, 0), me.down(1) + BlockPos::new(0, 0, -1)] {
            assert!(!snug(rock(Some((hole, BlockKind::Air))), me), "旁邊或底下是洞穴 {hole:?}");
            assert!(!snug(rock(Some((hole, BlockKind::Lava))), me), "有岩漿 {hole:?}");
        }
        assert!(snug(rock(Some((me.down(4), BlockKind::Air))), me));
    }
    /// 平坦草地，再擺上這些方塊。座標以腳站的那格為準：東、上、南。
    /// 方塊實際放在 PartialChunkStorage，ChunkStorage 只是指過去，兩個都要留著
    pub fn flat(put: &[(i32, i32, i32, BlockKind)]) -> (PartialChunkStorage, ChunkStorage) {
        let (mut near, mut chunks) = (PartialChunkStorage::default(), ChunkStorage::default());
        near.set(&ChunkPos::new(0, 0), Some(Chunk::default()), &mut chunks);
        for x in 0..16 { for z in 0..16 { chunks.set_block_state(BlockPos::new(x, 69, z), BlockKind::GrassBlock.into()); } }
        for &(x, y, z, k) in put { chunks.set_block_state(BlockPos::new(8 + x, 70 + y, 8 + z), k.into()); }
        (near, chunks)
    }
    /// 0 到 n 分成 4 份同時做，結果照順序排
    pub fn share<T: Send>(n: usize, each: impl Fn(usize) -> T + Sync) -> Vec<T> {
        let each = &each;
        std::thread::scope(|s| {
            let parts: Vec<_> = (0..4).map(|k| s.spawn(move || (n * k / 4..n * (k + 1) / 4).map(each).collect::<Vec<_>>())).collect();
            parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
        })
    }

    /// 真的發生過：拿動作的編號當面向去查，合成石鎬的時候當掉
    #[test]
    fn every_action_has_a_limit() {
        let mut w = World::sized(see::AREA);
        for dir in 0..4 { w.dir = dir; for a in 0..ACTIONS { assert!((1..=140).contains(&limit(&w, a))); } }
    }

    /// 站在格子正中央，眼睛高 1.62、手長 4.5，跟真的玩家一樣
    #[test]
    fn only_clicks_what_a_player_could() {
        use BlockKind::*;
        let sees = |put: &[(i32, i32, i32, BlockKind)], (x, y, z): (i32, i32, i32), top| {
            let world = flat(put);
            sight(&world.1, Vec3::new(8.5, 71.62, 8.5), 4.5, BlockPos::new(8 + x, 70 + y, 8 + z), top).is_some()
        };
        for (dx, dz) in DIRS {
            // 兩格高的牆或樹幹：上下兩塊都點得到，後面那塊點不到
            let wall = [(dx, 0, dz, Stone), (dx, 1, dz, Stone), (dx * 2, 0, dz * 2, CoalOre)];
            assert!(sees(&wall, (dx, 0, dz), false) && sees(&wall, (dx, 1, dz), false), "{dx} {dz} 牆");
            assert!(!sees(&wall, (dx * 2, 0, dz * 2), false), "{dx} {dz} 隔著牆");
            // 前面的地面點得到頂面；長了草也一定點得到其中一個
            assert!(sees(&[], (dx, -1, dz), true), "{dx} {dz} 地面");
            for k in [ShortGrass, Fern, TallGrass, DeadBush] {
                assert!(sees(&[(dx, 0, dz, k)], (dx, -1, dz), true) || sees(&[(dx, 0, dz, k)], (dx, 0, dz), false), "{dx} {dz} {k:?}");
            }
            // 高一格的地面也放得了東西
            assert!(sees(&[(dx, 0, dz, GrassBlock)], (dx, 0, dz), true), "{dx} {dz} 高一格");
        }
        // 視野裡的工作台，除了最遠的四個角都點得到
        for z in -RADIUS..=RADIUS { for x in -RADIUS..=RADIUS {
            if (x, z) == (0, 0) { continue; }
            let corner = x.abs() == RADIUS && z.abs() == RADIUS;
            assert_eq!(sees(&[(x, 0, z, CraftingTable)], (x, 0, z), false), !corner, "工作台在 {x} {z}");
        } }
    }

    /// 挖下去三格深就封得住頭頂；才兩格深的話，頭上那格旁邊是空的，沒有牆可以貼
    #[test]
    fn caps_from_inside_a_hole() {
        for deep in 1..=4 {
            let mut put = vec![];
            for y in -deep - 1..0 { for (x, z) in DIRS.into_iter().chain([(0, 0)]) {
                put.push((x, y, z, if (x, z) != (0, 0) || y == -deep - 1 { BlockKind::Stone } else { BlockKind::Air }));
            } }
            let (world, feet) = (flat(&put), 70 - deep);
            let eye = Vec3::new(8.5, feet as f64 + 1.62, 8.5);
            assert_eq!(hook(&world.1, eye, 4.5, BlockPos::new(8, feet + 2, 8)).is_some(), deep >= 3, "{deep} 格深");
        }
    }

    /// 放東西只會取代雜草，不會弄壞可能是別人放的東西
    #[test]
    fn placing_never_breaks_things() {
        use BlockKind::*;
        for k in [Air, ShortGrass, TallGrass, Fern, DeadBush, LeafLitter] { assert!(replaceable(k.into()), "{k:?}"); }
        for k in [Torch, WallTorch, OakSign, Rail, RedstoneWire, Wheat, Lever, OakSapling, Poppy, WhiteCarpet, StonePressurePlate] { assert!(!replaceable(k.into()), "{k:?}"); }
    }

    /// 裝備的鐵錠數要跟遊戲的配方一樣，護甲的四格也要對
    /// 遊戲的頭是 4、胸是 3、腿是 2、腳是 1，用函式庫真的讀一次
    #[test]
    fn reads_where_it_is_worn() {
        use azalea::buf::AzBuf;
        for (id, iron) in [(4u8, ItemKind::IronHelmet), (3, ItemKind::IronChestplate), (2, ItemKind::IronLeggings), (1, ItemKind::IronBoots)] {
            assert_eq!(sent(EquipmentSlot::azalea_read(azalea::buf::Ctx::default(), &mut std::io::Cursor::new(&[id][..])).unwrap()), Some(iron));
        }
    }
    #[test]
    fn picks_the_strongest_weapon() {
        use ItemKind::*;
        let p = |k: ItemKind| power(&k);
        assert!((p(IronSword) - 9.6).abs() < 0.01 && p(DiamondSword) > p(IronSword), "{} {}", p(IronSword), p(DiamondSword));
        assert!(p(IronSword) >= GOOD && p(StoneSword) < GOOD && p(StoneSword) > p(StonePickaxe));
        // 耐打程度用遊戲的公式：護甲多的和血多的可以比。沒有護甲就是血量
        assert!((stands(0., 0., 20.) - 20.).abs() < 0.01 && stands(20., 8., 20.) > 50.);
        assert!(stands(9.2, 3., 69.5) > stands(18., 4., 35.5) && stands(9.2, 3., 69.5) < stands(18., 4., 45.));
        assert!(stands(0., 0., 1.) * SUIT > stands(30., 12., 200.) * warded(20), "再弱的整套也贏過散裝");
        assert!((real(88. * SUIT) - 88.).abs() < 0.01 && real(493.) == 493.);
        assert!((warded(20) - 5.).abs() < 0.01 && warded(99) == warded(20) && warded(0) == 1.);
        let plain: Body = [(0., vec![]), (0., vec![]), (20., vec![])];
        // 身上的加成編號被改掉也不能算兩次
        let chest = ItemStack::from(DiamondChestplate);
        let mut worn = plain.clone();
        worn[0].1 = adds(&chest, 0).into_iter().map(|mut m| { m.id = "server:changed".into(); m }).collect();
        worn[1].1 = adds(&chest, 1);
        assert!((suited(&worn, &[&chest], &[&chest]) - suited(&plain, &[], &[&chest])).abs() < 0.01);
        // 伺服器也會把加血直接算進底子，沒有列出加成
        let mut life = plain.clone();
        life[2] = (69.5, vec![]);
        let hat = ItemStack::from(CarrotOnAStick).with_component(AttributeModifiers { modifiers: vec![azalea::registry::item::components::AttributeModifiersEntry { kind: Attribute::MaxHealth, modifier: AttributeModifier { id: "a:b".into(), amount: 8.5, operation: AttributeModifierOperation::AddValue }, slot: EquipmentSlotGroup::Head, display: Default::default() }] });
        assert!((suited(&life, &[&hat], &[&hat]) - suited(&life, &[], &[])).abs() < 0.01);
        // 四件合成一筆也一樣
        let mut lump = worn.clone();
        lump[0].1[0].amount += 5.;
        lump[0].0 -= 5.;
        assert!((suited(&lump, &[&chest], &[&chest]) - suited(&plain, &[], &[&chest])).abs() < 0.01);
        let of = |all: [ItemKind; 4]| { let all = all.map(ItemStack::from); suited(&plain, &[], &all.iter().collect::<Vec<_>>()) };
        assert!(of([DiamondHelmet, DiamondChestplate, DiamondLeggings, DiamondBoots]) > of([DiamondHelmet, DiamondChestplate, IronLeggings, IronBoots]) && of([IronHelmet, IronChestplate, IronLeggings, IronBoots]) > 20.);
        // 只帶最強兩把。兩把都不是斧頭，才多留最好的那把斧頭砍樹
        assert_eq!(extra_arms(&[(1, 9.6, false), (2, 20., false), (3, 11.2, false), (4, 30., true), (5, 7.2, true)]), [3, 1, 5]);
        assert_eq!(extra_arms(&[(1, 9.6, false), (2, 20., false), (3, 11.2, false), (5, 7.2, true), (6, 6., true)]), [1, 6]);
        assert!(extra_arms(&[(1, 9.6, false), (2, 7.2, true)]).is_empty() && extra_arms(&[]).is_empty());
        // 護甲照實際的數字比，商店的皮帽不會換掉鐵帽
        assert_eq!((low(25.5, false), low(25.5, true), low(20., false)), (15, 22, 12));
        // 先劍再胸甲；沒木頭就先做胸甲；做過的不再做
        assert_eq!([pick(1, true, |_| false), pick(5, true, |_| false), pick(14, false, |_| false), pick(5, false, |_| false), pick(3, false, |_| false)], [None, Some(DiamondSword), Some(DiamondChestplate), Some(DiamondHelmet), None]);
        assert_eq!([pick(12, true, |k| k == DiamondSword), pick(7, true, |k| k == DiamondSword), pick(64, true, |_| true)], [Some(DiamondChestplate), Some(DiamondLeggings), None]);
        assert!(tough(&DiamondChestplate) > tough(&IronChestplate) && tough(&IronHelmet) > tough(&LeatherHelmet) && tough(&IronHelmet) > 0.);
        assert!(same_place(LeatherHelmet, IronHelmet) && !same_place(LeatherBoots, IronHelmet) && !same_place(DiamondSword, IronSword) && !same_place(Bucket, Shield));
        // 沒有武器時拿鎬，不會拿會畫領地的木鋤頭，也不會拿土
        for k in [BlockKind::WeepingVines, BlockKind::WeepingVinesPlant, BlockKind::TwistingVines, BlockKind::CrimsonFungus] { assert!(tangle(k.into()), "{k:?}"); }
        for k in [BlockKind::Air, BlockKind::Stone, BlockKind::Torch, BlockKind::Wheat, BlockKind::Water, BlockKind::NetherPortal, BlockKind::OakSapling] { assert!(!tangle(k.into()), "{k:?}"); }
        assert!(p(WoodenPickaxe) > 2.1 && p(WoodenHoe) <= 2.1 && p(Dirt) <= 2.1);
    }
    /// 身上是整套的時候，箱子裡的另一套要合起來比，一件一件比都會輸
    #[test]
    fn takes_a_whole_set_together() {
        use ItemKind::*;
        use azalea::registry::item::components::{AttributeModifiersEntry, CustomName, Lore};
        let piece = |k: ItemKind, name: &str, set: &str, hp: f64| ItemStack::from(k).with_component(CustomName { name: name.into() }).with_component(Lore { lines: vec!["【說明】".into(), set.into()] })
            .with_component(AttributeModifiers { modifiers: vec![AttributeModifiersEntry { kind: Attribute::MaxHealth, modifier: AttributeModifier { id: format!("a:{name}").as_str().into(), amount: hp, operation: AttributeModifierOperation::AddValue }, slot: EquipmentSlotGroup::Any, display: Default::default() }] });
        let kinds = [(IronHelmet, NetheriteHelmet), (IronChestplate, NetheriteChestplate), (IronLeggings, NetheriteLeggings), (IronBoots, NetheriteBoots)];
        let old: Vec<_> = kinds.iter().enumerate().map(|(n, k)| piece(k.1, &format!("新春{n}"), &format!("新春瑞獸套裝 {}／4", n + 1), 8.5)).collect();
        let new: Vec<_> = kinds.iter().enumerate().map(|(n, k)| piece(k.1, &format!("無極{n}"), "套裝名稱：無極星神鎧四件套（對應 Lv.91～100 終極世界王）", 12.)).collect();
        let body: Body = [(0., vec![]), (0., vec![]), (20., old.iter().flat_map(|i| adds(i, 2)).collect())];
        let can = |boxed: &[usize]| kinds.iter().enumerate().map(|(n, k)| (k.0, [Some(old[n].clone())].into_iter().chain(boxed.contains(&n).then(|| Some(new[n].clone()))).collect())).collect::<Vec<_>>();
        for n in 0..4 { assert!(mix(&body, &can(&[n]), &[]).2.is_empty(), "單獨一件不拆身上的整套"); }
        assert!(mix(&body, &can(&[0, 1, 2]), &[]).2.is_empty(), "差一件也不拆");
        let (now, good, change) = mix(&body, &can(&[0, 1, 2, 3]), &[]);
        assert!(good > now && change.iter().map(|c| c.1.clone()).collect::<Vec<_>>() == new, "{now} {good} {}", change.len());
        // 試過變差的不再換
        assert!(mix(&body, &can(&[0, 1, 2, 3]), &[new.iter().map(called).collect()]).2.is_empty());
        assert!(new.iter().all(armor) && !armor(&ItemStack::from(DiamondSword)) && !armor(&ItemStack::from(Shield)));
    }
    /// 舉盾牌的每一種情況：有地方退就不舉，退不了又還要等才舉，舉了就舉到要打
    #[test]
    fn shields_only_when_cornered() {
        for up in [false, true] { for room in [false, true] { for ground in [false, true] { for left in 0..30 {
            let g = guard(up, room, ground, left);
            assert!(!(room && g), "有地方退就不舉");
            assert!(room || !up || g, "還沒要打不放下");
            assert_eq!(!up && g, !up && !room && ground && left > RISE);
        } } } }
    }
    #[test]
    fn gear_costs_match_the_game() {
        for (iron, _, cost) in GEAR {
            let Some(RecipeData::CraftingShaped { pattern, .. }) = VANILLA_REGISTRY_CONTENTS.recipe.get(iron.into()) else { panic!("{iron:?}") };
            let n = pattern.pattern.iter().flat_map(|r| r.chars()).filter(|c| pattern.key.iter().any(|(k, i)| k.to_string() == c.to_string() && i.allowed.contains(ItemKind::IronIngot, &VANILLA_TAGS))).count();
            assert_eq!(n as u32, cost, "{iron:?}");
            let wood = pattern.pattern.iter().flat_map(|r| r.chars()).filter(|c| pattern.key.iter().any(|(k, i)| k.to_string() == c.to_string() && i.allowed.contains(ItemKind::OakPlanks, &VANILLA_TAGS))).count();
            assert_eq!(wood as u32, planks_for(iron), "{iron:?} 的木板");
        }
        for (what, cost) in GEMS {
            let Some(RecipeData::CraftingShaped { pattern, .. }) = VANILLA_REGISTRY_CONTENTS.recipe.get(what.into()) else { panic!("{what:?}") };
            let n = pattern.pattern.iter().flat_map(|r| r.chars()).filter(|c| pattern.key.iter().any(|(k, i)| k.to_string() == c.to_string() && i.allowed.contains(ItemKind::Diamond, &VANILLA_TAGS))).count();
            assert_eq!(n as u32, cost, "{what:?}");
        }
        let mut at: Vec<_> = GEAR.iter().filter_map(|g| worn_at(g.0)).collect();
        at.sort();
        assert_eq!(at, Player::ARMOR_SLOTS.chain([Player::OFFHAND_SLOT]).collect::<Vec<_>>());
    }

    /// 生熟要配對，燃料要夠煮完
    #[test]
    fn cooks_with_enough_fuel() {
        for (raw, done) in RAW {
            assert!(matches!(VANILLA_REGISTRY_CONTENTS.recipe.get(done.into()), Some(_)), "{done:?} 有配方");
            assert!(food().contains(raw, &VANILLA_TAGS) && food().contains(done, &VANILLA_TAGS));
            assert_eq!(done.to_str().replace("cooked_", ""), raw.to_str());
        }
        let mut w = World::blank();
        assert!(!has_fuel(&w, 1), "沒有燃料");
        // 炭跟煤一樣用；沒有才燒，木頭要夠燒也夠當燃料
        assert!(see::item(ItemKind::Charcoal) == Some(COAL) && Kinds::from(items::COALS).contains(ItemKind::Charcoal, &VANILLA_TAGS));
        for (logs, planks, coal, ok) in [(1, 9, 0, false), (2, 0, 0, false), (2, 2, 0, true), (4, 0, 0, true), (9, 9, 1, false)] {
            (w.inv[LOG], w.inv[PLANK], w.inv[COAL]) = (logs, planks, coal);
            assert_eq!(can_char(&w), ok, "原木 {logs} 木板 {planks} 煤 {coal}");
        }
        for n in 1..=BATCH {
            // 木頭一個煮 1.5 塊
            for item in [PLANK, LOG] {
                w.inv = [0; ITEMS];
                w.inv[item] = 9;
                let (_, much) = fuel(&w.inv, n).unwrap();
                assert!(much * 3 >= n * 2 && (much - 1) * 3 < n * 2, "煮 {n} 塊放 {much} 個");
            }
        }
    }

    /// 只丟垃圾，而且背包快滿才丟。鑽石、鐵錠、工具、種子、吃的都要留著
    #[test]
    fn throws_away_only_rubbish() {
        use ItemKind::*;
        // 真的發生過：36 格全滿，木板做不出來
        let mut bag = vec![(Andesite, 64), (Andesite, 22), (Granite, 60), (Diamond, 64), (IronIngot, 64), (WheatSeeds, 6), (Beef, 2), (IronSword, 1), (Bucket, 1), (StonePickaxe, 1), (OakLog, 3), (GrayConcrete, 1), (Dirt, 5)];
        bag.extend([(Cobblestone, 64); 4]);
        let junk = |bag: &[(ItemKind, i32)], named: bool| rubbish(&bag.iter().map(|&(k, n)| (k, n, named)).collect::<Vec<_>>(), &[]);
        assert_eq!(junk(&bag, false), [1, 2, 15, 16], "安山岩留一組鋪路");
        // 伺服器的特殊素材是用打火石、羽毛、腐肉當外觀，只看種類會丟掉
        assert_eq!((soak(2), soak(22), soak(500)), (18, 98, 240), "水裡挖黏土，浮著用石鏟自己算 22 tick，伺服器 112");
        assert!(junk(&bag, true).is_empty() && junk(&[(Feather, 3), (RottenFlesh, 2), (Sand, 1)], true).is_empty());
        assert_eq!(junk(&[(Feather, 3), (RottenFlesh, 2), (Sand, 1), (Feather, 64), (Feather, 5)], false), [1, 2, 4], "羽毛留一些做箭");
        bag.extend([(Air, 0); ROOM]);
        assert!(junk(&bag, false).is_empty(), "還有空位");
    }

    /// AI 只數原木、木板、石頭的總數，所以算進去的每一種，配方都要真的收
    #[test]
    fn recipes_take_everything_the_ai_counts() {
        use ItemKind::*;
        let takes = |what: ItemKind, k: ItemKind| match VANILLA_REGISTRY_CONTENTS.recipe.get(what.into()) {
            Some(RecipeData::CraftingShaped { pattern, .. }) => pattern.key.values().any(|i| i.allowed.contains(k, &VANILLA_TAGS)),
            Some(RecipeData::CraftingShapeless { ingredients, .. }) => ingredients.iter().all(|i| i.allowed.contains(k, &VANILLA_TAGS)),
            _ => false,
        };
        let mut n = [0; ITEMS];
        for k in (0..=ItemKind::MAX_ID).map(|i| ItemKind::try_from(i).unwrap()) {
            let Some(item) = see::item(k) else { continue };
            n[item] += 1;
            assert!(match item {
                LOG => (&VANILLA_TAGS[items::PLANKS]).into_iter().any(|p| takes(p, k)),
                PLANK => [Stick, CraftingTable, WoodenPickaxe].iter().all(|&w| takes(w, k)),
                STICK => [WoodenPickaxe, StonePickaxe, IronPickaxe].iter().all(|&w| takes(w, k)),
                COBBLE => [StonePickaxe, Furnace].iter().all(|&w| takes(w, k)),
                INGOT => takes(IronPickaxe, k),
                _ => true,
            }, "{k:?}");
        }
        assert!(n.iter().all(|&n| n > 0) && n[LOG] > 30 && n[PLANK] > 10 && n[COBBLE] >= 3, "{n:?}");
    }

    /// 在模擬器裡照 steer 說的按，過一 tick
    fn tick(sim: &mut Simulation, (yaw, jump): (Option<f32>, bool)) {
        let mut me = sim.app.world_mut().entity_mut(sim.entity);
        if let Some(yaw) = yaw { me.insert(LookDirection::new(yaw, 0.)); }
        me.get_mut::<ClientMovementState>().unwrap().move_direction = if yaw.is_some() { WalkDirection::Forward } else { WalkDirection::None };
        **me.get_mut::<Jumping>().unwrap() = jump;
        sim.tick();
    }

    /// 追東西的時候，身體一點都不能碰到不能走的格子（可能是岩漿）；走得到的就要走到
    #[test]
    fn chasing_never_touches_forbidden_cells() {
        use BlockKind::*;
        // 只有中間 5×4 能走：最西邊低一格，最東邊高一格
        let ok = |c: BlockPos| (6..=10).contains(&c.x) && (6..=9).contains(&c.z);
        let feet = |x: i32| match x { 6 => 69, 10 => 71, _ => 70 };
        let world = flat(&(-2..=1).flat_map(|z| [(-2, -1, z, Air), (-2, -2, z, Stone), (2, 0, z, Stone)]).collect::<Vec<_>>());
        for i in 0..16 {
            let a = i as f64 / 16. * std::f64::consts::TAU;
            for far in [1.2, 6.] {
                for start in [Vec3::new(8.5, 70., 8.5), Vec3::new(6.35, 69., 6.35), Vec3::new(9.2, 70., 9.6), Vec3::new(10.5, 71., 7.5)] {
                    let to = start + Vec3::new(a.cos() * far, 0., a.sin() * far);
                    let mut sim = Simulation::new(world.1.clone(), SimulatedPlayerBundle::new(start));
                    for _ in 0..5 { sim.tick(); }
                    for _ in 0..50 {
                        let (at, body) = (sim.position(), sim.component::<Physics>().clone());
                        let me = see::block_at(at);
                        let next = closer(me, to, |c| Some(feet(c.x) - me.y - 1).filter(|y| ok(c) && (-2..=0).contains(y)));
                        tick(&mut sim, steer(at, body.velocity, body.on_ground(), next.center_bottom()).unwrap_or_default());
                        for (x, z) in [(-0.3, -0.3), (-0.3, 0.3), (0.3, -0.3), (0.3, 0.3)] {
                            let c = see::block_at(sim.position() + Vec3::new(x, 0., z));
                            assert!(ok(c), "從 {start:?} 往 {to:?}：碰到 {c:?}");
                        }
                    }
                    // 站到同一格就撿得到，撿東西的範圍是 1 格多
                    let left = (to - sim.position()).horizontal_distance();
                    assert!(!ok(see::block_at(to)) || left < 0.8, "從 {start:?} 往 {to:?}：還差 {left}");
                }
            }
        }
    }

    /// 用 Azalea 的物理引擎真的走一次：四個方向、平走、上一格、下一格，從格子裡各種偏的位置出發
    #[test]
    fn stops_in_the_middle_of_the_next_cell() {
        let from = BlockPos::new(8, 70, 8);
        for (dir, (dx, dz)) in DIRS.into_iter().enumerate() {
            // 兩邊有牆的話，站歪了要能自己滑進去
            for (up, walls) in [(-1, false), (0, false), (1, false), (-1, true), (0, true), (1, true)] {
                let to = from + BlockPos::new(dx, up, dz);
                // 腳下和目的地各一根柱子，再過去是懸崖：衝過頭就會掉下去
                let (mut near, mut chunks) = (PartialChunkStorage::default(), ChunkStorage::default());
                near.set(&ChunkPos::new(0, 0), Some(Chunk::default()), &mut chunks);
                for p in [from, to] { chunks.set_block_state(p.down(1), BlockKind::Stone.into()); }
                if walls { for y in 0..3 { for side in [-1, 1] { chunks.set_block_state(to + BlockPos::new(dz * side, y, dx * side), BlockKind::Stone.into()); } } }
                for (ox, oz) in [(0., 0.), (0.25, 0.25), (-0.25, 0.25), (0.25, -0.25), (-0.25, -0.25)] {
                    // 前面高一格的話會擋住身體，最多只能靠過去 0.2
                    let ahead = ox * dx as f64 + oz * dz as f64;
                    let back = if up == 1 { (ahead - 0.19).max(0.) } else { 0. };
                    let start = from.center_bottom() + Vec3::new(ox - back * dx as f64, 0., oz - back * dz as f64);
                    let mut sim = Simulation::new(chunks.clone(), SimulatedPlayerBundle::new(start));
                    for _ in 0..5 { sim.tick(); } // 等它落地
                    let mut t = 0;
                    loop {
                        let (at, body) = (sim.position(), sim.component::<Physics>());
                        let Some(keys) = steer(at, body.velocity, body.on_ground(), to.center_bottom()) else { break };
                        tick(&mut sim, keys);
                        t += 1;
                        // 身體半寬 0.3，過了正中央再多 0.2 就會碰到再過去那格，那裡可能是岩漿
                        let past = sim.position() - to.center_bottom();
                        assert!(past.x * dx as f64 + past.z * dz as f64 <= 0.15, "方向 {dir} 高低 {up} 牆 {walls} 從 {ox} {oz}：衝過頭 {past:?}");
                        assert!(t < 60 && sim.position().y > 68., "方向 {dir} 高低 {up} 牆 {walls} 從 {ox} {oz}：{t} tick 後在 {:?}", sim.position());
                    }
                    let off = sim.position() - to.center_bottom();
                    assert!(off.x.abs() < 0.15 && off.z.abs() < 0.15 && off.y.abs() < 0.01, "方向 {dir} 高低 {up} 牆 {walls} 從 {ox} {oz}：停在偏 {off:?}");
                }
            }
        }
    }

    /// 裝備和藥水會讓她走得比較快，一樣要停得下來，在空地上和門框裡都要
    #[test]
    fn stops_at_any_speed() {
        use azalea::entity::attributes::{AttributeInstance, Attributes};
        let me = BlockPos::new(8, 70, 8);
        // 站歪一點開始，回傳幾 tick 停好、停在偏多少。guess 是她以為自己走多快
        let settle = |pace: f64, guess: f64, (ox, oz): (f64, f64), door: bool| {
            let world = flat(&[]);
            if door { for y in 0..2 { for z in [-1, 1] { world.1.set_block_state(me + BlockPos::new(0, y, z), BlockKind::Stone.into()); } } }
            let mut sim = Simulation::new(world.1.clone(), SimulatedPlayerBundle::new(me.center_bottom() + Vec3::new(ox, 0., oz)));
            sim.app.world_mut().entity_mut(sim.entity).get_mut::<Attributes>().unwrap().movement_speed = AttributeInstance::new(pace);
            for _ in 0..5 { sim.tick(); }
            for t in 0..60 {
                let body = sim.component::<Physics>();
                let Some(keys) = steer_at(sim.position(), body.velocity, body.on_ground(), me.center_bottom(), guess) else { let d = sim.position() - me.center_bottom(); return Some((t, d.x.hypot(d.z))); };
                tick(&mut sim, keys);
            }
            None
        };
        let spots: Vec<(f64, f64)> = (-4..=4).flat_map(|x| (-3..=3).map(move |z| (x as f64 * 0.05, z as f64 * 0.05))).collect();
        for pace in [0.1, 0.105, 0.11, 0.12, 0.13, 0.14, 0.17, 0.2] { for door in [false, true] { for &s in &spots {
            let got = settle(pace, pace, s, door);
            assert!(got.is_some_and(|(t, off)| t <= 40 && off < 0.13), "速度 {pace} 門框 {door} 從 {s:?}：{got:?}");
        } } }
        assert!(spots.iter().any(|&s| settle(0.105, 0.1, s, false).is_none()), "不知道自己變快，就會一直來回抖");
    }

    /// 落葉和草擋住腳下的土：點得到土，不然就要找得到是哪一格擋著
    #[test]
    fn finds_the_litter_in_the_way() {
        use BlockKind::*;
        let (eye, floor) = (Vec3::new(8.5, 71.62, 8.5), BlockPos::new(8, 69, 8));
        for k in [LeafLitter, ShortGrass, Fern, TallGrass, DeadBush, Poppy] {
            let world = flat(&[(0, 0, 0, k)]);
            assert!(sight(&world.1, eye, 4.5, floor, false).is_some() || veil(&world.1, eye, floor) == Some(floor.up(1)), "{k:?}");
        }
        for k in [Air, Water] { assert_eq!(veil(&flat(&[(0, 0, 0, k)]).1, eye, floor), None, "{k:?}"); }
        // 落葉有 1 到 4 片，朝向也不同
        let mut blocked = 0;
        for s in (0..=BlockState::MAX_ID).filter_map(|id| BlockState::try_from(id).ok()).filter(|&s| BlockKind::from(s) == LeafLitter) {
            let world = flat(&[]);
            world.1.set_block_state(floor.up(1), s);
            // 只有一小片的也要點得到，站在中間偏一點點也一樣
            for (x, z) in [(0., 0.), (0.11, 0.), (-0.11, 0.), (0., 0.11), (0., -0.11), (1., 0.), (1., 1.), (-2., 1.)] { assert!(sight(&world.1, eye + Vec3::new(x, 0., z), 4.5, floor.up(1), false).is_some(), "偏 {x} {z} 點不到 {s:?}"); }
            if sight(&world.1, eye, 4.5, floor, false).is_some() { continue; }
            blocked += 1;
            assert_eq!(veil(&world.1, eye, floor), Some(floor.up(1)), "{s:?}");
        }
        assert!(blocked > 0, "真伺服器上有些落葉會整個擋住準心");
        // 真的發生過：站在幾格外斜著看，地上一路都是落葉，一直說看不到那個方塊
        for far in 1..=3 {
            let (eye, world) = (Vec3::new(8.5 + far as f64, 71.62, 8.5), flat(&(0..=3).map(|x| (x, 0, 0, LeafLitter)).collect::<Vec<_>>()));
            let mut n = 0;
            while sight(&world.1, eye, 4.5, floor, false).is_none() {
                let p = veil(&world.1, eye, floor).unwrap_or_else(|| panic!("{far} 格外找不到擋住的"));
                world.1.set_block_state(p, Air.into());
                n += 1;
            }
            assert!(n <= VEILS, "{far} 格外要清 {n} 格");
        }
    }

    /// 連走 5 格不停：每格不到 6 tick；想好下一步之前多走了幾 tick，也停得回原來那格，不會走出再過去兩格
    #[test]
    fn walks_without_stopping() {
        for (dir, (dx, dz)) in DIRS.into_iter().enumerate() {
            for late in 0..=3 {
                let world = flat(&[]);
                let mut me = BlockPos::new(8 - dx * 4, 70, 8 - dz * 4);
                let mut sim = Simulation::new(world.1.clone(), SimulatedPlayerBundle::new(me.center_bottom()));
                for _ in 0..5 { sim.tick(); }
                let mut t = 0;
                for _ in 0..5 {
                    me += BlockPos::new(dx, 0, dz);
                    while let Some(keys) = cruise(sim.position(), sim.component::<Physics>().velocity, me, dir) { tick(&mut sim, keys); t += 1; assert!(t < 40); }
                }
                assert!(t < 30, "5 格走了 {t} tick");
                for _ in 0..late { sim.tick(); } // 前進鍵還按著
                let far = |sim: &Simulation| { let p = sim.position() - me.center_bottom(); p.x * dx as f64 + p.z * dz as f64 };
                for n in 0.. {
                    assert!(n < 60 && far(&sim) < 1.7, "多走 {late} tick：停在 {}", far(&sim));
                    let Some(keys) = steer(sim.position(), sim.component::<Physics>().velocity, sim.component::<Physics>().on_ground(), me.center_bottom()) else { break };
                    tick(&mut sim, keys);
                }
                assert!(far(&sim).abs() < 0.15);
            }
        }
    }

    /// 隨便走 300 條有轉彎、上下坡的路：不能踩出路線（旁邊可能是岩漿），也不能一格一停
    #[test]
    fn flows_along_a_path() {
        let mut rng = mc_self_learn::rng::Rng::new(7);
        let paths: Vec<Vec<BlockPos>> = (0..300).map(|_| {
            let (mut path, mut p) = (vec![BlockPos::new(8, 70, 8)], BlockPos::new(8, 70, 8));
            let mut d = rng.below(4);
            for _ in 0..12 {
                if rng.below(3) == 0 { d = rng.below(4); }
                let q = p + BlockPos::new(DIRS[d].0, [0, 0, 0, 1, -1][rng.below(5)], DIRS[d].1);
                // 不靠近走過的路，也不出地圖
                let near = path[..path.len() - 1].iter().any(|o| (o.x - q.x).abs() + (o.z - q.z).abs() <= 1);
                if near || !(1..15).contains(&q.x) || !(1..15).contains(&q.z) || (q.x, q.z) == (p.x, p.z) || path.iter().any(|o| (o.x, o.z) == (q.x, q.z)) { continue; }
                path.push(q);
                p = q;
            }
            path
        }).collect();
        let took = share(300, |n| {
            // 每格一根柱子，旁邊都是深坑，踩出去就會掉下去
            let (mut put, path) = (vec![], &paths[n]);
            for x in 0..16 { for z in 0..16 { put.push((x - 8, -1, z - 8, BlockKind::Air)); } }
            for c in path { for y in 1..=3 { put.push((c.x - 8, c.y - 70 - y, c.z - 8, BlockKind::Stone)); } }
            let world = flat(&put);
            let run = |smooth: bool, sprint: bool| {
                let mut sim = Simulation::new(world.1.clone(), SimulatedPlayerBundle::new(path[0].center_bottom()));
                tick(&mut sim, (None, false));
                let mut t = 0;
                for i in 1..path.len() {
                    let (d, on) = (path[i] - path[i - 1], path.get(i + 1).map(|&q| q - path[i]));
                    let on = on.filter(|o| (o.x, o.z) == (d.x, d.z)).map(|o| (o.x, o.z));
                    loop {
                        let (at, body) = (sim.position(), sim.component::<Physics>());
                        let keys = if smooth { flow(at, body.velocity, body.on_ground(), path[i], on) } else { steer(at, body.velocity, body.on_ground(), path[i].center_bottom()) };
                        let Some(keys) = keys else { break };
                        assert!((path[i].center_bottom() - at).horizontal_distance() <= 1.7 && (-2.6..=1.5).contains(&(path[i].y as f64 - at.y)), "第 {n} 條第 {i} 格 {at:?} 要去 {:?}", path[i]);
                        // 跟 glide 送的一樣：walk 會取消衝刺
                        let entity = sim.entity;
                        if sprint && !keys.1 && level(path[i - 1], &path[i..]) { sim.app.world_mut().write_message(StartSprintEvent { entity, direction: SprintDirection::Forward }); }
                        else { sim.app.world_mut().write_message(StartWalkEvent { entity, direction: if keys.0.is_some() { WalkDirection::Forward } else { WalkDirection::None } }); }
                        tick(&mut sim, keys);
                        t += 1;
                        let c = see::block_at(sim.position());
                        assert!(path.iter().any(|p| (p.x, p.z) == (c.x, c.z)), "第 {n} 條踩出路線 {c:?}");
                        assert!(t < 600, "第 {n} 條卡住 {at:?}");
                    }
                }
                assert_eq!(see::block_at(sim.position()), path[path.len() - 1], "第 {n} 條");
                t
            };
            [run(false, false), run(true, false), run(true, true)]
        });
        let [slow, fast, dash] = [0, 1, 2].map(|k| took.iter().map(|t| t[k]).sum::<i32>());
        println!("一格一停 {slow} tick，連著走 {fast} tick，衝刺 {dash} tick");
        assert!(fast * 10 < slow * 7 && dash < fast, "{slow} {fast} {dash}");
    }

    /// 用 Azalea 的物理引擎跳砍：每一下都要在往下掉的時候打，而且不能比站著打慢太多
    #[test]
    fn mace_from_above() {
        assert_eq!((smash(6., 1.), smash(6., 3.), smash(6., 8.), smash(6., 10.)), (6., 18., 28., 30.));
        assert!(heavy(true, 1, true, 40., true, 3));
        assert!(!heavy(true, 1, true, 20., true, 9), "普通殭屍用劍比較快");
        assert!(!heavy(true, 2, true, 40., true, 9) && !heavy(true, 1, false, 40., true, 9) && !heavy(true, 1, true, 40., false, 9) && !heavy(true, 1, true, 40., true, 2) && !heavy(false, 1, true, 40., true, 9));
        // 從 3 格高走下來：照遊戲的物理，一定有一刻揮得到，而且已經掉超過 1.5 格
        let (mut y, mut v, mut when) = (3.0f64, 0., None);
        while y > 0. && when.is_none() { v = (v - 0.08) * 0.98; y += v; if swing(3. - y, (0.9f64 * 0.9 + (y + 1.62 - 1.).powi(2)).sqrt(), y - 1.8) { when = Some(3. - y); } }
        assert!(when.is_some_and(|f| f >= 1.5 && f < 2.9), "{when:?}");
    }
    #[test]
    fn jumps_to_crit() {
        // 劍、斧、重錘的冷卻
        for cool in [11, 13, 20, 25, 34] { for low in [false, true] {
            let world = flat(&if low { vec![(0, 2, 0, BlockKind::Stone)] } else { vec![] });
            let mut sim = Simulation::new(world.1.clone(), SimulatedPlayerBundle::new(BlockPos::new(8, 70, 8).center_bottom()));
            for _ in 0..5 { sim.tick(); }
            let (mut left, mut leapt, mut hits, mut crits) = (0, false, 0, 0);
            for _ in 0..600 {
                let body = sim.component::<Physics>();
                let (ground, fall) = (body.on_ground(), body.velocity.y < 0. && body.fall_distance > 0.);
                let next = beat(left, ground, fall, !leapt && !low);
                if next == Beat::Hit { hits += 1; crits += !ground as i32; (left, leapt) = (cool, false); }
                if next == Beat::Jump { leapt = true; }
                tick(&mut sim, (None, next == Beat::Jump));
                left = left.saturating_sub(1);
            }
            println!("冷卻 {cool}，頭頂{}：600 tick 打 {hits} 下，跳砍 {crits} 下", if low { "有擋" } else { "沒擋" });
            if low { assert_eq!(crits, 0); assert!(hits >= 600 / (cool as i32 + 1)); }
            else { assert_eq!(crits, hits, "每一下都該是跳砍"); assert!(hits as f32 * 1.5 > 600. / cool as f32 * 1.2, "跳砍反而比較虧"); }
        } }
    }

    /// 用 Azalea 的物理引擎下水、游 4 格、爬上岸：頭不會泡進水裡，深水淺水都可以
    #[test]
    fn swims_across() {
        for (dx, dz) in DIRS { for deep in 1..=4 {
            let mut put = vec![];
            for n in -1..=2 { for side in -2..=2 { for y in -deep..0 {
                put.push((dx * n + dz * side, y, dz * n + dx * side, BlockKind::Water));
            } } }
            for n in -1..=2 { for side in -2..=2 { put.push((dx * n + dz * side, -deep - 1, dz * n + dx * side, BlockKind::Stone)); } }
            for n in [-4, -3, -2, 3, 4] { for side in -2..=2 { for y in -deep..0 { put.push((dx * n + dz * side, y, dz * n + dx * side, BlockKind::Stone)); } } }
            let world = flat(&put);
            let cell = |n: i32, y: i32| BlockPos::new(8 + dx * n, 70 + y, 8 + dz * n);
            let mut sim = Simulation::new(world.1.clone(), SimulatedPlayerBundle::new(cell(-2, 0).center_bottom()));
            for _ in 0..5 { sim.tick(); }
            let mut all = 0;
            for n in -1..=3 {
                let to = if n == 3 { cell(3, 0) } else { crate::go::surface(|p| world.1.get_block_state(p), cell(n, 0)).expect("可以游") };
                let mut t = 0;
                loop {
                    let (at, body) = (sim.position(), sim.component::<Physics>());
                    let Some(keys) = crate::go::stroke(at, body.is_in_water(), body.on_ground(), to, n == 3) else { break };
                    tick(&mut sim, keys);
                    t += 1;
                    assert!(t < 80, "{deep} 格深，第 {n} 格停在 {:?}", sim.position());
                    assert!(sim.position().y + 1.62 > 70., "{deep} 格深，頭泡進水裡");
                }
                all += t;
            }
            assert!(all < 160, "游過去花了 {all} tick");
        } }
    }

    /// 用 Azalea 的物理引擎墊高和往下挖：跳起來放一塊，要剛好站在上面；挖掉腳下，要剛好低一格
    #[test]
    fn pillar_up_and_drop_down() {
        let at = BlockPos::new(8, 70, 8);
        let (_keep, chunks) = flat(&[(0, -2, 0, BlockKind::Stone)]);
        // 四面都是牆，跟在洞裡一樣
        for (x, z) in DIRS { for y in 0..4 { chunks.set_block_state(at + BlockPos::new(x, y, z), BlockKind::Stone.into()); } }
        let land = |sim: &mut Simulation| { for t in 0..40 { tick(sim, (None, false)); if t > 2 && sim.component::<Physics>().on_ground() { return; } } panic!("沒落地"); };
        let mut sim = Simulation::new(chunks.clone(), SimulatedPlayerBundle::new(at.center_bottom()));
        land(&mut sim);
        let mut t = 0;
        while !clear(sim.position().y, at.y) { tick(&mut sim, (None, true)); t += 1; assert!(t < 12, "跳不到放得下的高度"); }
        chunks.set_block_state(at, BlockKind::Cobblestone.into());
        land(&mut sim);
        assert_eq!(see::block_at(sim.position()), at.up(1));
        for y in [0, -1] { chunks.set_block_state(at.up(y), BlockState::AIR); }
        land(&mut sim);
        assert_eq!(see::block_at(sim.position()), at.down(1));
    }

    /// 真的發生過：怪物站在洞口，量到中心超過 3 格，就以為打不到
    #[test]
    fn measures_to_the_edge_of_the_foe() {
        let eye = Vec3 { x: 0.5, y: 26.62, z: 0.5 };
        let feet = Vec3 { x: 2.5, y: 28., z: 0.5 };
        assert!(eye.distance_to(feet.up(0.975)) > 3., "中心太遠");
        assert!(eye.distance_to(mark(eye, feet, 0.6, 1.95)) < 3., "邊緣打得到");
    }

    /// 真的發生過：怪物卡在要封的那一格，試了 5 次都放不下去，被打死
    #[test]
    fn knows_when_a_foe_blocks_the_hole() {
        let (cell, foe) = (BlockPos::new(0, 27, 0), |x: f64, y: f64| fills(BlockPos::new(0, 27, 0), Vec3 { x, y, z: 0.5 }, 0.6, 1.95));
        assert_eq!(cell.y, 27);
        assert!(foe(0.5, 27.) && foe(0.5, 26.) && foe(1.2, 27.));
        assert!(!foe(0.5, 28.) && !foe(1.4, 27.) && !foe(0.5, 25.));
    }

    /// 真的發生過：在橫的洞裡只封頭頂，兩旁是空的，被精英怪打死。平地、隧道、大洞穴裡四面都要圍得起來
    #[test]
    fn walls_itself_in() {
        let me = BlockPos::new(8, 70, 8);
        let rock = |open: &[(i32, i32, i32)]| {
            let mut put = vec![];
            for x in -3..=3 { for z in -3..=3 { for y in -1..=4 { if !open.contains(&(x, y, z)) { put.push((x, y, z, BlockKind::Stone)); } } } }
            put
        };
        let tunnel: Vec<_> = (-3..=3).flat_map(|x| [(x, 0, 0), (x, 1, 0)]).collect();
        let cross: Vec<_> = tunnel.iter().copied().chain((-3..=3).flat_map(|z| [(0, 0, z), (0, 1, z)])).collect();
        for (name, put, most) in [("平地", vec![], 8), ("隧道", rock(&tunnel), 4), ("十字路口", rock(&cross), 8)] {
            for first in 0..4 {
                let world = flat(&put);
                let mut n = 0;
                for at in sides(me, first) {
                    if !world.1.get_block_state(at).unwrap().is_collision_shape_empty() { continue; }
                    let Some((wall, _)) = grip(&world.1, Vec3::new(8.5, 71.62, 8.5), 4.5, at) else { assert_eq!((name, at), ("平地", me.up(2)), "堵不住"); continue };
                    assert!(!world.1.get_block_state(wall).unwrap().is_collision_shape_empty());
                    world.1.set_block_state(at, BlockKind::Cobblestone.into());
                    n += 1;
                }
                assert_eq!(n, most, "{name}");
            }
        }
    }

    /// 真的發生過：往上墊的時候礫石掉下來埋住頭，一直等著跳高，悶死了
    #[test]
    fn knows_when_its_head_is_buried() {
        use BlockKind::*;
        for k in [Gravel, Sand, Stone, Dirt] { assert!(chokes(k.into()), "{k:?}"); }
        for k in [Air, Torch, Water, OakSlab, ShortGrass] { assert!(!chokes(k.into()), "{k:?}"); }
        assert_eq!(head(Vec3 { x: -500.5, y: -15.38, z: -54.5 }), BlockPos::new(-501, -16, -55));
    }

    #[test]
    fn poison_is_not_a_hit() { assert!(!struck(14.8, 13.8) && !struck(10., 12.) && struck(20., 14.8)); }

    #[test]
    fn stands_and_fights_when_strong() {
        assert!(stand(DOWN, true, false, true) && stand(UP, true, false, false) && stand(0, true, false, false), "有劍又有血就打");
        assert!(!stand(DOWN, false, false, true), "血少，牠在上面，就往下挖");
        assert!(stand(DOWN, false, false, false), "血少但牠在旁邊，挖了也躲不掉");
        assert!(!stand(0, true, true, false) && !stand(UP, false, false, false) && !stand(CAP, true, false, true));
        assert!(stand(4, false, true, false));
    }
}
