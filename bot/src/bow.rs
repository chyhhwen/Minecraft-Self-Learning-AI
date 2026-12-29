//! 射箭：拉滿弓、算好要往上抬多少、照牠移動的方向先瞄前面一點。不會魔法、魔法放不了，或打不到的地方才用。
//! 沒有弓就用弩：先裝好箭再瞄準，箭快一點，但是裝一支要 1.4 秒
use crate::{act::{self, Try}, magic};
use azalea::block::BlockState;
use azalea::physics::collision::BlockWithShape;
use azalea::prelude::*;
use azalea::protocol::packets::game::{ServerboundPlayerAction, s_player_action};
use azalea::registry::builtin::ItemKind;
use azalea::registry::item::{ItemComponentsExt, components::ChargedProjectiles};
use azalea::{BlockPos, EntityRef, Vec3, WalkDirection};

/// 每 tick 往下掉多少、每 tick 剩幾成速度
const FALL: f64 = 0.05;
const DRAG: f64 = 0.99;
/// 拉滿要幾 tick
const DRAW: usize = 21;
/// 弩裝箭要按住幾 tick。原版 25，多的是網路慢的那幾 tick；有快速裝填的也按這麼久，沒有壞處
const LOAD: usize = 28;
/// 射出去一 tick 飛幾格
pub fn speed(gun: ItemKind) -> f64 { if gun == ItemKind::Crossbow { 3.15 } else { 3. } }
/// 身上至少留幾支才算有箭
pub const FEW: i32 = 4;

/// 抬頭 up 度（弧度）射出去，飛到 far 格遠的時候在多高、要幾 tick。飛不到是 None
fn fly(up: f64, far: f64, speed: f64) -> Option<(f64, f64)> {
    let (mut x, mut y, mut vx, mut vy) = (0., 0., up.cos() * speed, up.sin() * speed);
    for t in 0..200 {
        let (a, b) = (x + vx, y + vy);
        if a >= far { let k = (far - x) / vx; return Some((y + vy * k, t as f64 + k)); }
        if vx < 0.05 { return None; }
        (x, y, vx, vy) = (a, b, vx * DRAG, vy * DRAG - FALL);
    }
    None
}
/// 要打中 far 格遠、高 high 格的地方，可以抬頭幾度（弧度）、各飛幾 tick。低的在前面；第二個是往天上吊，從上面掉下來
fn lofts(far: f64, high: f64, speed: f64) -> Vec<(f64, f64)> {
    let far = far.max(0.3);
    let over = |a: f64| fly(a, far, speed).map(|f| f.0 >= high);
    let (mut all, mut last): (Vec<(f64, f64)>, Option<(f64, bool)>) = (vec![], None);
    // 從低到高找越過目標高度的角度，再切一半一半找準
    for n in -170..=178 {
        let a = (n as f64 / 2.).to_radians();
        let Some(now) = over(a) else { last = None; continue };
        if let Some((b, was)) = last && was != now {
            let (mut lo, mut hi) = (b, a);
            for _ in 0..30 { let mid = (lo + hi) / 2.; if over(mid) == Some(was) { lo = mid; } else { hi = mid; } }
            if let Some(f) = fly(hi, far, speed) && (f.0 - high).abs() < 0.3 { all.push((hi, f.1)); }
        }
        last = Some((a, now));
    }
    all
}
/// 從 eye 射在 at、每 tick 動 v 的東西：往哪邊看（yaw、pitch 度）
pub fn aim(eye: Vec3, at: Vec3, v: Vec3, speed: f64) -> Option<(f32, f32)> { aims(eye, at, v, 0, speed) }
fn aims(eye: Vec3, at: Vec3, v: Vec3, which: usize, speed: f64) -> Option<(f32, f32)> {
    let mut to = at;
    let mut up = 0.;
    for _ in 0..if v == Vec3::ZERO { 1 } else { 4 } {
        let d = to - eye;
        let (a, t) = lofts(d.x.hypot(d.z), d.y, speed).get(which).copied()?;
        (up, to) = (a, at + v * t);
    }
    let d = to - eye;
    Some(((-d.x).atan2(d.z).to_degrees() as f32, -up.to_degrees() as f32))
}
/// 往 yaw、pitch 射出去的箭每 tick 在哪裡
fn track(eye: Vec3, (yaw, pitch): (f32, f32), speed: f64) -> impl Iterator<Item = Vec3> {
    let (y, p) = ((yaw as f64).to_radians(), (pitch as f64).to_radians());
    let (mut pos, mut v) = (eye, Vec3::new(-y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()) * speed);
    (0..200).map(move |_| { pos += v; v = v * DRAG; v.y -= FALL; pos })
}
/// 這樣射會不會先撞到方塊。wide 是目標半徑，飛進去就算打中。fat 是旁邊幾格內也不能有方塊，不然剛好從兩塊的邊邊擦過去也算射得到
pub fn hits(at: impl Fn(BlockPos) -> Option<BlockState>, eye: Vec3, look: (f32, f32), to: Vec3, wide: f64, fat: f64, speed: f64) -> bool {
    let mut from = eye;
    for next in track(eye, look, speed) {
        for k in 1..=12 {
            let p = from + (next - from) * (k as f64 / 12.);
            if (p - to).x.abs() < wide && (p - to).y.abs() < wide && (p - to).z.abs() < wide { return true; }
            let free = |p: Vec3| at(BlockPos::from(p)).is_some_and(|s| s.is_collision_shape_empty());
            if !free(p) || fat > 0. && !(0..8).all(|n| free(p + Vec3::new(if n & 1 == 0 { fat } else { -fat }, if n & 2 == 0 { fat } else { -fat }, if n & 4 == 0 { fat } else { -fat }))) { return false; }
        }
        from = next;
    }
    false
}
/// 站著不動的目標：直直射或往天上吊，哪個不會撞到東西就用哪個
pub fn clean(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, eye: Vec3, to: Vec3, wide: f64, speed: f64) -> Option<(f32, f32)> {
    (0..2).filter_map(|n| aims(eye, to, Vec3::ZERO, n, speed)).find(|&l| hits(at, eye, l, to, wide, 0.2, speed))
}

