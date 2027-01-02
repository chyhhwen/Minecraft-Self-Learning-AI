//! 料理：伺服器自己的菜，吃了有效果。只學用得到的四道，材料齊了就在家裡的工作台做，
//! 打硬的和燒起來的時候由 potion.rs 拿來吃，挖石頭以前吃加速的。缺的肉和牛奶在 forage.rs 順路找。
//! 四道的成品都是南瓜派，只有名字不一樣，所以用名字認
use crate::{act::{self, Try}, boxes, build, manor, menu, mood, stock::{self, Pile, Recipe}};
use azalea::{entity::ActiveEffects, prelude::*, registry::{builtin::{EntityKind, ItemKind, MobEffect}, item::ItemStack}};
use std::sync::Mutex;

/// 名字、身上最多留幾個、怎麼排、吃了有什麼效果
pub struct Dish { pub name: &'static str, want: i32, recipe: Recipe, pub gives: &'static [MobEffect] }
/// 排在前面的先分材料
pub const DISHES: [Dish; 4] = [
    Dish { name: "赤焰麻婆豆腐", want: 2, recipe: ("pumpkin_pie", 1, "NBN/ M / O ", &[('N', "nether_wart"), ('B', "beef"), ('M', "milk_bucket"), ('O', "bowl")]), gives: &[MobEffect::Strength, MobEffect::FireResistance] },
    Dish { name: "大漠羊肉串", want: 3, recipe: ("pumpkin_pie", 1, " M /CMS/ T ", &[('M', "mutton"), ('C', "charcoal"), ('S', "wheat_seeds"), ('T', "stick")]), gives: &[MobEffect::FireResistance, MobEffect::Strength] },
    Dish { name: "黃金蘇格蘭蛋", want: 3, recipe: ("pumpkin_pie", 1, " W /PEP/ W ", &[('W', "wheat"), ('P', "porkchop"), ('E', "egg")]), gives: &[MobEffect::SlowFalling, MobEffect::Resistance] },
    Dish { name: "礦工康瓦爾餡餅", want: 4, recipe: ("pumpkin_pie", 1, " W /BPC/ W ", &[('W', "wheat"), ('B', "beef"), ('P', "potato"), ('C', "carrot")]), gives: &[MobEffect::Haste] },
];
/// 這幾樣要出門找動物拿
pub const GAME: [(&str, EntityKind); 4] = [("beef", EntityKind::Cow), ("porkchop", EntityKind::Pig), ("mutton", EntityKind::Sheep), ("milk_bucket", EntityKind::Cow)];
/// 做料理要先空幾格放材料
const ROOM: usize = 7;
/// 還要做的料理一共要用幾塊肉，煮肉的時候先留著
static SAVE: Mutex<Pile> = Mutex::new(Pile::new());
/// 吃不下去或吃了沒效果的，記幾次。兩次以後這一場就不再吃，打架的時候吃一個要一秒半
static DUD: Mutex<Vec<(&str, u32)>> = Mutex::new(vec![]);
const DUDS: u32 = 2;

