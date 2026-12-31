//! 鞘翅：打倒終界龍以後，從折躍門去外島的終界城，把船上展示框裡的鞘翅拿回來。
//! 有鞘翅又有煙火的話，走很遠的路改用飛的。平常還是穿胸甲，飛的時候才換上，落地就換回來
use crate::{act::{self, Try}, blaze, boxes, dragon, hell, manor, see, stock, trek};
use azalea::app::App;
use azalea::block::BlockState;
use azalea::core::{position::{ChunkBlockPos, ChunkPos}, tick::GameTick};
use azalea::ecs::prelude::*;
use azalea::entity::{LocalEntity, LookDirection, Physics, metadata::{FallFlying, ItemFrame, ItemFrameItem}, view_vector};
use azalea::prelude::*;
use azalea::registry::builtin::{BlockKind, ItemKind};
use azalea::world::{ChunkStorage, palette::Palette};
use azalea::{BlockPos, EntityRef, Vec3};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// 這麼遠才值得飛
const FAR: f64 = 200.;
/// 帶幾支煙火；一支大約飛 400 格
const ROCKETS: i32 = 12;
/// 鞘翅一秒壞一點。飛 far 格要剩幾點，和要帶幾支煙火。模擬過幾千趟，沒有一趟超過
fn needs(far: f64) -> (u32, i32) { (60 + (far * 0.05) as u32, (far / 350.) as i32 + 4) }
/// 煙火還會推幾 tick。Azalea 沒有做這個，所以照遊戲的規則自己推
static PUSH: AtomicU32 = AtomicU32::new(0);
/// 飛行時間 1 的煙火大約推這麼久
const BURN: u32 = 22;

/// 要排在水的推力和快泳後面、算這一 tick 怎麼動的前面，每次的結果才會一樣。鞘翅張開了沒，在更前面就算好了
pub fn plugin(app: &mut App) { app.add_systems(GameTick, thrust.in_set(azalea::physics::PhysicsSystems).after(azalea::physics::fluids::update_swimming).after(crate::swim::paddle).before(azalea::physics::ai_step)); }
fn thrust(mut all: Query<(&LookDirection, &FallFlying, &mut Physics), With<LocalEntity>>) {
    if PUSH.load(Relaxed) == 0 { return; }
    PUSH.fetch_sub(1, Relaxed);
    for (look, fly, mut body) in &mut all { if **fly { body.velocity = pushed(body.velocity, view_vector(*look)); } }
}
/// 煙火推一 tick 以後的速度
fn pushed(v: Vec3, look: Vec3) -> Vec3 { v + look * 0.1 + (look * 1.5 - v) * 0.5 }

// ---------- 飛

