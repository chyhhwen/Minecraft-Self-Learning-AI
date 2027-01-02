//! 近身打架的腳步和膽量。
//! 腳步：玩家的手比怪物長大約 1.5 格，所以武器還沒好就退，讓牠搆不到，快好了才讓牠靠近。
//! 膽量：遇到精英怪先算打不打得贏，贏得了才打；打到一半不對再逃，照原本逃跑的方法
use crate::{act, see};
use azalea::block::BlockState;
use azalea::physics::collision::BlockWithShape;
use azalea::prelude::*;
use azalea::registry::builtin::BlockKind;
use azalea::{BlockPos, EntityRef, Vec3, WalkDirection};
use mc_self_learn::world::Kind;
use std::sync::{Mutex, atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed}};
use std::time::Instant;

/// 再過 LEAD tick 會離這麼近就退。怪物大約 1.4 格打得到人，多留的是網路慢的那幾 tick。
/// 這三個數字是在模擬裡試了十幾種挑的，見 footwork_takes_fewer_hits
const NEAR: f64 = 2.8;
const LEAD: f64 = 6.;
/// 還有這麼遠才跳砍。跳起來就退不快，會被跑得快的追上
pub const HOP: f64 = 2.9;
/// 這麼近就是被貼上了，退不開，冷卻的時候舉盾牌擋
pub const CAUGHT: f64 = 1.8;
/// 離這麼遠就打不到了，要靠過去
const REACH: f64 = 3.1;
/// 找對手找多遠
const RING: f64 = 7.;

/// 現在腳要做什麼。gap 是兩個人中心的水平距離，closing 是這一 tick 近了多少，left 是武器還要幾 tick
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step { Stay, Back, In }
pub fn foot(gap: f64, closing: f64, left: usize, archer: bool) -> Step {
    // 射箭的退開只會多挨幾箭，貼著打
    if archer { return if gap > 1.8 { Step::In } else { Step::Stay }; }
    if gap - closing.max(0.) * LEAD < NEAR { Step::Back } else if gap > REACH && closing < 0.05 && left <= 8 { Step::In } else { Step::Stay }
}
/// 面向 yaw 的時候按 way，會往哪邊走
fn heading(yaw: f32, way: WalkDirection) -> Vec3 {
    let turn = match way { WalkDirection::Backward => 180., WalkDirection::BackwardLeft => -135., WalkDirection::BackwardRight => 135., WalkDirection::Left => -90., WalkDirection::Right => 90., _ => 0. };
    let a = ((yaw + turn) as f64).to_radians();
    Vec3::new(-a.sin(), 0., a.cos())
}
/// 往這邊走 1.3 格都站得住：不會撞牆、掉下去、碰到岩漿、踩壞田
fn sure(at: impl Fn(BlockPos) -> Option<BlockState>, from: Vec3, to: Vec3) -> bool {
    let side = Vec3::new(-to.z, 0., to.x);
    [0.5, 0.9, 1.3].iter().flat_map(|&n| [-0.3, 0.3].map(move |k| (n, k))).all(|(n, k)| {
        let p = BlockPos::from(from.up(0.1) + to * n + side * k);
        let free = |p| at(p).is_some_and(|s| s.is_collision_shape_empty() && !crate::go::wet(s) && !crate::trek::lava(s) && !matches!(BlockKind::from(s), BlockKind::Fire | BlockKind::SoulFire | BlockKind::Cobweb | BlockKind::SweetBerryBush | BlockKind::Wheat));
        let firm = |p| at(p).is_some_and(|s| s.is_collision_shape_full() && !matches!(BlockKind::from(s), BlockKind::Cactus | BlockKind::MagmaBlock));
        free(p) && free(p.up(1)) && (firm(p.down(1)) || free(p.down(1)) && firm(p.down(2)))
    })
}
/// 照腳步要按哪個方向。正後方不行就斜著退，再不行就往旁邊閃；都不行是 None，站著打
pub fn keys(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, from: Vec3, yaw: f32, step: Step) -> Option<WalkDirection> {
    use WalkDirection::{Backward, BackwardLeft, BackwardRight, Forward, Left, Right};
    let all: &[WalkDirection] = match step { Step::Stay => return Some(WalkDirection::None), Step::In => &[Forward], Step::Back => &[Backward, BackwardLeft, BackwardRight, Left, Right] };
    all.iter().copied().find(|&w| sure(at, from, heading(yaw, w)))
}