fn of(p: &Pile, k: &str) -> i32 { p.get(k).copied().unwrap_or(0) }
fn is_game(k: &str) -> bool { GAME.iter().any(|g| g.0 == k) }
/// 做 t 個要多少材料
fn cost(d: &Dish, t: i32) -> Pile { d.recipe.3.iter().map(|&(c, k)| (k.to_string(), d.recipe.2.chars().filter(|&x| x == c).count() as i32 * t)).collect() }
/// 這個東西是哪一道料理
pub fn dish(i: &ItemStack) -> Option<&'static Dish> {
    if i.kind() != ItemKind::PumpkinPie { return None; }
    let name = menu::title(i)?;
    DISHES.iter().find(|d| d.name == name.trim())
}
/// 身上加箱子裡的。料理照名字算；炭和煤分開，羊肉串只能用炭
pub fn larder(bot: &Client, stored: &Pile) -> azalea::Result<Pile> {
    let (menu, mut all) = (bot.menu()?, stored.clone());
    for i in menu.player_slots_range().filter_map(|n| menu.slot(n)).filter(|i| i.is_present()) { *all.entry(menu::title(i).unwrap_or_else(|| boxes::name(i.kind()))).or_default() += i.count(); }
    Ok(all)
}
/// 最多做得出幾個：不超過 most，而且 ok 說要看的材料都夠
fn most(d: &Dish, have: &Pile, most: i32, ok: impl Fn(&str) -> bool) -> i32 {
    (1..=most).rev().find(|&t| { let need: Pile = cost(d, t).into_iter().filter(|a| ok(&a.0)).collect(); stock::plan(&need, have).lack.is_empty() }).unwrap_or(0)
}
/// 從 left 扣掉
fn spend(left: &mut Pile, used: &Pile) { for (k, n) in used { if let Some(a) = left.get_mut(k) { *a = (*a - n).max(0); } } }
/// 現在做得出哪幾道、各幾個
fn cookable(have: &Pile) -> Vec<(&'static Dish, i32)> {
    let mut left = have.clone();
    DISHES.iter().filter_map(|d| { let t = most(d, &left, d.want - of(have, d.name), |_| true); spend(&mut left, &cost(d, t)); (t > 0).then_some((d, t)) }).collect()
}
/// 別的材料都有，只差動物身上的：一共要幾個。別的也沒有的不算，殺了也做不出來
fn keeps(have: &Pile) -> Pile {
    let (mut left, mut all) = (have.clone(), Pile::new());
    for d in &DISHES {
        // 沒有桶子就裝不了牛奶
        if d.recipe.3.iter().any(|a| a.1 == "milk_bucket") && of(have, "milk_bucket") + of(have, "bucket") == 0 { continue; }
        let used = cost(d, most(d, &left, d.want - of(have, d.name), |k| !is_game(k)));
        for (k, n) in &used { if *n > 0 && is_game(k) { *all.entry(k.clone()).or_default() += n; } }
        spend(&mut left, &used.into_iter().filter(|a| !is_game(&a.0)).collect());
    }
    all
}
/// 還缺幾個動物身上的
pub fn short(have: &Pile) -> Pile { keeps(have).into_iter().map(|(k, n)| { let n = n - of(have, &k); (k, n) }).filter(|a| a.1 > 0).collect() }
/// 記下要留幾塊肉，回傳還缺的
pub fn note(have: &Pile) -> Pile { *SAVE.lock().unwrap() = keeps(have); short(have) }
/// 這種生肉要留幾塊做料理
pub fn saved(k: ItemKind) -> i32 { of(&SAVE.lock().unwrap(), &boxes::name(k)) }
/// 缺的東西裡有沒有要找動物的。皮革是做書櫃的，使用者 2027-01-02 說要她自己做，所以也為了皮革去打野外的牛
pub fn game(lack: &Pile) -> bool { of(lack, "leather") > 0 || GAME.iter().any(|g| of(lack, g.0) > 0) }
/// 看得到的動物裡，哪幾隻可以用、是不是擠奶。home 是在家附近：同一種留兩隻給柵欄養，三隻以上才打
pub fn prey(all: &[(EntityKind, bool)], short: &Pile, bucket: bool) -> Vec<(usize, bool)> {
    all.iter().enumerate().filter_map(|(i, &(k, home))| {
        if k == EntityKind::Cow && bucket && of(short, "milk_bucket") > 0 { return Some((i, true)); }
        let meat = k == EntityKind::Cow && of(short, "leather") > 0 || GAME.iter().any(|g| g.1 == k && g.0 != "milk_bucket" && of(short, g.0) > 0);
        (meat && (!home || all.iter().filter(|a| a.0 == k).count() > 2)).then_some((i, false))
    }).collect()
}

