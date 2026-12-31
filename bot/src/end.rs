//! 去終界：丟終界之眼看牠往哪邊飛，走過去再丟，兩條線交叉的地方就是要塞。挖下去找到傳送門，補滿 12 顆進去。
//! 什麼時候去見 will.rs，也可以用 menu end 或 dragon 叫。end 在終界只看一眼就回來，dragon 會打龍，見 dragon.rs
use crate::{act::{self, Try}, blaze, boxes, dig, go::{self, Rules}, hell, mood, nether, see::{self, Fence}, stock, trek};
use azalea::block::properties::Eye;
use azalea::ecs::query::Without;
use azalea::entity::LocalEntity;
use azalea::prelude::*;
use azalea::registry::builtin::{BlockKind, EntityKind, ItemKind};
use azalea::{BlockPos, Vec3, WalkDirection};
use std::f64::consts::PI;
use std::time::{Duration, Instant};

/// 丟過的終界之眼，下一趟接著算。前兩個是在哪裡丟的，後兩個是往哪邊飛；「here」是要塞就在這裡
const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/eyes.txt");
/// 眼睛一次最多飛這麼遠。比這個近就停下來，表示要塞就在牠停的地方
const FLY: f64 = 12.;
/// 傳送門要幾顆
const FRAMES: usize = 12;

/// 人在終界嗎
pub fn inside(bot: &Client) -> azalea::Result<bool> { Ok(bot.world_name()?.to_string().ends_with("the_end")) }

/// 丟了一顆：在哪裡丟、往哪邊飛（長度是 1）。here 是牠停在那裡，那裡就是要塞
#[derive(Clone, Copy, Debug, PartialEq)]
struct Throw { at: (f64, f64), way: (f64, f64), here: bool }
/// 接下來要做的
#[derive(Clone, Copy, Debug, PartialEq)]
enum Next { Throw, /** 往幾度走幾格，東邊是 0 */ Walk(f64, f64), /** 要塞在這個座標底下 */ Dig(i32, i32) }