/// 最近的對手，苦力怕不算。沒有藏在牆後面的才算
pub fn rival(bot: &Client) -> azalea::Result<Option<(EntityRef, Kind, Vec3)>> {
    let (me, eye) = (bot.position()?, bot.eye_position()?);
    let world = bot.world()?;
    for (foe, kind) in see::foes(bot)? {
        let (Ok(feet), Ok(size)) = (foe.position(), foe.dimensions()) else { continue };
        if feet.distance_to(me) > RING { break; }
        let world = world.read();
        if kind != Kind::Creeper && crate::magic::clear(|p| world.get_block_state(p), eye, feet.up(size.height as f64 / 2.)) { return Ok(Some((foe, kind, feet))); }
    }
    Ok(None)
}

/// 精英怪打中一下掉幾滴血。2027-01-01 穿著全套，被打死的那架一下掉 14 到 25 滴
const BLOW: f64 = 22.;
/// 實際打出來是算出來的幾成。算起來一秒 44，重播裡 17 架精英怪平均一秒只有 20：要走位、等冷卻、吃東西
const REAL: f64 = 0.45;
/// 退著打的時候，平均一秒還是會被打中幾下。模擬裡最多 0.05，精英怪還有技能，當成 3 倍
const LEAK: f64 = 0.15;
/// 在隧道裡沒地方退，會多挨幾下。真的量到：地底打一隻 75 滴血的精英殭屍，掉 20 滴；地面上打 83 滴的只掉 3 滴
const TIGHT: f64 = 1.8;
/// 每隻普通怪一秒大約多掉幾滴
const MOB: f64 = 0.3;
/// 最多同時打幾隻精英怪、旁邊幾隻普通怪。地面上有 18 隻一群的，不惹
const MANY: (usize, usize) = (3, 5);
/// 讀不到血量就當成這麼多
const TOUGH: f64 = 100.;
/// 開打要幾成血，剩幾成就收手
const BEGIN: f64 = 0.6;
/// 滿血 34 的時候是 13.6，還挨得住一下
const QUIT: f64 = 0.4;
/// 再打這麼幾秒就倒了的話，血少一點也打完。打起來不能傳送，逃跑不會比較安全
const DONE: (f64, f64) = (2.1, 0.25);