/// 在家把材料齊了的都做好
pub async fn cook(bot: &Client) -> Try {
    for (d, n) in cookable(&larder(bot, &boxes::all())?) {
        if act::room(bot)? < ROOM { return Err(format!("背包要空 {ROOM} 格").into()); }
        mood::topic("做料理", n as usize);
        if let Err(e) = make(bot, d, n).await { println!("        {}沒做成：{e}", d.name); }
    }
    note(&larder(bot, &boxes::all())?);
    Ok(())
}
async fn make(bot: &Client, d: &'static Dish, n: i32) -> Try {
    let mut need = cost(d, n);
    // 箱子的紀錄把炭也當成煤，所以炭要自己拿
    if let Some(c) = need.remove("charcoal") && act::count(bot, &vec![ItemKind::Charcoal].into())? < c { boxes::some(bot, &build::boxes(bot)?.unwrap_or_default(), "charcoal", 1).await?; }
    manor::craft(bot, &need).await?;
    manor::bench(bot).await?;
    let held = || -> azalea::Result<i32> { let m = bot.menu()?; Ok(m.player_slots_range().filter_map(|i| m.slot(i)).filter(|i| dish(i).is_some_and(|a| a.name == d.name)).map(|i| i.count()).sum()) };
    let (want, mut miss) = (held()? + n, 0);
    // 牛奶一格只能放一桶，所以一次做一個
    let most = if d.recipe.3.iter().any(|a| a.1 == "milk_bucket") { 1 } else { n };
    while held()? < want {
        let Err(e) = stock::serve(bot, &d.recipe, (want - held()?).min(most), held).await else { miss = 0; continue };
        miss += 1;
        if miss >= 3 { return Err(e); }
        bot.wait_ticks(20).await;
    }
    println!("        做好 {n} 個{}", d.name);
    Ok(())
}