/// 這一刻看哪裡、要不要放煙火
#[derive(Clone, Copy, Debug, PartialEq)]
struct Keys { yaw: f32, pitch: f32, rocket: bool }
/// 往上爬、開始降落，記著才不會來回換
#[derive(Default)]
struct Pilot { up: bool, down: bool }
impl Pilot {
    /// floor 是前面 40 格裡最高的地面。先爬到 80 格高，再慢慢滑，低於 45 格再爬；快到了就往下，最後拉平。
    /// 降到一半前面有山，離要去的地方又還遠，就再爬起來
    fn steer(&mut self, at: Vec3, v: Vec3, goal: Vec3, floor: f64) -> Keys {
        let (dx, dz, high) = (goal.x - at.x, goal.z - at.z, at.y - floor);
        let yaw = (-dx).atan2(dz).to_degrees() as f32;
        let keys = |pitch, rocket| Keys { yaw, pitch, rocket };
        let (far, over) = (dx.hypot(dz), at.y - floor.max(goal.y));
        if self.down && high < 8. && far > 45. { self.down = false; }
        if self.down || over > 0. && far < over * 7. + 10. {
            self.down = true;
            return keys(if high < 4. { -12. } else if high < 18. { if v.y > -0.35 { 0. } else { -20. } } else if v.y > -0.7 { 25. } else { 5. }, false);
        }
        self.up = high < 45. || self.up && high < 80.;
        if self.up { keys(if high < 20. { -75. } else { -40. }, v.length() < 1.) } else { keys(1., false) }
    }
}
/// 從 at 往 way 看出去 40 格內最高的地面，沒載入的不算
fn floor(chunks: &ChunkStorage, at: Vec3, way: (f64, f64)) -> f64 {
    (0..=10).filter_map(|n| {
        let (x, z) = ((at.x + way.0 * n as f64 * 4.).floor() as i32, (at.z + way.1 * n as f64 * 4.).floor() as i32);
        (at.y as i32 - 150..at.y as i32 + 40).rev().find(|&y| chunks.get_block_state(BlockPos::new(x, y, z)).is_some_and(|s| !s.is_air()))
    }).max().map_or(at.y - 100., |y| y as f64 + 1.)
}
fn rockets(bot: &Client) -> azalea::Result<i32> { act::count(bot, &ItemKind::FireworkRocket.into()) }
/// 走 to 這麼遠，能不能用飛的：東西夠，頭上空著，在主世界
fn can(bot: &Client, to: BlockPos) -> azalea::Result<bool> {
    let me = bot.position()?;
    let far = (to.x as f64 - me.x).hypot(to.z as f64 - me.z);
    let (hurt, fire) = needs(far);
    if far < FAR || see::lasts(bot, ItemKind::Elytra)? < hurt || rockets(bot)? < fire.min(ROCKETS) || hell::inside(bot)? || crate::end::inside(bot)? { return Ok(false); }
    if !see::foes(bot)?.is_empty() { return Ok(false); }
    let me = see::block_at(me);
    let world = bot.world()?;
    let world = world.read();
    Ok((2..60).all(|y| world.get_block_state(me.up(y)).is_none_or(|s| s.is_air())))
}
/// 能飛就飛到 to 附近，剩下的用走的。回傳有沒有飛
pub async fn hop(bot: &Client, to: BlockPos) -> Try<bool> {
    if !can(bot, to)? { return Ok(false); }
    println!("        用鞘翅飛過去，煙火 {} 支", rockets(bot)?);
    act::halt(bot, see::block_at(bot.position()?)).await?;
    let did = async { swap(bot, true).await?; fly(bot, to).await }.await;
    PUSH.store(0, Relaxed);
    blaze::still(bot);
    swap(bot, false).await?;
    let me = bot.position()?;
    println!("        落地了，離要去的地方 {:.0} 格，血 {:.1}", (to.x as f64 - me.x).hypot(to.z as f64 - me.z), bot.health()?);
    did.map(|_| true)
}
/// 換上鞘翅，或換回原本最好的胸甲
async fn swap(bot: &Client, on: bool) -> Try {
    // 沒有胸甲可以換的話，也要脫下來
    if !on { act::wear(bot, see::block_at(bot.position()?)).await?; return act::doff(bot, ItemKind::Elytra).await; }
    let menu = bot.menu()?;
    let from = menu.player_slots_range().find(|&n| menu.slot(n).is_some_and(|i| i.kind() == ItemKind::Elytra)).ok_or("沒有鞘翅")?;
    let chest = *azalea::inventory::Player::ARMOR_SLOTS.start() + 1;
    let bag = bot.open_inventory()?;
    for n in [from, chest, from] { bag.left_click(n); }
    bot.wait_ticks(10).await;
    if bot.menu()?.slot(chest).is_some_and(|i| i.kind() == ItemKind::Elytra) { Ok(()) } else { Err("鞘翅穿不上".into()) }
}
async fn fly(bot: &Client, to: BlockPos) -> Try {
    bot.hold(ItemKind::FireworkRocket)?;
    let gliding = || bot.component::<FallFlying>().is_ok_and(|f| **f);
    // 跳起來，往下掉的時候再跳一次就張開
    for t in 0..60 { bot.set_jumping(t % 12 < 3 || t % 12 >= 7); bot.wait_ticks(1).await; if gliding() { break; } }
    bot.set_jumping(false);
    if !gliding() { return Err("鞘翅沒有張開".into()); }
    let (goal, mut pilot, mut next, begin) = (to.center_bottom(), Pilot::default(), 0u32, Instant::now());
    for t in 0..20 * 600 {
        if !gliding() || bot.health()? <= 0. { break; }
        let (at, v) = (bot.position()?, bot.physics()?.velocity);
        let d = (goal.x - at.x).hypot(goal.z - at.z).max(1.);
        let low = floor(&bot.world()?.read().chunks, at, ((goal.x - at.x) / d, (goal.z - at.z) / d));
        // 煙火用完或飛太久了，就照現在的方向降落
        let mut k = pilot.steer(at, v, goal, low);
        if (rockets(bot)? == 0 || begin.elapsed().as_secs() > 500) && pilot.up { k = Keys { yaw: k.yaw, ..Pilot { up: false, down: true }.steer(at, v, at, low) }; }
        bot.set_direction(k.yaw, k.pitch);
        if k.rocket && t >= next && rockets(bot)? > 0 {
            let had = rockets(bot)?;
            act::use_held(bot)?;
            bot.wait_ticks(1).await;
            next = t + 30;
            // 沒有真的放出去就不能自己推，伺服器會拉回來
            for _ in 0..5 { if rockets(bot)? < had { PUSH.store(BURN, Relaxed); break; } bot.wait_ticks(1).await; }
        }
        bot.wait_ticks(1).await;
    }
    Ok(())
}
/// 要去很遠的 to：在家裡的話，把鞘翅拿出來，用剩下的紙和火藥做煙火帶著
pub async fn pack(bot: &Client, to: BlockPos) -> Try {
    let me = see::block_at(bot.position()?);
    if flat(me, to) < FAR || !crate::build::indoors(me) { return Ok(()); }
    let have = stock::with(&stock::bag(bot)?, &boxes::all());
    let of = |k: &str| have.get(k).copied().unwrap_or(0);
    if of("elytra") == 0 { return Ok(()); }
    let n = of("firework_rocket") + of("paper").min(of("gunpowder")) * 3;
    let mut need: stock::Pile = [("elytra".to_string(), 1)].into();
    if n > 0 { need.insert("firework_rocket".into(), n.min(ROCKETS)); }
    manor::craft(bot, &need).await
}