/// 決定敢不敢打要知道的
#[derive(Clone, Default, Debug)]
pub struct Odds {
    hp: f64, most: f64, food: u32,
    /** 裝備齊了 */ geared: bool,
    /** 一秒打多少 */ dps: f64,
    /** 過得來的精英怪各有幾滴血 */ elites: Vec<f64>,
    /** 過得來的普通怪有幾隻 */ pack: usize,
    /** 在地底，沒地方退 */ tight: bool,
    /** 打到一半，精英怪又多了 */ grew: bool,
}
/// 敢不敢打精英怪。on 是已經在打了：打起來不能傳送，所以血還夠就打完。
/// 真的發生過：隔著 19 格打一隻，旁邊 18 隻一起追來，被打死。所以一群的不打。
/// 又發生過：開打的時候只有一隻，中途來了第二隻，血從 71 掉到 24 才收手，逃不掉。所以多來一隻就重新算，打不贏趁血還多就走
pub fn dares(o: &Odds, on: bool) -> bool {
    let n = o.elites.len();
    if n == 0 || n > MANY.0 || !o.geared || o.pack > MANY.1 { return false; }
    let secs = o.elites.iter().sum::<f64>() / (o.dps * REAL).max(1.);
    // 一隻一隻打倒，所以平均挨 (n + 1) / 2 隻的打
    let hurt = LEAK * BLOW * (n + 1) as f64 / 2. * if o.tight { TIGHT } else { 1. } + MOB * o.pack as f64;
    let wins = o.hp - secs * hurt >= o.most * QUIT;
    if on { return secs <= DONE.0 && o.hp >= o.most * DONE.1 || o.hp >= o.most * QUIT && (wins || !o.grew); }
    o.hp >= o.most * BEGIN && o.food >= 8 && wins
}
/// 頭上四格內有石頭，就當成在隧道裡
fn hole(bot: &Client) -> azalea::Result<bool> {
    let me = see::block_at(bot.position()?);
    let world = bot.world()?;
    let world = world.read();
    Ok((2..=5).any(|n| world.get_block_state(me.up(n)).is_some_and(|s| see::solid(s) == Some(mc_self_learn::world::Block::Stone))))
}
/// 最近一次敢打是第幾 tick。隔 10 秒沒再看到就算打完了，下一隻重新想
static ON: AtomicU32 = AtomicU32::new(0);
/// 上次說敢打的時候有幾隻精英怪
static COUNT: AtomicUsize = AtomicUsize::new(0);
/// 上次算出來不打是第幾 tick，那時候的精英怪各有幾滴血
static SHY: Mutex<(u32, Vec<f64>)> = Mutex::new((0, vec![]));
/// 說了不打，這麼多 tick 內不改變主意
const FIRM: u32 = 200;
/// 剛說過不打的話，少看到一隻也當成還在。真的發生過：第三隻在邊邊走進走出，打、不打、打、不打換了六次
fn wary(now: &[f64], shy: &[f64], ago: u32) -> Vec<f64> { if ago < FIRM && !now.is_empty() && shy.len() > now.len() { shy.to_vec() } else { now.to_vec() } }
/// 附近有精英怪，而且敢打
pub fn nerve(bot: &Client) -> azalea::Result<bool> {
    let me = see::block_at(bot.position()?);
    let mut o = Odds { hp: bot.health()? as f64, most: *crate::MOST.lock().unwrap() as f64, food: bot.hunger()?.food, geared: act::armored(bot)?, dps: act::might(bot)?, tight: hole(bot)?, ..Default::default() };
    {
        let world = bot.world()?;
        for (e, _) in see::foes(bot)? {
            let Ok(p) = e.position() else { continue };
            if p.distance_to(me.center()) > act::HORDE { break; }
            let named = see::named(&e);
            let world = world.read();
            if !see::threat(|q| world.get_block_state(q).map(|s| if named { see::dry(s) } else { s }), me, see::block_at(p)) { continue; }
            if named { o.elites.push(e.health().ok().map(|h| h as f64).filter(|&h| h > 0.).unwrap_or(TOUGH)); } else { o.pack += 1; }
        }
    }
    let (last, tick) = (ON.load(Relaxed), crate::TICKS.load(Relaxed).max(1));
    let was = last > 0 && tick.saturating_sub(last) < 200;
    o.grew = was && o.elites.len() > COUNT.load(Relaxed);
    let mut now = dares(&o, was);
    {
        let mut shy = SHY.lock().unwrap();
        let ago = tick.saturating_sub(shy.0);
        if now && !was { now = dares(&Odds { elites: wary(&o.elites, &shy.1, ago), ..o.clone() }, false); }
        else if !now && !o.elites.is_empty() && (ago >= FIRM || o.elites.len() >= shy.1.len()) { *shy = (tick, o.elites.clone()); }
    }
    if now { COUNT.store(o.elites.len(), Relaxed); }
    ON.store(if now { tick } else { 0 }, Relaxed);
    if now != was { if now { println!("        敢打：精英怪 {} 隻，血一共 {:.0}，普通怪 {} 隻，我 {:.1}，一秒打 {:.0}", o.elites.len(), o.elites.iter().sum::<f64>(), o.pack, o.hp, o.dps); } else if !o.elites.is_empty() { println!("        不打了{}：精英怪 {} 隻，普通怪 {} 隻，血 {:.1}", if o.grew { "，又多來了精英怪" } else { "" }, o.elites.len(), o.pack, o.hp); } }
    Ok(now)
}
/// far 格內要躲的精英怪，近的在前。敢打的話就沒有要躲的
pub fn dread(bot: &Client, far: f64) -> azalea::Result<Vec<BlockPos>> {
    let all = act::menace(bot, far)?;
    Ok(if !all.is_empty() && nerve(bot)? { vec![] } else { all })
}