/// 每次丟的方向合起來看，要塞大概在哪裡。只有一條線、或都差不多同方向，就算不出來。
/// 從最後丟的地方往牠飛的方向，遠近都試，跟每一次的方向越合的算越重，取平均。
/// 試過只用兩條線的交叉點：快到的時候幾條線差不多平行，差半度就會在附近來回丟十幾顆
fn cross(all: &[Throw]) -> Option<(f64, f64)> {
    let angle = |t: &Throw| t.way.1.atan2(t.way.0);
    let off = |a: f64, b: f64| ((a - b + 3. * PI).rem_euclid(2. * PI) - PI).abs();
    let b = all.last()?;
    if !all.iter().any(|t| off(angle(t), angle(b)) > 0.01) { return None; }
    let mut tries = vec![];
    let mut far = FLY * 0.8;
    while far < 6000. {
        for turn in [-0.5f64, 0., 0.5] {
            let way = angle(b) + turn.to_radians();
            let (x, z) = (b.at.0 + way.cos() * far, b.at.1 + way.sin() * far);
            tries.push((all.iter().map(|t| off((z - t.at.1).atan2(x - t.at.0), angle(t)).min(0.1).powi(2)).sum::<f64>(), x, z, far));
        }
        far *= 1.04;
    }
    let best = tries.iter().map(|t| t.0).fold(f64::MAX, f64::min);
    let (mut sum, mut at) = (0., (0., 0.));
    for (miss, x, z, far) in tries {
        let k = (-(miss - best) / 2. / 0.3f64.to_radians().powi(2)).exp() * far;
        (sum, at) = (sum + k, (at.0 + k * x, at.1 + k * z));
    }
    Some((at.0 / sum, at.1 / sum))
}
/// 一段最多走幾格
const LEG: f64 = 24.;
/// 丟過這些、現在站在 me，接下來做什麼。眼睛會壞，所以不要一直丟：還很遠就走完剩下的四分之三再丟，近了就走到算出來的地方再丟
fn next(all: &[Throw], me: (f64, f64)) -> Next {
    let Some(b) = all.last() else { return Next::Throw };
    let toward = |x: f64, z: f64| Next::Walk((z - me.1).atan2(x - me.0).to_degrees(), (x - me.0).hypot(z - me.1).min(LEG));
    if b.here {
        // 眼睛指的是那個區塊的角落，要塞的第一座樓梯在往裡面 2 到 6 格
        let stairs = [b.at.0, b.at.1].map(|v| (v / 16.).round() as i32 * 16 + 4);
        let (x, z) = (stairs[0] as f64 + 0.5, stairs[1] as f64 + 0.5);
        return if (x - me.0).hypot(z - me.1) < 12. { Next::Dig(stairs[0], stairs[1]) } else { toward(x, z) };
    }
    let went = (me.0 - b.at.0).hypot(me.1 - b.at.1);
    match cross(all) {
        Some(t) => {
            let far = (t.0 - b.at.0).hypot(t.1 - b.at.1);
            if (t.0 - me.0).hypot(t.1 - me.1) < 6. || far > 400. && went >= far * 0.75 { Next::Throw } else { toward(t.0, t.1) }
        }
        // 只有一條線：斜著走一段，角度才會不一樣
        None => if went >= 240. { Next::Throw } else { Next::Walk(b.way.1.atan2(b.way.0).to_degrees() + 35., LEG) },
    }
}
fn load() -> Vec<Throw> {
    std::fs::read_to_string(FILE).unwrap_or_default().lines().filter_map(|l| {
        let v: Vec<f64> = l.split_whitespace().take(4).filter_map(|n| n.parse().ok()).collect();
        let &[a, b, c, d] = &v[..] else { return None };
        Some(Throw { at: (a, b), way: (c, d), here: l.ends_with("here") })
    }).collect()
}
fn save(all: &[Throw]) {
    let text: String = all.iter().map(|t| format!("{:.3} {:.3} {:.6} {:.6}{}\n", t.at.0, t.at.1, t.way.0, t.way.1, if t.here { " here" } else { "" })).collect();
    if let Err(e) = crate::trial::save(FILE, text) { println!("        記不下來：{e}"); }
}

/// 這趟進去以後要打龍，不只看一眼
pub static FIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 這趟進去以後要去外島拿鞘翅
pub static WINGS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 從家出發，最多 minutes 分鐘。東西已經放好了才叫，不管怎樣結束，外面都會傳送回家
pub async fn trip(bot: &Client, all: &[Option<BlockPos>], minutes: u64) -> Try {
    let (fight, wings) = (FIGHT.load(std::sync::atomic::Ordering::Relaxed), WINGS.load(std::sync::atomic::Ordering::Relaxed));
    let until = Instant::now() + Duration::from_secs(minutes * 60);
    let eye = ItemKind::EnderEye;
    // 箱子裡的眼睛都帶著，不夠 12 顆就用烈焰棒和珍珠做，多做幾顆找路用
    for (k, slots) in [("ender_eye", 2), ("blaze_rod", 1), ("ender_pearl", 2)] { if boxes::holds(k) > 0 { boxes::some(bot, all, k, slots).await?; } }
    let bag = stock::bag(bot)?;
    let has = |k: &str| bag.get(k).copied().unwrap_or(0);
    // 去外島要留兩顆珍珠，多帶一顆防丟歪
    let more = (has("ender_pearl") - if wings { 3 } else { 0 }).max(0).min(has("blaze_rod") * 2 + has("blaze_powder"));
    if more > 0 { println!("        做 {more} 顆終界之眼"); stock::make(bot, "ender_eye", more).await?; }
    let n = act::count(bot, &eye.into())?;
    println!("        帶了 {n} 顆終界之眼");
    if n < 3 { return Err("終界之眼不到 3 顆，先用 rods 和 pearls 去拿材料".into()); }
    if !act::strong(bot)? { return Err("沒有好的劍，不去".into()); }
    if trek::blocks(bot)? < 100 || act::count(bot, &act::food())? < 16 { return Err("要帶 100 塊土或石頭，和 16 份食物".into()); }
    if fight { crate::dragon::ready(bot)?; }
    crate::build::leave(bot).await?;
    let fence = Fence { farms: crate::farm::load(), ..Default::default() };
    crate::build::go_out(bot, &fence).await?;
    find(bot, &fence, until).await?;
    enter(bot, until).await?;
    crate::will::mark("end");
    if fight { crate::dragon::slay(bot, until).await } else if wings { crate::wings::fetch(bot, until).await } else { peek(bot).await }
}