// ---------- 去終界城拿

/// 主島外圍一圈 20 個可能有折躍門的地方，離中間 96 格、高度 75
fn gates() -> [BlockPos; 20] { std::array::from_fn(|n| { let a = 2. * (-std::f64::consts::PI + std::f64::consts::PI / 20. * n as f64); BlockPos::new((96. * a.cos()).floor() as i32, 75, (96. * a.sin()).floor() as i32) }) }
/// 已經在外島了。主島半徑一百多格，外島在一千格外
fn away(p: BlockPos) -> bool { flat(p, BlockPos::new(0, 0, 0)) > 300. }
/// 站在這裡丟珍珠：跟折躍門一樣高、正對著、離 3 到 6 格。斜的會打到上下的基岩
fn aims(p: BlockPos, gate: BlockPos) -> bool { let d = p - gate; d.y == -1 && (d.x == 0 && (3..=6).contains(&d.z.abs()) || d.z == 0 && (3..=6).contains(&d.x.abs())) }
fn flat(p: BlockPos, q: BlockPos) -> f64 { ((p.x - q.x) as f64).hypot((p.z - q.z) as f64) }
/// 四周 far 個區塊內的紫珀塊，近的在前。只有終界城有
fn purpur(chunks: &ChunkStorage, me: BlockPos, far: i32) -> Vec<BlockPos> {
    let low = chunks.min_y();
    let ours = |s: BlockState| matches!(BlockKind::from(s), BlockKind::PurpurBlock | BlockKind::PurpurPillar);
    let mut all = vec![];
    for a in -far..=far { for b in -far..=far {
        let at = ChunkPos::new((me.x >> 4) + a, (me.z >> 4) + b);
        let Some(chunk) = chunks.get(&at) else { continue };
        let chunk = chunk.read();
        for (n, s) in chunk.sections.iter().enumerate() {
            if matches!(s.states.palette, Palette::SingleValue(_)) { continue; }
            let y = low + n as i32 * 16;
            all.extend((0..16u8).flat_map(|x| (0..16u8).flat_map(move |z| (y..y + 16).map(move |y| (x, y, z)))).filter(|&(x, y, z)| chunk.get_block_state(&ChunkBlockPos::new(x, y, z), low).is_some_and(ours)).map(|(x, y, z)| BlockPos::new(at.x * 16 + x as i32, y, at.z * 16 + z as i32)));
        }
    } }
    all.sort_by_key(|p| p.distance_squared_to(me));
    all
}
/// 展示框裡的鞘翅
fn prize(bot: &Client) -> azalea::Result<Option<EntityRef>> { Ok(see::near::<With<ItemFrame>>(bot)?.into_iter().find(|e| e.get_component::<ItemFrameItem>().is_some_and(|i| i.0.kind() == ItemKind::Elytra))) }

