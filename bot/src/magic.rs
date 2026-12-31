//! 法師的打法：開打前進技能模式，隔遠遠的放第 1 格的技能，怪物靠近就跑開，打完再離開技能模式。
//! 技能模式會鎖住背包，戰鬥中又不能打指令，所以離不開的時候要一邊跑一邊等
use crate::act::{self, Try};
use crate::see::{self, Fence};
use mc_self_learn::world::Kind;
use azalea::block::BlockState;
use azalea::prelude::*;
use azalea::physics::collision::BlockWithShape;
use azalea::{BlockPos, Vec3, WalkDirection};
use std::sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}};
use std::time::{Duration, Instant};

/// 血條上面那行字，伺服器在技能模式裡會一直送：法力 44/44　1 火球術 ✔
pub static BAR: Mutex<String> = Mutex::new(String::new());
/// 目標的血條，剩幾成
pub static FOE: Mutex<Option<f32>> = Mutex::new(None);
/// 看得到這麼遠以內的才打
pub const FAR: f64 = 22.;
/// 至少要離這麼遠才開打，太近的話來不及進技能模式就被打了。射箭的不會靠過來，近一點也可以；在洞裡比較難跑，要遠一點
pub fn least(kind: Kind, hole: bool) -> f64 { if kind == Kind::Archer { 3. } else if hole { 6. } else { 5. } }
/// 比這近就先跑開
const NEAR: f64 = 7.;
/// 這麼近的話，就算技能好了也用武器，比火球痛
const BLADE: f64 = 4.;
/// 放一次要這麼多法力
const COST: u32 = 15;
/// 上次是因為法力用完才停的
static DRY: AtomicBool = AtomicBool::new(false);
pub fn dry() -> bool { DRY.load(Relaxed) }
/// 是不是回魔力的東西。伺服器自己做的，效果只寫在名字上
fn blue(kind: &str, name: &str) -> bool { (kind.ends_with("potion") || kind.ends_with("bottle")) && ["魔力", "回魔"].iter().any(|w| name.contains(w)) }
/// 法力用完了，有回魔藥水就喝一瓶，馬上可以再打。技能模式裡背包是鎖住的，所以離開了才喝；怪物靠太近就不喝。回傳喝了沒
pub async fn refill(bot: &Client) -> Try<bool> {
    if on(bot)? || seen(bot)?.first().is_some_and(|f| f.0 < 5.) { return Ok(false); }
    if !act::quaff(bot, |i| crate::menu::title(i).is_some_and(|t| blue(i.kind().to_str(), &t))).await? { return Ok(false); }
    DRY.store(false, Relaxed);
    println!("        喝了回魔藥水");
    Ok(true)
}
/// 一次最多打多久
const LONG: Duration = Duration::from_secs(45);

/// 現在幾點法力、上限多少
pub fn mana(bar: &str) -> Option<(u32, u32)> {
    let (now, rest) = bar.split_once("法力 ")?.1.split_once('/')?;
    Some((now.trim().parse().ok()?, rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok()?))
}
/// 第 1 格的技能好了沒：後面打勾是好了，寫秒數是還在冷卻
fn ready(bar: &str) -> bool {
    mana(bar).is_some_and(|m| m.0 >= COST) && bar.split_whitespace().skip_while(|w| *w != "1").skip(2).next().is_some_and(|w| w.starts_with('✔'))
}
/// 學了技能沒有
pub fn learned() -> bool { crate::menu::RPG.lock().unwrap().skills.first().is_some_and(|s| s != "－") }

/// 在不在技能模式。在的話快捷欄會換成技能書
pub fn on(bot: &Client) -> azalea::Result<bool> {
    let menu = bot.menu()?;
    Ok(menu.hotbar_slots_range().filter_map(|i| menu.slot(i)).any(|i| crate::menu::title(i).is_some_and(|t| t.contains("技能模式"))))
}
pub async fn switch(bot: &Client, to: bool) -> azalea::Result<bool> {
    if on(bot)? == to { return Ok(true); }
    crate::ticket::run(bot, "/foila skillmode");
    for _ in 0..30 {
        bot.wait_ticks(1).await;
        if on(bot)? == to { bot.wait_ticks(5).await; return Ok(true); }
    }
    Ok(false)
}