/// 走到要塞上面，再挖到看得見石磚
async fn find(bot: &Client, fence: &Fence, until: Instant) -> Try {
    let mut all = load();
    let (mut skew, mut left, mut marks) = (0f64, 0, vec![]);
    let (mut fails, mut lost) = (0, 0);
    loop {
        if Instant::now() > until { return Err("時間到了，還沒走到要塞".into()); }
        care(bot, fence).await?;
        let me = bot.position()?;
        match next(&all, (me.x, me.z)) {
            Next::Throw => match throw(bot, fence).await {
                Ok(t) => { lost = 0; println!("        {}", if t.here { format!("要塞就在 {:.0} {:.0} 底下", t.at.0, t.at.1) } else { format!("眼睛往 {:.0} 度飛", t.way.1.atan2(t.way.0).to_degrees()) }); all.push(t); save(&all); if let Some(c) = cross(&all) && !t.here { println!("        算起來要塞在 {:.0} {:.0} 附近", c.0, c.1); } }
                Err(e) => { println!("        {e}"); lost += 1; if lost > 2 { return Err(e); } }
            },
            Next::Walk(way, far) => {
                // 走了 6 段還沒離開這附近，就是被湖或山擋住，偏 90 度走 6 段再說
                if left > 0 { left -= 1; } else { skew = 0.; }
                marks.push(me);
                if marks.len() > 6 { let old = marks.remove(0); if old.horizontal_distance_squared_to(me) < 900. && left == 0 { skew = if fails % 2 == 0 { 90. } else { -90. }; (left, fails) = (6, fails + 1); println!("        繞不過去，換一邊走"); } }
                if fails > 12 { return Err("一直繞不過去".into()); }
                if let Err(e) = go::patrol(bot, fence, way + skew, far, 0.).await { println!("        {e}"); bot.wait_ticks(10).await; }
            }
            Next::Dig(x, z) => return sink(bot, fence, BlockPos::new(x, see::block_at(me).y, z), until).await,
        }
    }
}
/// 路上先保命：精英怪靠近就跑，血少就圍起來補，有怪物靠近就打
async fn care(bot: &Client, fence: &Fence) -> Try {
    for _ in 0..20 {
        if bot.health()? <= 0. { return Err("死了".into()); }
        let near = act::menace(bot, act::WARY)?;
        if !near.is_empty() {
            if bot.health()? < *crate::MOST.lock().unwrap() * 0.5 { return Err("太危險，先回家".into()); }
            println!("        有精英怪，繞開");
            go::flee(bot, fence, &near, 24.).await?;
            continue;
        }
        let me = bot.position()?;
        let foe = see::foes(bot)?.into_iter().filter_map(|(e, _)| e.position().ok()).find(|p| p.distance_to(me) < 4.);
        if let Some(p) = foe { if act::fight(bot, see::block_at(p)).await.is_err() { bot.wait_ticks(5).await; } continue; }
        if bot.health()? < *crate::MOST.lock().unwrap() * 0.6 { act::shell(bot, see::block_at(me), 0).await?; act::mend(bot).await?; continue; }
        if bot.hunger()?.food <= 14 { act::eat(bot).await?; }
        return Ok(());
    }
    Err("一直有怪物".into())
}
/// 往天上丟一顆，看牠往哪邊飛，再把掉下來的撿回來
async fn throw(bot: &Client, fence: &Fence) -> Try<Throw> {
    let me = see::block_at(bot.position()?);
    act::halt(bot, me).await?;
    let from = bot.position()?;
    bot.hold(ItemKind::EnderEye)?;
    let yaw = bot.direction()?.y_rot();
    bot.set_direction(yaw, -60.);
    bot.wait_ticks(3).await;
    act::use_held(bot)?;
    let mut path: Vec<Vec3> = vec![];
    for t in 0..120 {
        bot.wait_ticks(1).await;
        let eye = see::near::<Without<LocalEntity>>(bot)?.into_iter().find(|e| e.kind().is_ok_and(|k| k == EntityKind::EyeOfEnder) && e.position().is_ok_and(|p| p.distance_to(from) < 40.));
        match eye { Some(e) => path.push(e.position()?), None if !path.is_empty() || t > 40 => break, None => {} }
    }
    let t = read((from.x, from.z), &path.iter().map(|p| (p.x, p.z)).collect::<Vec<_>>()).ok_or("看不出眼睛往哪邊飛")?;
    // 五次有四次會掉下來，撿得到就撿
    bot.wait_ticks(20).await;
    let drop = see::near::<azalea::ecs::query::With<azalea::entity::metadata::Item>>(bot)?.into_iter().filter(|e| e.get_component::<azalea::entity::metadata::ItemItem>().is_some_and(|i| i.0.kind() == ItemKind::EnderEye)).find_map(|e| e.position().ok()).filter(|p| p.distance_to(from) < 32.);
    match drop { Some(p) => if let Err(e) = go::chase(bot, fence, see::block_at(p), 24).await { println!("        眼睛撿不回來：{e}"); }, None => println!("        眼睛壞了，剩 {} 顆", act::count(bot, &ItemKind::EnderEye.into())?) }
    Ok(t)
}
/// 從丟出去的地方和飛過的地方，算往哪邊飛。飛不到 FLY 就停下來的話，要塞就在那裡
fn read(from: (f64, f64), path: &[(f64, f64)]) -> Option<Throw> {
    let end = *path.last()?;
    let (dx, dz) = (end.0 - from.0, end.1 - from.1);
    let far = dx.hypot(dz);
    if path.len() >= 20 && far < FLY * 0.8 { return Some(Throw { at: end, way: (0., 0.), here: true }); }
    (far > 2.).then(|| Throw { at: from, way: (dx / far, dz / far), here: false })
}
/// 往下挖，挖到看得見要塞的石磚
async fn sink(bot: &Client, fence: &Fence, top: BlockPos, until: Instant) -> Try {
    println!("        從 {} {} 附近往下挖，找要塞", top.x, top.z);
    nether::down(bot, fence).await?;
    let mut fails = 0;
    while Instant::now() < until {
        if blaze::seen(bot)? { return Ok(()); }
        let me = see::block_at(bot.position()?);
        if me.y < -50 { return Err("挖到底了，沒看到要塞".into()); }
        let path = {
            let world = bot.world()?;
            let world = world.read();
            let at = |p| world.get_block_state(p);
            shaft(at, me, top).ok_or("這裡挖不下去")?
        };
        let did = tokio::select! { d = async { for leg in path.chunks(dig::LEG as usize) { dig::bore(bot, leg, None).await?; } Ok(()) } => d, d = dig::alarm(bot) => d };
        act::press(bot, (None, false));
        if let Err(e) = did { println!("        {e}"); fails += 1; if fails > 8 { return Err("一直挖不下去".into()); } if dig::scary(&e) { dig::hide(bot).await?; } }
    }
    Err("時間到了，還沒挖到要塞".into())
}