/// 往 aim 走到 done 說可以的地方，沒有路就搭橋。血掉太多或有怪物靠近就停下來
async fn walk(bot: &Client, aim: BlockPos, done: impl Fn(BlockPos) -> bool) -> Try {
    let chunks = bot.world()?.read().chunks.clone();
    let path = dragon::route(&chunks, see::block_at(bot.position()?), aim, done, trek::blocks(bot)?).ok_or("找不到路")?;
    let hp = bot.health()?;
    let watch = || -> Try { if bot.health()? < hp - 2.5 { Err(act::DISTURBED.into()) } else { Ok(()) } };
    trek::follow(bot, &path, &watch).await
}
/// 路上先顧命：血少就圍起來補，有怪物靠近就打，搭橋的方塊不夠就挖腳邊的終界石
async fn care(bot: &Client) -> Try {
    let most = *crate::MOST.lock().unwrap();
    if bot.health()? <= 0. { return Err("死了".into()); }
    if bot.health()? < most * 0.35 { return Err("太危險，先回家".into()); }
    if bot.health()? < most * 0.6 { act::shell(bot, see::block_at(bot.position()?), 0).await?; act::mend(bot).await?; }
    let me = bot.position()?;
    if let Some(p) = see::foes(bot)?.into_iter().filter_map(|(e, _)| e.position().ok()).find(|p| p.distance_to(me) < 4.) { let _ = act::fight(bot, see::block_at(p)).await; }
    if bot.hunger()?.food <= 14 { act::eat(bot).await?; }
    if trek::blocks(bot)? < 40 {
        let me = see::block_at(bot.position()?);
        // 底下還有一層的才挖，挖了也不會掉下去
        for (x, z) in (-3..=3).flat_map(|x| (-3..=3).map(move |z| (x, z))).filter(|c| *c != (0, 0)) {
            let p = me + BlockPos::new(x, -1, z);
            if [p, p.down(1), p.down(2)].iter().all(|&q| act::block(bot, q).is_ok_and(|s| BlockKind::from(s) == BlockKind::EndStone)) && act::aim(bot, p, false)?.is_some() { act::break_block(bot, p).await?; }
        }
        for _ in 0..40 { act::fetch(bot, &see::Fence::default(), |k| k == ItemKind::EndStone)?; bot.wait_ticks(1).await; }
        act::press(bot, (None, false));
    }
    Ok(())
}
/// 已經在終界、龍已經倒了：找折躍門、丟珍珠過去、找終界城、拿鞘翅。不管怎樣結束，外面都會傳送回家
pub async fn fetch(bot: &Client, until: Instant) -> Try {
    if act::count(bot, &ItemKind::EnderPearl.into())? < 2 { return Err("去外島要兩顆終界珍珠".into()); }
    let (mut fails, mut crossed, mut turn) = (0, false, 0f64);
    let mut stale: Vec<BlockPos> = vec![];
    loop {
        if Instant::now() > until { return Err("時間到了，還沒拿到鞘翅".into()); }
        if fails >= 25 { return Err("一直走不動".into()); }
        care(bot).await?;
        let me = see::block_at(bot.position()?);
        crossed |= away(me);
        let step = async {
            if !crossed {
                let gate = { let world = bot.world()?; let world = world.read(); gates().into_iter().filter(|&g| world.get_block_state(g).is_some_and(|s| BlockKind::from(s) == BlockKind::EndGateway)).min_by_key(|g| g.distance_squared_to(me)) };
                // 先走到島中間，才看得到一整圈
                let mid = BlockPos::new(0, me.y, 0);
                let Some(gate) = gate else {
                    if flat(me, mid) <= 24. { return Err("看不到折躍門，龍可能還在".into()); }
                    let near = (flat(me, mid) - 20.).max(20.);
                    return walk(bot, mid, |p| flat(p, mid) <= near).await.map(|_| false);
                };
                if flat(me, gate) > 28. { let near = flat(me, gate) - 20.; return walk(bot, gate, |p| flat(p, gate) <= near).await.map(|_| false); }
                if !aims(me, gate) { return walk(bot, gate, |p| aims(p, gate)).await.map(|_| false); }
                act::halt(bot, me).await?;
                bot.hold(ItemKind::EnderPearl)?;
                act::face(bot, gate.center()).await?;
                act::use_held(bot)?;
                for _ in 0..200 { bot.wait_ticks(1).await; crossed = away(see::block_at(bot.position()?)); if crossed { break; } }
                if !crossed { return Err("珍珠沒有丟進折躍門".into()); }
                hell::arrive(bot).await?;
                println!("        到外島了");
                return Ok(false);
            }
            if let Some(e) = prize(bot)? {
                let at = see::block_at(e.position()?);
                if flat(me, at) > 24. { let near = flat(me, at) - 20.; return walk(bot, at, |p| flat(p, at) <= near).await.map(|_| false); }
                if me.distance_squared_to(at) > 6 { return walk(bot, at, |p| p.distance_squared_to(at) <= 6).await.map(|_| false); }
                act::halt(bot, me).await?;
                act::face(bot, e.position()?).await?;
                e.attack();
                for _ in 0..60 { act::fetch(bot, &see::Fence::default(), |k| k == ItemKind::Elytra)?; bot.wait_ticks(1).await; if act::count(bot, &ItemKind::Elytra.into())? > 0 { return Ok(true); } }
                return Err("鞘翅沒撿到".into());
            }
            let city = { let world = bot.world()?; let world = world.read(); purpur(&world.chunks, me, 8).into_iter().find(|p| stale.iter().all(|s| flat(*s, *p) > 64.)) };
            if let Some(c) = city {
                println!("        看到終界城，在 {} {} {}", c.x, c.y, c.z);
                if flat(me, c) <= 12. { stale.push(c); return Ok(false); } // 走到了還看不到鞘翅，這附近沒有船
                let near = (flat(me, c) - 20.).max(10.);
                return walk(bot, c, |p| flat(p, c) <= near).await.map(|_| false);
            }
            // 往外走，走不通就偏一點
            let out = (me.z as f64).atan2(me.x as f64) + turn;
            let aim = BlockPos::new(me.x + (out.cos() * 32.) as i32, me.y, me.z + (out.sin() * 32.) as i32);
            walk(bot, aim, |p| flat(p, aim) <= 12.).await.map(|_| false)
        };
        match tokio::time::timeout(Duration::from_secs(180), step).await {
            Ok(Ok(true)) => { crate::will::mark("wings"); crate::mood::tell(bot, "我拿到鞘翅了！".into()); return Ok(()); }
            Ok(Ok(false)) => fails = 0,
            Ok(Err(e)) => { if e.to_string() != act::DISTURBED { println!("        {e}"); fails += 1; turn += if fails % 2 == 0 { 0.8 } else { -0.4 }; } }
            Err(_) => { println!("        這一步做太久"); fails += 1; }
        }
        blaze::still(bot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use azalea::entity::LookDirection;
    #[test]
    fn has_a_fixed_place_in_the_tick() {
        use azalea::ecs::schedule::{LogLevel, ScheduleBuildSettings};
        // 自己加的系統跟遊戲的動作改同一個東西，先後不固定的話，每次飛的結果都不一樣。回傳哪些先後不固定
        let loose = |ours: &[fn(&mut App)]| {
            let mut app = App::new();
            app.add_plugins((azalea::physics::PhysicsPlugin, azalea::movement::MovementPlugin));
            for add in ours { add(&mut app); }
            app.edit_schedule(GameTick, |s| { s.set_build_settings(ScheduleBuildSettings { ambiguity_detection: LogLevel::Error, ..Default::default() }); });
            app.world_mut().schedule_scope(GameTick, |w, s| match s.initialize(w) { Ok(_) => String::new(), Err(e) => e.to_string(s.graph(), w) })
        };
        // 函式庫自己有兩組，不是我們的
        let bad = loose(&[crate::swim::plugin, plugin]);
        assert!(!bad.contains("thrust") && !bad.contains("paddle"), "{bad}");
        // 沒排好的真的抓得到
        assert!(loose(&[crate::swim::plugin, |app| { app.add_systems(GameTick, thrust.in_set(azalea::physics::PhysicsSystems).before(azalea::physics::ai_step)); }]).contains("thrust"));
    }
    /// 遊戲的滑翔公式，跟 Azalea 的一樣
    fn soar(v: Vec3, pitch: f32, look: Vec3) -> Vec3 {
        let (lean, flat, speed) = ((pitch as f64).to_radians(), look.x.hypot(look.z), v.x.hypot(v.z));
        let lift = lean.cos().powi(2);
        let mut m = v;
        m.y += 0.08 * (-1. + lift * 0.75);
        if m.y < 0. { let c = m.y * -0.1 * lift; m += Vec3::new(look.x * c / flat, c, look.z * c / flat); }
        if lean < 0. { let c = speed * -lean.sin() * 0.04; m += Vec3::new(-look.x * c / flat, c * 3.2, -look.z * c / flat); }
        m += Vec3::new((look.x / flat * speed - m.x) * 0.1, 0., (look.z / flat * speed - m.z) * 0.1);
        Vec3::new(m.x * 0.99, m.y * 0.98, m.z * 0.99)
    }
    /// 從地上起飛，不同的遠近、方向和地形：都到得了，煙火夠用，落地夠慢不會受傷
    #[test]
    fn lands_softly_near_the_goal() {
        let hills: [fn(f64, f64) -> f64; 6] = [|x, z| 64. + 30. * ((x + z) / 25.).sin().abs(), |x, _| if (180.0..199.).contains(&x) { 124. } else { 64. }, |_, _| 64., |x, z| 84. + 20. * ((x + z) / 90.).sin(), |x, _| if x > 150. { 120. } else { 64. }, |x, _| if x > 100. { 64. } else { 130. }];
        for ground in hills { for far in [200., 260., 400., 900., 2000., 4000.] { for turn in [0f64, 77., 200.] {
            let goal = Vec3::new(far * turn.to_radians().cos(), 0., far * turn.to_radians().sin());
            let goal = Vec3::new(goal.x, ground(goal.x, goal.z), goal.z);
            let (mut at, mut v) = (Vec3::new(0., ground(0., 0.) + 1.2, 0.), Vec3::new(0., -0.1, 0.));
            let (mut pilot, mut push, mut next, mut used, mut t) = (Pilot::default(), 0, 0, 0, 0);
            while at.y > ground(at.x, at.z) {
                let d = (goal.x - at.x).hypot(goal.z - at.z).max(1.);
                let low = (0..=10).map(|n| ground(at.x + (goal.x - at.x) / d * n as f64 * 4., at.z + (goal.z - at.z) / d * n as f64 * 4.)).fold(0., f64::max);
                let k = pilot.steer(at, v, goal, low);
                if k.rocket && t >= next { (push, next, used) = (BURN, t + 30, used + 1); }
                let look = view_vector(LookDirection::new(k.yaw, k.pitch));
                if push > 0 { v = pushed(v, look); push -= 1; }
                v = soar(v, k.pitch, look);
                let was = at;
                at += v;
                t += 1;
                assert!(at.y > ground(at.x, at.z) || was.y > ground(at.x, at.z) - 1., "{far} {turn} 撞到山壁 {at:?}");
                assert!(t < 20 * 400, "{far} {turn} 一直沒有落地");
            }
            let miss = (goal.x - at.x).hypot(goal.z - at.z);
            assert!(miss < 10., "{far} {turn} 差 {miss:.0} 格");
            assert!(v.y > -0.5, "{far} {turn} 掉太快 {:.2}", v.y);
            assert!(used as f64 <= 3. + far / 300., "{far} {turn} 用了 {used} 支");
        } } }
    }
    /// 越遠要越多耐久和煙火；煙火推的力道照遊戲的公式
    #[test]
    fn takes_enough_for_the_way() {
        assert_eq!([needs(200.), needs(700.), needs(4000.)], [(70, 4), (95, 6), (260, 15)]);
        let v = pushed(Vec3::new(0.2, -0.4, 0.), Vec3::new(1., 0., 0.));
        assert!((v.x - 0.95).abs() < 1e-9 && (v.y + 0.2).abs() < 1e-9, "{v:?}");
        assert!(!away(BlockPos::new(96, 75, 0)) && !away(BlockPos::new(100, 49, 0)) && away(BlockPos::new(-800, 60, 700)));
    }
    /// 折躍門的位置跟遊戲一樣，在離中間 96 格的一圈上
    #[test]
    fn gates_stand_in_a_ring() {
        let all = gates();
        assert_eq!(all[0], BlockPos::new(96, 75, 0));
        for g in all { assert!((94.0..=97.5).contains(&(g.x as f64).hypot(g.z as f64)), "{g:?}"); }
        for (i, a) in all.iter().enumerate() { for b in &all[..i] { assert!(flat(*a, *b) > 25., "{a:?} {b:?}"); } }
    }
    /// 折躍門上下都是基岩，只有正對著、一樣高的地方丟得進去
    #[test]
    fn throws_straight_through_the_gap() {
        let g = BlockPos::new(96, 75, 0);
        for (p, ok) in [((92, 74, 0), true), ((96, 74, 6), true), ((99, 74, 0), true), ((94, 74, 0), false), ((92, 74, 1), false), ((92, 73, 0), false), ((92, 75, 0), false), ((89, 74, 0), false), ((96, 74, 7), false), ((96, 74, 2), false)] { assert_eq!(aims(BlockPos::new(p.0, p.1, p.2), g), ok, "{p:?}"); }
        // 眼睛在門的中間偏上一點，珍珠飛 6 格掉不到半格，都在那一格的洞裡
        let (mut y, mut v, mut x) = (74. + 1.62 - 0.1, (75.5 - (74. + 1.62)) / 6. * 1.5, 0.);
        while x < 5.5 { x += 1.5; y += v; v = v * 0.99 - 0.03; assert!((75.0..76.).contains(&y), "{x} {y}"); }
    }
}