/// 身上有、這一場還能吃的
pub fn held(bot: &Client) -> azalea::Result<Vec<&'static Dish>> {
    let (menu, dud) = (bot.menu()?, DUD.lock().unwrap().clone());
    Ok(menu.player_slots_range().filter_map(|n| dish(menu.slot(n)?)).filter(|d| !dud.iter().any(|a| a.0 == d.name && a.1 >= DUDS)).collect())
}
/// 吃一個，看效果有沒有出來
pub async fn taste(bot: &Client, d: &'static Dish) -> Try {
    let did = act::quaff(bot, |i| dish(i).is_some_and(|a| a.name == d.name)).await;
    bot.wait_ticks(5).await;
    let on = bot.component::<ActiveEffects>()?;
    let got: Vec<&MobEffect> = d.gives.iter().filter(|e| on.0.contains_key(*e)).collect();
    if did.is_ok() { println!("        吃了{}，效果 {got:?}，血 {:.1}", d.name, bot.health()?); }
    let mut dud = DUD.lock().unwrap();
    dud.retain(|a| a.0 != d.name || got.is_empty());
    if got.is_empty() { match dud.iter_mut().find(|a| a.0 == d.name) { Some(a) => a.1 += 1, None => dud.push((d.name, 1)) } }
    did.map(|_| ()).map_err(|_| format!("{}吃不下去", d.name).into())
}
/// 做事以前吃一個有 e 的。已經有這個效果就不吃
pub async fn perk(bot: &Client, e: MobEffect) -> Try {
    let Some(d) = held(bot)?.into_iter().find(|d| d.gives.contains(&e)) else { return Ok(()) };
    if bot.component::<ActiveEffects>()?.0.contains_key(&e) { return Ok(()); }
    taste(bot, d).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use azalea::registry::item::components::CustomName;
    fn pile(all: &[(&str, i32)]) -> Pile { all.iter().map(|&(k, n)| (k.to_string(), n)).collect() }
    /// 多放這些。stock::with 會把木炭算成煤，這裡不能用
    fn plus(a: Pile, more: &[(&str, i32)]) -> Pile { let mut a = a; for &(k, n) in more { *a.entry(k.to_string()).or_default() += n; } a }
    /// 2027-01-02 家裡真的有的，沒有肉、牛奶、地獄疙瘩和碗
    fn real() -> Pile { pile(&[("wheat", 265), ("potato", 95), ("carrot", 198), ("charcoal", 64), ("wheat_seeds", 464), ("stick", 1), ("egg", 3), ("bucket", 3), ("oak_planks", 64)]) }
    /// 配方排得進工作台，材料都是真的東西，要找動物的都找得到是哪一種
    #[test]
    fn dishes_are_sound() {
        for d in &DISHES {
            assert_eq!(d.recipe.2.split('/').map(|r| r.len()).collect::<Vec<_>>(), [3, 3, 3], "{}", d.name);
            assert!(d.recipe.2.chars().all(|c| "/ ".contains(c) || d.recipe.3.iter().any(|a| a.0 == c)), "{}", d.name);
            for (k, n) in cost(d, 1) { assert!(n > 0 && k.parse::<ItemKind>().is_ok(), "{k}"); }
            assert!(!d.gives.is_empty() && d.recipe.3.iter().any(|a| is_game(a.1)), "{}", d.name);
        }
    }
    /// 用名字認；普通的南瓜派不是
    #[test]
    fn knows_a_dish_by_its_name() {
        let named = |k: ItemKind, n: &str| ItemStack::from(k).with_component(CustomName { name: n.into() });
        assert_eq!(dish(&named(ItemKind::PumpkinPie, "大漠羊肉串")).map(|d| d.name), Some("大漠羊肉串"));
        assert!(dish(&ItemStack::from(ItemKind::PumpkinPie)).is_none());
        assert!(dish(&named(ItemKind::PumpkinPie, "德式酸菜鍋")).is_none());
        assert!(dish(&named(ItemKind::Bread, "大漠羊肉串")).is_none());
    }
    /// 沒有肉就一道都做不出來，要去找：羊肉 6、豬肉 6、牛肉 4。沒有地獄疙瘩，做不出豆腐，就不去擠牛奶
    #[test]
    fn looks_for_the_meat_it_lacks() {
        assert!(cookable(&real()).is_empty());
        assert_eq!(short(&real()), pile(&[("beef", 4), ("mutton", 6), ("porkchop", 6)]));
        assert!(game(&short(&real())) && !game(&pile(&[("cobblestone", 9)])));
        let wart = plus(real(), &[("nether_wart", 3)]);
        assert_eq!(short(&wart), pile(&[("beef", 5), ("milk_bucket", 1), ("mutton", 6), ("porkchop", 6)]));
        let none: Pile = wart.into_iter().filter(|a| a.0 != "bucket").collect();
        assert!(!short(&none).contains_key("milk_bucket"), "沒有桶子");
        let few: Pile = real().into_iter().filter(|a| a.0 != "egg").collect();
        assert!(!short(&few).contains_key("porkchop"), "沒有蛋，殺豬也沒用");
    }
    /// 有多少肉做多少，做夠了就不再做；碗和木棍用木板做
    #[test]
    fn cooks_what_it_can() {
        let menu = |more: &[(&str, i32)]| cookable(&plus(real(), more)).into_iter().map(|a| (a.0.name, a.1)).collect::<Vec<_>>();
        assert_eq!(menu(&[("mutton", 5), ("beef", 1)]), [("大漠羊肉串", 2), ("礦工康瓦爾餡餅", 1)]);
        assert_eq!(menu(&[("mutton", 64), ("大漠羊肉串", 2)]), [("大漠羊肉串", 1)]);
        assert!(menu(&[("mutton", 64), ("大漠羊肉串", 3)]).is_empty());
        assert_eq!(menu(&[("nether_wart", 2), ("milk_bucket", 1), ("beef", 1)]), [("赤焰麻婆豆腐", 1)], "牛肉只有一塊，先做豆腐");
    }
    /// 家附近的同一種留兩隻；要牛奶的話擠奶，不殺
    #[test]
    fn leaves_a_pair_near_home() {
        use EntityKind::*;
        let want = pile(&[("mutton", 6), ("beef", 4)]);
        assert!(prey(&[(Sheep, true), (Sheep, true), (Pig, false), (Chicken, false)], &want, true).is_empty());
        assert_eq!(prey(&[(Sheep, true), (Sheep, true), (Sheep, true)], &want, true).len(), 3);
        assert_eq!(prey(&[(Cow, false)], &want, true), [(0, false)]);
        assert_eq!(prey(&[(Cow, true)], &pile(&[("milk_bucket", 1), ("beef", 4)]), true), [(0, true)]);
        assert!(prey(&[(Cow, true)], &pile(&[("milk_bucket", 1)]), false).is_empty(), "身上沒有桶子");
        // 缺皮革只打牛；家附近一樣留兩隻
        let hide = pile(&[("leather", 45)]);
        assert!(game(&hide) && !game(&pile(&[("leather", 0), ("glass", 3)])));
        assert_eq!(prey(&[(Sheep, false), (Cow, false), (Pig, false)], &hide, true), [(1, false)]);
        assert!(prey(&[(Cow, true), (Cow, true)], &hide, true).is_empty());
    }
}