/// 斜著挖到 stair 那一直排，再直直往下，一次 6 格
fn shaft(at: impl Fn(BlockPos) -> Option<azalea::block::BlockState>, me: BlockPos, stair: BlockPos) -> Option<Vec<go::Move>> {
    let far = nether::apart(me, stair);
    let near = (far - 4).max(1);
    go::seek(at, me, me, BlockPos::new(stair.x, me.y - 6, stair.z), |p| if far > 1 { nether::apart(p, stair) <= near && p.y < me.y } else { p.y <= me.y - 6 && nether::apart(p, stair) <= 3 }, &Rules { dig: far + 8, room: 8, cave: 30, mouth: 80, shun: &|at, p| nether::beside(at, p) })
}

/// 這個框放了眼睛沒
fn filled(bot: &Client, p: BlockPos) -> azalea::Result<bool> { Ok(act::block(bot, p)?.property::<Eye>() == Some(true)) }
/// 站在 p 的話，點得到 f 這個框嗎
fn reach(chunks: &azalea::world::ChunkStorage, p: BlockPos, f: BlockPos) -> bool { act::sight(chunks, p.center_bottom().up(1.62), 4.2, f, false).is_some() }
/// 站在 q 往傳送門中間走就會掉進去：比框高一格，離中間 3 格
fn step(q: BlockPos, hole: BlockPos) -> bool { nether::apart(q, hole) == 3 && q.y == hole.y + 1 }
/// 走一圈把 12 個框都放上眼睛，再跳進去
async fn open(bot: &Client, first: &[BlockPos], until: Instant) -> Try {
    let f = *first.first().ok_or("沒有框")?;
    println!("        看到終界傳送門了！在 {} {} {}", f.x, f.y, f.z);
    mood::tell(bot, "我找到終界傳送門了！".into());
    let mut bad: Vec<BlockPos> = vec![];
    let ring = loop {
        if Instant::now() > until { return Err("時間到了，傳送門還沒補滿".into()); }
        if bot.health()? < *crate::MOST.lock().unwrap() * 0.4 { return Err("太危險，先回家".into()); }
        // 旁邊的生怪磚會一直生蠹魚
        if let Some(at) = blaze::biter(bot)? { let _ = act::fight(bot, at).await; continue; }
        let world = bot.world()?.read().chunks.clone();
        let ring: Vec<BlockPos> = (-6..=6).flat_map(|x| (-6..=6).map(move |z| f + BlockPos::new(x, 0, z))).filter(|&p| world.get_block_state(p).is_some_and(|s| BlockKind::from(s) == BlockKind::EndPortalFrame)).collect();
        let mut empty = vec![];
        for &p in &ring { if !filled(bot, p)? { empty.push(p); } }
        if empty.is_empty() && ring.len() >= FRAMES { break ring; }
        let have = act::count(bot, &ItemKind::EnderEye.into())?;
        println!("        傳送門有 {} 個框，{} 個還沒放眼睛，身上有 {have} 顆", ring.len(), empty.len());
        if (have as usize) < empty.len() { return Err(format!("還差 {} 顆終界之眼", empty.len() - have as usize).into()); }
        let me = see::block_at(bot.position()?);
        let Some(&p) = empty.iter().filter(|p| !bad.contains(p)).min_by_key(|p| (!reach(&world, me, **p), p.distance_squared_to(me))) else { return Err("有框點不到".into()) };
        if !reach(&world, me, p) && let Err(e) = blaze::stroll(bot, p, |q| reach(&world, q, p)).await { println!("        {e}"); bad.push(p); continue; }
        act::halt(bot, see::block_at(bot.position()?)).await?;
        bot.hold(ItemKind::EnderEye)?;
        let Some(point) = act::aim(bot, p, false)? else { bad.push(p); continue };
        act::face(bot, point).await?;
        bot.block_interact(p);
        for _ in 0..10 { bot.wait_ticks(1).await; if filled(bot, p)? { break; } }
        if !filled(bot, p)? { bad.push(p); } else { bad.clear(); }
    };
    let mid = ring.iter().fold(Vec3::ZERO, |a, p| a + p.center()) * (1. / ring.len() as f64);
    println!("        傳送門開了，跳進去");
    // 從樓梯上到比框高的地方，再朝中間走，就掉進去了
    let hole = BlockPos::from(mid);
    blaze::stroll(bot, hole, |q| step(q, hole)).await?;
    let here = bot.world_name()?;
    for t in 0..200 {
        let (Ok(p), Ok(w)) = (bot.position(), bot.world_name()) else { break };
        if w != here { break; }
        let d = azalea::bot::direction_looking_at(p, Vec3::new(mid.x, p.y, mid.z));
        bot.set_direction(d.y_rot(), 0.);
        bot.walk(WalkDirection::Forward);
        bot.set_jumping(t > 40 && t % 10 < 5);
        bot.wait_ticks(1).await;
    }
    blaze::still(bot);
    if bot.world_name().is_ok_and(|w| w == here) { return Err("跳不進傳送門".into()); }
    hell::arrive(bot).await
}
/// 人已經在要塞裡：找到傳送門、補滿、跳進去
pub async fn enter(bot: &Client, until: Instant) -> Try { let frames = blaze::gate(bot, until).await?; open(bot, &frames, until).await }
/// 傳送門的房間照遊戲的樣子：從哪格到哪格填什麼，後面的蓋掉前面的。角落在 0 0 0，走路的地板在 y 1，門口在北邊。測試用的
pub fn room() -> Vec<([i32; 3], [i32; 3], &'static str)> {
    let mut all = vec![
        ([0, 0, 0], [10, 7, 15], "stone_bricks"), ([1, 1, 1], [9, 6, 14], "air"), ([4, 1, 0], [6, 3, 0], "air"),
        ([1, 1, 1], [2, 1, 4], "stone_bricks"), ([8, 1, 1], [9, 1, 4], "stone_bricks"), ([1, 1, 1], [1, 1, 3], "lava"), ([9, 1, 1], [9, 1, 3], "lava"),
        ([3, 1, 8], [7, 1, 12], "stone_bricks"), ([4, 1, 9], [6, 1, 11], "lava"),
        ([4, 1, 5], [6, 1, 7], "stone_bricks"), ([4, 2, 6], [6, 2, 7], "stone_bricks"), ([4, 3, 7], [6, 3, 7], "stone_bricks"),
    ];
    for (y, z) in [(1, 4), (2, 5), (3, 6)] { all.push(([4, y, z], [6, y, z], "stone_brick_stairs[facing=south]")); }
    all.push(([5, 3, 6], [5, 3, 6], "spawner"));
    // 框要朝著中間，12 顆都放好才會開
    for (a, b, k) in [([4, 3, 8], [6, 3, 8], "end_portal_frame[facing=south]"), ([4, 3, 12], [6, 3, 12], "end_portal_frame[facing=north]"), ([3, 3, 9], [3, 3, 11], "end_portal_frame[facing=east]"), ([7, 3, 9], [7, 3, 11], "end_portal_frame[facing=west]")] { all.push((a, b, k)); }
    all
}
/// 在終界看一眼：有沒有龍、幾個水晶、有沒有別人。不走動，不看終界使者的眼睛
async fn peek(bot: &Client) -> Try {
    println!("        到了 {}", bot.world_name()?.to_string());
    mood::tell(bot, "我到終界了！".into());
    let yaw = bot.direction()?.y_rot();
    bot.set_direction(yaw, 60.);
    bot.wait_ticks(60).await;
    let me = see::block_at(bot.position()?);
    let mut all = std::collections::BTreeMap::<String, u32>::new();
    for e in see::near::<Without<LocalEntity>>(bot)? {
        let (Ok(k), Ok(p)) = (e.kind(), e.position()) else { continue };
        *all.entry(k.to_string()).or_default() += 1;
        if k == EntityKind::EnderDragon { println!("        龍在 {:.0} {:.0} {:.0}，血 {:.0}", p.x, p.y, p.z, e.health().unwrap_or(0.)); }
        if k == EntityKind::EndCrystal { println!("        水晶在 {:.0} {:.0} {:.0}", p.x, p.y, p.z); }
    }
    println!("        站在 {} {} {}，血 {:.1}，看得到：{}", me.x, me.y, me.z, bot.health()?, if all.is_empty() { "沒有".into() } else { all.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join("、") });
    println!("        看完了，先回家");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// 要塞在 at 那個區塊的角落，照遊戲的規則飛：遠的飛 12 格，近的停在那裡
    fn fly(me: (f64, f64), at: (f64, f64)) -> Vec<(f64, f64)> {
        let (dx, dz) = (at.0 - me.0, at.1 - me.1);
        let far = dx.hypot(dz);
        let k = if far > FLY { FLY / far } else { 1. };
        (1..=60).map(|n| (me.0 + dx * k * (n as f64 / 30.).min(1.), me.1 + dz * k * (n as f64 / 30.).min(1.))).collect()
    }
    /// 從家走去找，24 格一段。要塞在 1280 到 2816 格外，四面八方都試
    #[test]
    fn finds_the_stronghold() {
        let (mut most, mut longest) = (0, 0f64);
        for k in 0..72 {
            let a = (k as f64 * 5.).to_radians();
            let far = 1280. + (k * 37 % 97) as f64 * 16.;
            let at = [far * a.cos(), far * a.sin()].map(|v| (v / 16.).round() * 16.);
            let (mut me, mut all, mut went) = ((-320., -60.), Vec::<Throw>::new(), 0.);
            let direct = (at[0] - me.0).hypot(at[1] - me.1);
            let dig = loop {
                match next(&all, me) {
                    Next::Throw => {
                        // 看到的方向最多差半度
                        let mut t = read(me, &fly(me, (at[0], at[1]))).unwrap();
                        let off = ((all.len() * 7 + k) % 11) as f64 / 10. - 0.5;
                        if !t.here { let w = t.way.1.atan2(t.way.0) + off.to_radians(); t.way = (w.cos(), w.sin()); }
                        all.push(t);
                    }
                    Next::Walk(w, f) => { me = (me.0 + f * w.to_radians().cos(), me.1 + f * w.to_radians().sin()); went += f; }
                    Next::Dig(x, z) => break (x, z),
                }
                assert!(all.len() < 16 && went < direct * 2., "{at:?} 丟了 {} 顆，走了 {went}", all.len());
            };
            assert_eq!(dig, (at[0] as i32 + 4, at[1] as i32 + 4));
            (most, longest) = (most.max(all.len()), longest.max(went / direct));
        }
        println!("最多丟 {most} 顆，最多走直線的 {longest:.2} 倍");
    }

    /// 傳送門的房間，角落在 0 30 0，走路的地板在 y 31
    fn room() -> HashMap<BlockPos, azalea::block::BlockState> {
        use azalea::block::{blocks, properties::{FacingCardinal, StairShape, TopBottom}};
        let mut all = HashMap::new();
        for (a, b, k) in super::room() {
            let s = match k.split('[').next().unwrap() {
                "stone_brick_stairs" => blocks::StoneBrickStairs { facing: FacingCardinal::South, half: TopBottom::Bottom, shape: StairShape::Straight, waterlogged: false }.into(),
                k => format!("minecraft:{k}").parse::<BlockKind>().unwrap().into(),
            };
            for x in a[0]..=b[0] { for y in a[1]..=b[1] { for z in a[2]..=b[2] { all.insert(BlockPos::new(x, y + 30, z), s); } } }
        }
        all
    }
    fn put(room: &HashMap<BlockPos, azalea::block::BlockState>) -> (azalea::world::PartialChunkStorage, azalea::world::ChunkStorage) {
        use azalea::world::{Chunk, ChunkStorage, PartialChunkStorage};
        let (mut near, mut chunks) = (PartialChunkStorage::default(), ChunkStorage::default());
        near.set(&azalea::core::position::ChunkPos::new(0, 0), Some(Chunk::default()), &mut chunks);
        for (&p, &s) in room { chunks.set_block_state(p, s); }
        (near, chunks)
    }
    /// 用物理引擎從樓梯頂往中間走，會掉進傳送門那三格寬的洞
    #[test]
    fn walks_into_the_portal() {
        use azalea::entity::LookDirection;
        use azalea::pathfinder::simulation::{SimulatedPlayerBundle, Simulation};
        let (_near, chunks) = put(&room());
        for x in 4..=6 {
            let mut sim = Simulation::new(chunks.clone(), SimulatedPlayerBundle::new(BlockPos::new(x, 34, 7).center_bottom()));
            let fell = (0..40).any(|_| {
                let p = sim.position();
                let mut e = sim.app.world_mut().entity_mut(sim.entity);
                e.insert(LookDirection::new(azalea::bot::direction_looking_at(p, Vec3::new(5.5, p.y, 10.5)).y_rot(), 0.));
                e.get_mut::<azalea::ClientMovementState>().unwrap().move_direction = WalkDirection::Forward;
                sim.tick();
                let p = sim.position();
                p.y < 33.7 && (4.0..7.).contains(&p.x) && (9.0..12.).contains(&p.z)
            });
            assert!(fell, "從 {x} 走過去沒掉進去：{:?}", sim.position());
        }
    }
    /// 從門口進來，每個框都有路走到點得到的地方，最後也上得去樓梯頂
    #[test]
    fn reaches_every_frame() {
        let room = room();
        let (_near, chunks) = put(&room);
        let at = |p: BlockPos| Some(room.get(&p).copied().unwrap_or(BlockKind::Stone.into()));
        let from = BlockPos::new(5, 31, 1);
        let rules = trek::Rules { blocks: 60, keep: &|_| false, shun: &|_| false, low: -58, high: trek::HIGH, soft: trek::brick };
        let frames: Vec<BlockPos> = room.iter().filter(|(_, s)| BlockKind::from(**s) == BlockKind::EndPortalFrame).map(|p| *p.0).collect();
        assert_eq!(frames.len(), FRAMES);
        for &f in &frames {
            let path = trek::plan(at, from, f, |q| reach(&chunks, q, f), &rules).unwrap_or_else(|| panic!("{f:?} 點不到"));
            assert!(path.iter().all(|s| s.dig.is_empty() && s.put.is_none() && !s.up), "{path:?}");
        }
        let hole = BlockPos::new(5, 33, 10);
        let path = trek::plan(at, from, hole, |q| step(q, hole), &rules).unwrap();
        assert!(path.iter().all(|s| s.put.is_none() && !s.up), "{path:?}");
        assert_eq!(path.last().unwrap().to.z, 7, "從樓梯那邊進去：{path:?}");
    }
    /// 斜著挖到樓梯那一排，再往下挖到看得見石磚，不會掉進岩漿
    #[test]
    fn digs_down_to_the_stairs() {
        let stair = BlockPos::new(20, 64, 20);
        let tower = |p: BlockPos| (18..=22).contains(&p.x) && (18..=22).contains(&p.z) && (0..=10).contains(&p.y);
        let mut air = std::collections::HashSet::new();
        for from in [BlockPos::new(0, 61, 0), BlockPos::new(20, 61, 20), BlockPos::new(38, 61, 12)] {
            air.clear();
            let mut me = from;
            for _ in 0..40 {
                let path = shaft(|p| Some(if p.y > 63 || air.contains(&p) || p == me || p == me.up(1) { BlockKind::Air } else if tower(p) { BlockKind::StoneBricks } else { BlockKind::Stone }.into()), me, stair).unwrap_or_else(|| panic!("從 {me:?} 挖不下去"));
                for m in path { air.extend(m.dig); air.insert(m.to); air.insert(m.to.up(1)); me = m.to; }
                if air.iter().any(|a| [(1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, -1, 0)].iter().any(|&(x, y, z)| tower(*a + BlockPos::new(x, y, z)))) { break; }
            }
            assert!(me.y <= 12 && nether::apart(me, stair) <= 4, "從 {from:?} 挖到 {me:?}");
        }
    }
}