/// 正在打的這一架：對手、什麼時候開始、最後一次看到、兩邊的血
struct Bout { foe: EntityRef, elite: bool, kind: &'static str, begin: Instant, seen: Instant, /** 牠的血：一開始、現在 */ its: (f32, f32), /** 我的血：一開始、最低 */ mine: (f32, f32) }
static BOUT: Mutex<Option<Bout>> = Mutex::new(None);
/// 每一 tick 記一次兩邊的血。換了對手就算另一架
pub fn track(bot: &Client, foe: Option<&EntityRef>) {
    let Ok(hp) = bot.health() else { return };
    let mut now = BOUT.lock().unwrap();
    if let Some(b) = &mut *now { b.mine.1 = b.mine.1.min(hp); if let Ok(h) = b.foe.health() { b.its.1 = h; } }
    let Some(foe) = foe else { return };
    if let Some(b) = &mut *now && b.foe.id() == foe.id() { b.seen = Instant::now(); return; }
    let kind = foe.kind().map_or("那個東西", |k| crate::words::beast(k.to_str().trim_start_matches("minecraft:")));
    let its = foe.health().unwrap_or(0.);
    let old = now.replace(Bout { foe: foe.clone(), elite: see::named(foe), kind, begin: Instant::now(), seen: Instant::now(), its: (its, its), mine: (hp, hp) });
    drop(now);
    if let Some(b) = old { crate::trace::mark(&sum(&b, hp, false)); }
}
/// 這一架的結果，記在重播裡，之後才知道打得好不好：打倒幾隻、一架掉多少血
fn sum(b: &Bout, hp: f32, dead: bool) -> String { tell(b.elite, b.kind, b.seen.duration_since(b.begin).as_secs(), b.its, (b.mine.0, hp, b.mine.1), dead) }
fn tell(elite: bool, kind: &str, secs: u64, its: (f32, f32), mine: (f32, f32, f32), dead: bool) -> String {
    let end = if dead { "被打倒" } else if its.1 <= 0. { "打倒了" } else { "沒打完" };
    format!("打架：{}{kind}，{secs} 秒，牠 {:.0}→{:.0}，我 {:.0}→{:.0} 最低 {:.0}，{end}", if elite { "精英" } else { "" }, its.0, its.1.max(0.), mine.0, mine.1.max(0.), mine.2.max(0.))
}
/// 十秒沒再碰到就算打完了。死了馬上算
pub fn rest(bot: &Client, dead: bool) {
    let mut now = BOUT.lock().unwrap();
    if !now.as_ref().is_some_and(|b| dead || b.seen.elapsed().as_secs() >= 10) { return; }
    let Some(b) = now.take() else { return };
    drop(now);
    crate::trace::mark(&sum(&b, bot.health().unwrap_or(0.), dead));
}

/// 該主動上去打的：離多遠、站在哪格。敢打的精英怪 20 格內，普通怪 far 格內，都要看得到。旁邊有苦力怕就先不上
pub fn prey(bot: &Client, far: f64) -> azalea::Result<Option<(f64, BlockPos)>> {
    if act::creeper(bot)? { return Ok(None); }
    let (me, eye, brave) = (bot.position()?, bot.eye_position()?, nerve(bot)?);
    let world = bot.world()?;
    let mut all = vec![];
    for (foe, kind) in see::foes(bot)? {
        let (Ok(feet), Ok(size)) = (foe.position(), foe.dimensions()) else { continue };
        let (gap, elite) = (feet.distance_to(me), see::named(&foe));
        if gap > act::WARY { break; }
        if kind == Kind::Creeper || (feet.y - me.y).abs() > 4. || if elite { !brave } else { gap > far } { continue; }
        let world = world.read();
        if crate::magic::clear(|p| world.get_block_state(p), eye, feet.up(size.height as f64 / 2.)) { all.push((elite, gap, see::block_at(feet))); }
    }
    // 貼在旁邊的先打，再來是精英怪
    Ok(all.iter().find(|a| a.1 < 3.5).or(all.iter().find(|a| a.0)).or(all.first()).map(|a| (a.1, a.2)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::act::{Beat, beat};
    use azalea::core::position::ChunkPos;
    use azalea::entity::{Jumping, LookDirection, Physics};
    use azalea::pathfinder::simulation::{SimulatedPlayerBundle, Simulation};
    use azalea::physics::client_movement::ClientMovementState;
    use azalea::world::{Chunk, ChunkStorage, PartialChunkStorage};
    use azalea::bot::direction_looking_at;

    fn field(wall: bool) -> (PartialChunkStorage, ChunkStorage) {
        let (mut near, mut chunks) = (PartialChunkStorage::new(8), ChunkStorage::default());
        for x in 0..7 { for z in 0..7 { near.set(&ChunkPos::new(x, z), Some(Chunk::default()), &mut chunks); } }
        for x in 0..112 { for z in 0..112 { chunks.set_block_state(BlockPos::new(x, 69, z), BlockKind::GrassBlock.into()); if wall && ((x - 56i32).abs() == 7 || (z - 56i32).abs() == 7) { for y in 70..73 { chunks.set_block_state(BlockPos::new(x, y, z), BlockKind::Stone.into()); } } } }
        (near, chunks)
    }
    struct Mob { at: Vec3, push: Vec3, wait: i32, seen: std::collections::VecDeque<Vec3> }
    /// 打 60 秒，回傳打掉多少（站著一下算 2，跳砍算 3）、被打中幾下。怪物照原版追人和出手：身體往外 0.83 格碰得到人就打，一秒一下。
    /// 她看到的位置晚 3 tick。solid 是打不退的
    fn spar(chunks: &ChunkStorage, step: bool, speed: f64, n: usize, solid: bool, cool: usize) -> (i32, i32) {
        let mut sim = Simulation::new(chunks.clone(), SimulatedPlayerBundle::new(BlockPos::new(56, 70, 56).center_bottom()));
        for _ in 0..5 { sim.tick(); }
        let mut mobs: Vec<Mob> = (0..n).map(|k| { let at = Vec3::new(56.5 + 5., 70., 56.5 + k as f64 * 1.5); Mob { at, push: Vec3::ZERO, wait: 0, seen: [at; 3].into() } }).collect();
        let (mut left, mut leapt, mut hits, mut hurt, mut safe) = (0usize, false, 0, 0, 0);
        let mut last = 5.;
        for _ in 0..1200 {
            let me = sim.position();
            for m in &mut mobs {
                m.wait = (m.wait - 1).max(0);
                let d = Vec3::new(me.x - m.at.x, 0., me.z - m.at.z);
                let far = d.x.hypot(d.z);
                m.at += if m.push.x.hypot(m.push.z) > 0.05 { m.push } else if far > 0.8 { d * (speed / far) } else { Vec3::ZERO };
                m.push = m.push * 0.8;
                if m.wait == 0 && (me.x - m.at.x).abs() < 1.43 && (me.z - m.at.z).abs() < 1.43 && (me.y - m.at.y).abs() < 1.8 { m.wait = 20; if safe == 0 { hurt += 1; safe = 10; } }
                m.seen.push_back(m.at);
                m.seen.pop_front();
            }
            safe = (safe - 1i32).max(0);
            // 同一時間只跟最近的那隻打
            let gap = |p: Vec3| (p.x - me.x).hypot(p.z - me.z);
            let k = (0..n).min_by(|&a, &b| gap(mobs[a].seen[0]).total_cmp(&gap(mobs[b].seen[0]))).unwrap();
            let foe = mobs[k].seen[0];
            let look = direction_looking_at(me.up(1.62), foe.up(1.));
            let body = sim.component::<Physics>();
            let (ground, fall) = (body.on_ground(), body.velocity.y < 0. && body.fall_distance > 0.);
            // 伺服器用怪物真的位置算打不打得到
            let far = (gap(foe) - 0.25).max(0.);
            let was = std::mem::replace(&mut last, gap(foe));
            let next = if far < 3. { beat(left, ground, fall, !leapt && (!step || gap(foe) > HOP)) } else { Beat::Wait };
            if next == Beat::Hit && gap(mobs[k].at) - 0.3 < 3. {
                hits += 2 + !ground as i32; // 跳砍是 1.5 倍
                (left, leapt) = (cool, false);
                if !solid { let d = mobs[k].at - me; let l = d.x.hypot(d.z).max(0.1); mobs[k].push = Vec3::new(d.x / l, 0., d.z / l) * 0.4; }
            }
            if next == Beat::Jump { leapt = true; }
            let way = if step { keys(|p| chunks.get_block_state(p), me, look.y_rot(), foot(gap(foe), was - gap(foe), left, false)).unwrap_or_default() } else { WalkDirection::None };
            let mut e = sim.app.world_mut().entity_mut(sim.entity);
            e.insert(LookDirection::new(look.y_rot(), 0.));
            e.get_mut::<ClientMovementState>().unwrap().move_direction = way;
            **e.get_mut::<Jumping>().unwrap() = next == Beat::Jump;
            sim.tick();
            left = left.saturating_sub(1);
        }
        (hits, hurt)
    }
    /// 每一架都記得下來：對手、多久、兩邊的血、最後怎樣
    #[test]
    fn records_every_fight() {
        assert_eq!(tell(true, "殭屍", 32, (84., 0.), (34., 21., 18.), false), "打架：精英殭屍，32 秒，牠 84→0，我 34→21 最低 18，打倒了");
        assert_eq!(tell(false, "骷髏", 5, (20., 12.), (30., 30., 30.), false), "打架：骷髏，5 秒，牠 20→12，我 30→30 最低 30，沒打完");
        assert!(tell(true, "女巫", 9, (100., 60.), (34., 0., 0.), true).ends_with("被打倒"));
    }
    /// 同樣的怪物，以前站著打和現在邊退邊打，60 秒各打掉多少、被打中幾下
    #[test]
    fn footwork_takes_fewer_hits() {
        // 每 tick 走幾格：殭屍 0.117，跑得快的 0.2
        for (what, speed, n, solid, wall) in [("殭屍一隻", 0.117, 1, false, false), ("殭屍三隻", 0.117, 3, false, false), ("快的一隻", 0.2, 1, false, false), ("打不退的一隻", 0.15, 1, true, false), ("又快又打不退", 0.2, 1, true, false), ("圍牆裡，打不退的一隻", 0.15, 1, true, true)] {
            let (_near, chunks) = field(wall);
            let (a, b) = std::thread::scope(|s| { let a = s.spawn(|| spar(&chunks, false, speed, n, solid, 13)); let b = s.spawn(|| spar(&chunks, true, speed, n, solid, 13)); (a.join().unwrap(), b.join().unwrap()) });
            println!("{what}：站著打掉 {} 被打 {} 下，邊退邊打掉 {} 被打 {} 下", a.0, a.1, b.0, b.1);
            assert!(b.1 <= 3 && b.0 * 10 >= a.0 * 6, "{what}：{a:?} {b:?}");
        }
    }
    /// 後面是懸崖、岩漿、牆或自己的田就不往那邊退
    #[test]
    fn never_backs_into_danger() {
        use WalkDirection::{Backward, Forward, Left, Right};
        let (_near, chunks) = field(false);
        let at = |p| chunks.get_block_state(p);
        let me = Vec3::new(56.5, 70., 56.5);
        // 面向東，退就是往西
        assert_eq!(keys(at, me, -90., Step::Back), Some(Backward));
        assert_eq!(keys(at, me, -90., Step::In), Some(Forward));
        let line = |y: i32, k: BlockKind| for z in 50..63 { chunks.set_block_state(BlockPos::new(55, y, z), k.into()); };
        for (y, k) in [(69, BlockKind::Air), (69, BlockKind::Lava), (69, BlockKind::Farmland), (70, BlockKind::Stone), (70, BlockKind::OakFence), (70, BlockKind::Wheat)] {
            line(y, k);
            if y == 69 { for z in 50..63 { chunks.set_block_state(BlockPos::new(55, 68, z), BlockState::AIR); } }
            assert!(matches!(keys(at, me, -90., Step::Back), Some(Left | Right)), "{k:?}");
            line(69, BlockKind::GrassBlock);
            line(70, BlockKind::Air);
        }
        for (x, z) in [(55, 56), (57, 56), (56, 55), (56, 57), (55, 55), (55, 57), (57, 55), (57, 57)] { chunks.set_block_state(BlockPos::new(x, 70, z), BlockKind::Stone.into()); }
        assert_eq!(keys(at, me, -90., Step::Back), None, "四面都是牆就站著打");
    }
    /// 血夠、裝備齊、不是一大群才打；打到一半血不夠就收手
    #[test]
    fn picks_fights_it_can_win() {
        let o = Odds { hp: 34., most: 34., food: 20, geared: true, dps: 44., elites: vec![115.], pack: 0, tight: false, grew: false };
        assert!(dares(&o, false));
        assert!(!dares(&Odds { hp: 18., ..o.clone() }, false) && dares(&Odds { hp: 18., ..o.clone() }, true), "開打要六成血，打起來就打完");
        assert!(!dares(&Odds { hp: 12., ..o.clone() }, true) && dares(&Odds { hp: 12., elites: vec![40.], ..o.clone() }, true), "剩不到四成就逃，快打倒了就打完");
        assert!(!dares(&Odds { elites: vec![115., 115.], ..o.clone() }, false) && !dares(&Odds { pack: 3, ..o.clone() }, false), "血只有 34，兩隻或旁邊有三隻普通怪就不打");
        assert!(dares(&Odds { elites: vec![40., 40.], ..o.clone() }, false) && dares(&Odds { tight: true, elites: vec![65.], ..o.clone() }, false), "兩隻血少的、在隧道裡遇到血少的也打");
        assert!(!dares(&Odds { tight: true, ..o.clone() }, false), "在隧道裡，血多的不打");
        assert!(!dares(&Odds { elites: vec![65.; 4], ..o.clone() }, true) && !dares(&Odds { pack: 6, ..o.clone() }, true), "一大群就逃");
        assert!(!dares(&Odds { geared: false, ..o.clone() }, false) && !dares(&Odds { food: 7, ..o.clone() }, false));
        assert!(!dares(&Odds { elites: vec![1000.], ..o.clone() }, false), "世界王打不完");
        assert!(!dares(&Odds { elites: vec![], ..o }, false));
    }
    /// 2027-01-01 被打死的那架，用當時的數字重算一次
    #[test]
    fn leaves_when_another_elite_joins() {
        let o = Odds { hp: 71., most: 71., food: 20, geared: true, dps: 44., elites: vec![105.], pack: 2, tight: false, grew: false };
        assert!(dares(&o, false), "一隻精英怪帶兩隻普通怪，滿血打得贏");
        let two = Odds { elites: vec![107., 105.], pack: 0, grew: true, ..o.clone() };
        assert!(!dares(&two, true) && !dares(&Odds { hp: 46., ..two.clone() }, true), "多來一隻就打不贏，趁血還多就走");
        assert!(!dares(&Odds { grew: false, ..two.clone() }, false), "走了以後不會又回頭開打");
        assert!(dares(&Odds { elites: vec![20., 20.], ..two.clone() }, true), "兩隻都快倒了就打完");
        let (shy, few) = ([90., 90., 90.], [90., 90.]);
        assert_eq!((wary(&few, &shy, 20).len(), wary(&few, &shy, FIRM).len()), (3, 2), "剛說過不打，少看到一隻也先不改變主意，過十秒才重新想");
        assert_eq!((wary(&[90.; 4], &shy, 20).len(), wary(&[], &shy, 20).len()), (4, 0), "變多了照算，都走了就沒事");
        assert!(dares(&Odds { hp: 46., elites: vec![60.], ..o }, true), "沒有多來的，照樣打完");
    }
    /// 血、食物、裝備、武器、精英怪幾隻多少血、普通怪幾隻的每一種組合：圍攻和沒裝備一定不打，
    /// 自己更強或對手更弱的時候不會反而不敢，敢開打的就不會下一刻馬上收手
    #[test]
    fn nerve_makes_sense_for_every_mix() {
        let (mut n, mut yes) = (0, 0);
        let foes: Vec<Vec<f64>> = (0..5).flat_map(|k| [20., 65., 100., 200., 400.].map(|h| vec![h; k])).collect();
        for hp in 1..=40 { for food in [0, 7, 8, 12, 20] { for geared in [false, true] { for dps in [2., 6., 11.2, 44.] { for elites in &foes { for pack in 0..7 { for tight in [false, true] { for (on, grew) in [(false, false), (true, false), (true, true)] {
            let o = Odds { hp: hp as f64, most: 40., food, geared, dps, elites: elites.clone(), pack, tight, grew };
            let d = dares(&o, on);
            (n, yes) = (n + 1, yes + d as i32);
            if !d { continue; }
            assert!(geared && (1..=MANY.0).contains(&elites.len()) && pack <= MANY.1 && o.hp >= o.most * DONE.1, "{o:?}");
            assert!(dares(&Odds { hp: (o.hp + 1.).min(40.), ..o.clone() }, on) && dares(&Odds { dps: dps + 1., ..o.clone() }, on) && dares(&Odds { elites: elites.iter().map(|h| h / 2.).collect(), ..o.clone() }, on), "{o:?}");
            assert!(on || dares(&o, true) && dares(&Odds { grew: true, ..o.clone() }, true), "{o:?}");
        } } } } } } } }
        println!("{n} 種情況，敢打 {yes} 種");
        assert!(yes > 0);
    }
}