/// 看得到的怪物，近的排前面：多遠、身體中間在哪、站在哪格
pub fn seen(bot: &Client) -> azalea::Result<Vec<(f64, Vec3, BlockPos, Kind)>> { look(bot, true) }
/// 在技能模式裡看過第 9 格真的是武器。看過才敢用魔法打精英怪，不然冷卻的時候手上什麼都沒有
pub static NINTH: AtomicBool = AtomicBool::new(false);
/// 同上，但只有可以主動打的。精英怪要算過打得贏，而且冷卻時手上有武器
pub fn marks(bot: &Client) -> azalea::Result<Vec<(f64, Vec3, BlockPos, Kind)>> { look(bot, false) }
fn look(bot: &Client, elite: bool) -> azalea::Result<Vec<(f64, Vec3, BlockPos, Kind)>> {
    let eye = bot.eye_position()?;
    let mut all = vec![];
    let mut brave = None;
    for (e, kind) in see::foes(bot)? {
        if !elite && see::named(&e) {
            if brave.is_none() { brave = Some(NINTH.load(Relaxed) && crate::brawl::nerve(bot)?); }
            if brave != Some(true) { continue; }
        }
        let (Ok(feet), Ok(size)) = (e.position(), e.dimensions()) else { continue };
        let p = feet.up(size.height as f64 / 2.);
        let far = p.distance_to(eye);
        if far > FAR { continue; }
        let world = bot.world()?;
        let world = world.read();
        if clear(|p| world.get_block_state(p), eye, p) { all.push((far, p, see::block_at(feet), kind)); }
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(all)
}
/// 中間沒有方塊擋住
pub fn clear(at: impl Fn(BlockPos) -> Option<BlockState>, a: Vec3, b: Vec3) -> bool {
    let n = (a.distance_to(b) * 4.).ceil().max(1.) as i32;
    (1..n).all(|i| { let k = i as f64 / n as f64; at(BlockPos::from(Vec3::new(a.x + (b.x - a.x) * k, a.y + (b.y - a.y) * k, a.z + (b.z - a.z) * k))).is_some_and(|s| s.is_collision_shape_empty()) })
}

/// 現在該用手上的武器和盾牌打嗎。貼近了就打；還在冷卻的話，普通怪直接打，
/// 精英怪先拉開（kite 是拉得開），牠們比她跑得慢，技能好了再回頭放
fn blade(far: f64, ready: bool, kite: bool) -> bool { far < BLADE || far < NEAR && !ready && !kite }

/// 用魔法打看得到的怪物，回傳放了幾次。進不了技能模式就回 0
pub async fn duel(bot: &Client, fence: &Fence) -> Try<u32> {
    act::halt(bot, see::block_at(bot.position()?)).await?;
    *BAR.lock().unwrap() = String::new();
    if let Err(e) = act::ninth(bot) { println!("        武器沒放到第 9 格：{e}"); }
    bot.wait_ticks(3).await;
    if !switch(bot, true).await? { println!("        進不了技能模式"); return Ok(0); }
    let armed = act::wielding(bot)?;
    // 沒有武器時也要講，不然看不出是沒武器還是沒進去
    if armed != NINTH.swap(armed, Relaxed) || !armed { println!("        技能模式裡第 9 格是 {}，{}", bot.get_held_item()?.kind().to_str(), if armed { "有武器，冷卻的時候可以用打的" } else { "沒有武器，冷卻的時候只能跑" }); }
    let shot = fire(bot, fence).await;
    bot.walk(WalkDirection::None);
    // 一定要離開才能做別的事。離不開就是還在戰鬥中，跑遠一點再試
    let begin = Instant::now();
    while !switch(bot, false).await? {
        if begin.elapsed() > Duration::from_secs(120) { return Err("離不開技能模式".into()); }
        let foes: Vec<_> = seen(bot)?;
        if foes.first().is_some_and(|f| f.0 < FAR) { let _ = run(bot, fence, &foes).await; }
        // 跑不掉也不能乾站著
        if let Some(f) = seen(bot)?.first() && ready(&BAR.lock().unwrap().clone()) { shoot(bot, f.1).await; }
    }
    shot
}
async fn fire(bot: &Client, fence: &Fence) -> Try<u32> {
    let (begin, mut calm, mut n) = (Instant::now(), 0, 0);
    let mut stuck = 0; // 到第幾 tick 以前先不要再試著跑
    DRY.store(false, Relaxed);
    while begin.elapsed() < LONG {
        // 打起來就不能傳送，精英怪靠過來就先收手
        if !crate::brawl::dread(bot, act::WARY)?.is_empty() { println!("        打不贏的精英怪來了，不打了"); break; }
        let foes = seen(bot)?;
        let Some(&(far, at, spot, kind)) = marks(bot)?.first() else {
            calm += 1;
            if calm > 40 { break; } // 兩秒都沒看到就是打完了
            bot.wait_ticks(1).await;
            continue;
        };
        calm = 0;
        stuck -= (stuck > 0) as i32;
        let bar = BAR.lock().unwrap().clone();
        if kind != Kind::Creeper && bot.health()? > act::HURT && blade(far, ready(&bar), stuck == 0 && act::elite(bot)?) && act::wielding(bot)? {
            let hits = act::parry(bot, spot).await?;
            if hits > 0 { println!("        冷卻的時候用武器打了 {hits} 下，血 {:.1}", bot.health()?); continue; }
        }
        if ready(&bar) {
            shoot(bot, at).await;
            n += 1;
            let left = FOE.lock().unwrap().map_or(String::new(), |f| format!("，目標剩 {:.0}%", f * 100.));
            println!("        放第 {n} 次，{far:.1} 格，血 {:.1}{left}", bot.health()?);
            continue;
        }
        // 法力不夠再放一次就不等了，離開技能模式換武器。以前會在這裡等法力回來，最多等到 45 秒
        if n > 0 && mana(&bar).is_some_and(|m| m.0 < COST) { println!("        法力沒了，換武器"); DRY.store(true, Relaxed); break; }
        if far < NEAR && stuck == 0 && let Err(e) = run(bot, fence, &foes).await { println!("        跑不開：{e}"); stuck = 40; }
        bot.wait_ticks(1).await;
    }
    Ok(n)
}
/// 在技能模式裡，第 1 格的技能現在放得出來
pub fn charged() -> bool { ready(&BAR.lock().unwrap()) }
/// 看準，換到第 1 格就會放。伺服器收到以後會把手換回第 9 格
pub async fn shoot(bot: &Client, at: Vec3) {
    bot.walk(WalkDirection::None);
    if let Ok(eye) = bot.eye_position() {
        let d = azalea::bot::direction_looking_at(eye, at);
        bot.set_direction(d.y_rot(), d.x_rot());
    }
    bot.wait_ticks(2).await; // 等伺服器收到新的方向
    bot.set_selected_hotbar_slot(0);
    bot.wait_ticks(8).await; // 等冷卻的字送來，才不會重放
}
async fn run(bot: &Client, fence: &Fence, foes: &[(f64, Vec3, BlockPos, Kind)]) -> Try {
    let at: Vec<BlockPos> = foes.iter().map(|f| f.2).collect();
    crate::go::flee(bot, fence, &at, 12.).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kites_elites_and_parries_up_close() {
        assert!(blade(3., true, true) && blade(3., false, true), "貼近了就用武器");
        assert!(!blade(6., false, true) && blade(6., false, false), "冷卻時拉得開就拉開，拉不開就打");
        assert!(!blade(6., true, false) && !blade(9., false, false), "技能好了就放，還遠就等");
    }
    /// 真伺服器送來的字
    #[test]
    fn knows_mana_potions() {
        for n in ["初階瞬回魔力藥水", "初階緩回魔力藥水", "冥想回魔花茶", "旅者魔力隨身壺"] { assert!(blue("minecraft:potion", n), "{n}"); }
        assert!(!blue("minecraft:potion", "初階瞬間補血藥水") && !blue("minecraft:enchanted_book", "魔力之書"));
    }
    #[test]
    fn reads_the_bar() {
        assert_eq!(mana("法力 44/44　1 火球術 ✔"), Some((44, 44)));
        assert_eq!(mana("一般模式"), None);
        assert!(ready("法力 44/44　1 火球術 ✔"));
        assert!(!ready("法力 29/44　1 火球術 3.0s") && !ready("法力 14/44　1 火球術 ✔") && !ready(""));
    }
    /// 站在 y 0，看 9 格外一樣高的怪物。兩格高的牆會擋住，一格高的不會
    #[test]
    fn walls_block_the_view() {
        use azalea::registry::builtin::BlockKind;
        let (a, b) = (Vec3::new(0.5, 1.62, 0.5), Vec3::new(9.5, 0.97, 0.5));
        let wall = |x: i32, tall: i32| move |p: BlockPos| Some(BlockState::from(if p.x == x && p.y < tall { BlockKind::Stone } else { BlockKind::Air }));
        assert!(clear(wall(5, 0), a, b) && !clear(wall(5, 3), a, b));
        // 以前高度多算半格：貼在面前、兩格高的牆，也會當成看得到
        assert!(!clear(wall(1, 2), a, b) && clear(wall(1, 1), a, b));
        assert!(!clear(|_| None, a, b), "還沒載入的當成擋住");
    }
}