/// 用哪一種射：有弓就用弓，射得比較快；沒有才用弩
pub fn gun(bot: &Client) -> azalea::Result<Option<ItemKind>> { for k in [ItemKind::Bow, ItemKind::Crossbow] { if act::count(bot, &k.into())? > 0 { return Ok(Some(k)); } } Ok(None) }
/// 有弓或弩、箭也夠
pub fn armed(bot: &Client) -> azalea::Result<bool> { Ok(gun(bot)?.is_some() && arrows(bot)? >= FEW) }
/// 手上的弩裝好箭了
fn loaded(bot: &Client) -> bool { bot.get_held_item().is_ok_and(|i| i.get_component::<ChargedProjectiles>().is_some_and(|c| !c.items.is_empty())) }
/// 把弩裝好箭。本來就裝好的不用再裝
async fn load(bot: &Client) -> Try {
    if loaded(bot) { return Ok(()); }
    act::use_held(bot)?;
    bot.wait_ticks(LOAD).await;
    release(bot);
    for _ in 0..10 { bot.wait_ticks(1).await; if loaded(bot) { return Ok(()); } }
    Err("弩裝不上箭".into())
}
fn release(bot: &Client) { bot.write_packet(ServerboundPlayerAction { action: s_player_action::Action::ReleaseUseItem, pos: BlockPos::new(0, 0, 0), direction: azalea::core::direction::Direction::Down, seq: 0 }); }
pub fn arrows(bot: &Client) -> azalea::Result<i32> { act::count(bot, &vec![ItemKind::Arrow, ItemKind::SpectralArrow, ItemKind::TippedArrow].into()) }
/// 射一箭會動的。at 每 tick 問一次現在在哪裡、往哪邊動，拉滿那一刻才決定方向
pub async fn shoot(bot: &Client, at: impl Fn() -> Option<(Vec3, Vec3)>) -> Try {
    let speed = speed(gun(bot)?.ok_or("沒有弓也沒有弩")?);
    loose(bot, || { let (p, v) = at().ok_or("不見了")?; Ok(aim(bot.eye_position()?, p, v, speed).ok_or("太遠，射不到")?) }).await
}
/// 拉滿弓再放。每 tick 照 look 說的方向看
pub async fn loose(bot: &Client, look: impl Fn() -> Try<(f32, f32)>) -> Try {
    bot.walk(WalkDirection::None);
    let gun = gun(bot)?.ok_or("沒有弓也沒有弩")?;
    bot.hold(gun)?;
    bot.wait_ticks(1).await;
    if gun == ItemKind::Crossbow { bot.wait_ticks(2).await; load(bot).await?; }
    let look = |bot: &Client| -> Try { let (yaw, pitch) = look()?; bot.set_direction(yaw, pitch); Ok(()) };
    look(bot)?;
    if gun == ItemKind::Crossbow {
        // 看著牠幾 tick，算得出牠多快才射。裝好了按一下就射出去
        for _ in 0..8 { bot.wait_ticks(1).await; look(bot)?; }
        act::use_held(bot)?;
        bot.wait_ticks(4).await;
        return if loaded(bot) { Err("弩射不出去".into()) } else { Ok(()) };
    }
    act::use_held(bot)?;
    let mut ok = Ok(());
    for _ in 0..DRAW { bot.wait_ticks(1).await; ok = look(bot); }
    bot.wait_ticks(1).await; // 等伺服器收到最後的方向
    release(bot);
    bot.wait_ticks(4).await;
    ok
}
/// 對著一隻怪物射
pub async fn at(bot: &Client, foe: &EntityRef) -> Try {
    let last = std::sync::Mutex::new(foe.position()?);
    let high = foe.dimensions().map_or(0.9, |d| d.height as f64 * 0.6);
    // 走一步一步量牠多快，比等伺服器說準
    let speed = std::sync::Mutex::new(Vec3::ZERO);
    shoot(bot, || {
        let p = foe.position().ok().filter(|_| foe.is_alive())?;
        let (mut l, mut s) = (last.lock().unwrap(), speed.lock().unwrap());
        let step = p - *l;
        if step.length() < 1.5 { *s = *s * 0.7 + Vec3::new(step.x, 0., step.z) * 0.3; }
        *l = p;
        Some((p.up(high), *s))
    }).await
}
/// 看得到的普通怪物，least 格外的，一直射到牠靠過來、倒下或射了 8 箭。回傳射了幾箭
pub async fn duel(bot: &Client, least: f64) -> Try<u32> {
    let mut n = 0;
    while n < 8 && armed(bot)? && bot.health()? > act::HURT {
        let Some(&(far, _, feet, _)) = magic::marks(bot)?.first() else { break };
        if far < least { break; }
        let Some((foe, _)) = crate::see::foes(bot)?.into_iter().find(|(e, _)| e.position().is_ok_and(|p| crate::see::block_at(p) == feet)) else { break };
        let was = foe.health().unwrap_or(0.);
        at(bot, &foe).await?;
        n += 1;
        bot.wait_ticks((far / 3.) as usize + 2).await;
        println!("        射第 {n} 箭，{far:.1} 格，牠的血 {was:.1} → {:.1}，剩 {} 支箭", if foe.is_alive() { foe.health().unwrap_or(0.) } else { 0. }, arrows(bot)?);
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 照遊戲的物理飛一次，平的、往上、往下，近的遠的都要打中
    #[test]
    fn arrows_hit() {
        let eye = Vec3::new(0.5, 65.62, 0.5);
        for speed in [ItemKind::Bow, ItemKind::Crossbow].map(speed) { for far in [3., 10., 20., 35., 50., 60.] { for high in [-20., -5., 0., 8., 25., 40.] { for turn in 0..8 {
            let w = (turn as f64 * 45.).to_radians();
            let at = eye + Vec3::new(w.cos() * far, high, w.sin() * far);
            let Some((yaw, pitch)) = aim(eye, at, Vec3::ZERO, speed) else { assert!(high / far > 5., "{far} {high} 射不到"); continue };
            let (mut pos, mut miss) = (eye, f64::MAX);
            for next in track(eye, (yaw, pitch), speed) { for k in 0..20 { miss = miss.min((pos + (next - pos) * (k as f64 / 20.)).distance_to(at)); } pos = next; }
            assert!(miss < 0.35, "{far} {high}：差 {miss:.2} 格");
        } } } }
    }
    /// 牆擋住直射就往天上吊，從上面掉下來；頭上有屋頂就都射不到
    #[test]
    fn lobs_over_the_wall() {
        use azalea::registry::builtin::BlockKind::*;
        let eye = Vec3::new(0.5, 1.62, 0.5);
        let to = Vec3::new(0.5, 1.5, 30.5);
        let open = |_: BlockPos| Some(Air.into());
        let wall = |p: BlockPos| Some(if p.z == 25 && p.y < 12 { Stone } else { Air }.into());
        let roof = |p: BlockPos| Some(if p.z == 25 && p.y < 12 || p.y == 12 { Stone } else { Air }.into());
        assert!(clean(open, eye, to, 1., 3.).unwrap().1 > -10., "沒東西擋就直直射");
        assert!(clean(wall, eye, to, 1., 3.).unwrap().1 < -60., "要往上吊");
        assert!(clean(roof, eye, to, 1., 3.).is_none());
    }
    /// 會動的要瞄前面
    #[test]
    fn leads_a_moving_target() {
        let eye = Vec3::ZERO;
        let (still, _) = aim(eye, Vec3::new(0., 0., 30.), Vec3::ZERO, 3.).unwrap();
        let (moving, _) = aim(eye, Vec3::new(0., 0., 30.), Vec3::new(0.2, 0., 0.), 3.).unwrap();
        assert!(still.abs() < 0.01 && moving < -3., "往東走要往東邊瞄：{moving}");
    }
}
