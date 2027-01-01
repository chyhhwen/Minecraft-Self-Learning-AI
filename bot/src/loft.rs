//! 角樓的樓上：樓板和梯子好了以後，站在塔裡往上蓋，不用每次從地面墊柱子上去再拆下來。
//! 真的發生過：在角樓 279 秒，爬上爬下就用掉 251 秒，只放了 26 塊
use crate::act::{self, Try};
use crate::{estate, see};
use azalea::block::BlockState;
use azalea::physics::collision::BlockWithShape;
use azalea::prelude::*;
use azalea::registry::builtin::BlockKind;
use azalea::{BlockPos, Vec3};

/// 站在每一層的時候腳離地幾格，0 是一樓。跟 estate::tower 每六格一層樓對得起來
pub const LEVELS: [i32; 3] = [0, 6, 12];
#[cfg(test)]
thread_local! { /** 測試用：照舊的做法，樓板最後才鋪，每次都從地面墊上去 */ pub static GROUNDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

/// 第 n 座角樓 y 那一層，梯子旁邊的那格。梯子在它北邊
pub fn landing(from: BlockPos, n: usize, y: i32) -> BlockPos { let (x, z) = estate::CORNERS[n]; from + BlockPos::new(x, y, z - 2) }
/// 圖上的 x、z 在第幾座角樓的牆裡面
fn inside(x: i32, z: i32) -> Option<usize> { estate::CORNERS.iter().position(|c| (x - c.0).pow(2) + (z - c.1).pow(2) <= 10) }
/// 圖上這格是角樓的樓板或梯子：跟牆一起從下往上蓋。地上那格梯子也是，少了它就上不去
pub fn part((x, y, z): (i32, i32, i32), kind: &str) -> bool {
    #[cfg(test)]
    if GROUNDED.get() { return false; }
    inside(x, z).is_some() && (y > 0 && kind == "oak_planks" || y >= 0 && kind == "ladder")
}
/// p 剛好是第幾座角樓的哪一層樓上
pub fn on(from: BlockPos, p: BlockPos) -> Option<(usize, i32)> { let d = p - from; Some((inside(d.x, d.z)?, d.y)).filter(|a| LEVELS[1..].contains(&a.1)) }
/// 第 n 座角樓 y 那一層上得去嗎：樓板鋪好了，梯子從地上一路通到跟樓板一樣高。
/// 再上面那格等人上去了才裝得到，從底下會被樓板擋住
pub fn open(at: impl Fn(BlockPos) -> Option<BlockState>, from: BlockPos, n: usize, y: i32) -> bool {
    #[cfg(test)]
    if GROUNDED.get() { return false; }
    let free = |p: BlockPos| at(p).is_some_and(|s| see::solid(s).is_none());
    let rung = |p: BlockPos| at(p).is_some_and(|s| BlockKind::from(s) == BlockKind::Ladder);
    let p = landing(from, n, y);
    at(p.down(1)).is_some_and(|s| s.is_collision_shape_full()) && free(p) && free(p.up(1))
        && (0..y).all(|h| rung(landing(from, n, h).north(1))) && [0, 1].iter().all(|&h| { let q = p.north(1).up(h); free(q) || rung(q) })
}
/// 人在第幾座角樓的樓上，和腳下最近的樓板是哪一層。站在墊腳的柱子上也算
pub fn above(at: impl Fn(BlockPos) -> Option<BlockState>, from: BlockPos, p: BlockPos) -> Option<(usize, i32)> {
    let d = p - from;
    let n = inside(d.x, d.z)?;
    LEVELS[1..].iter().rev().find(|&&y| d.y >= y && open(&at, from, n, y)).map(|&y| (n, y))
}

/// 爬梯子的這一刻要按什麼：往哪邊走、要不要跳。goal 是要去的那層梯子旁邊的那格，站好了就是 None
fn keys(at: Vec3, v: Vec3, on_ground: bool, goal: BlockPos) -> Option<(Option<f32>, bool)> {
    let shaft = goal.north(1);
    let here = see::block_at(at);
    let inside = (here.x, here.z) == (shaft.x, shaft.z);
    let up = goal.y as f64 - at.y;
    // 快到那一層就往外走，頂著樓板的邊會繼續往上。人還在梯子裡的時候撐住，不然會滑下去
    if (-0.6..0.4).contains(&up) { return act::flow(at, v, on_ground, goal, None).map(|(yaw, _)| (yaw, inside && up > -0.25)); }
    let c = shaft.center_bottom();
    let (x, z) = (c.x - at.x - v.x * 2.2, c.z - at.z - v.z * 2.2);
    Some(((x.hypot(z) > 0.11).then(|| (-x).atan2(z).to_degrees() as f32), inside && up > 0.))
}
/// 從同一座角樓某一層的梯子旁邊，爬到 goal 那一層。最多 15 秒，爬兩層只要 6 秒
pub async fn climb(bot: &Client, goal: BlockPos) -> Try {
    let mut did: Try = Err("梯子爬不過去".into());
    for _ in 0..300 {
        let (at, body) = (bot.position()?, bot.physics()?);
        if (goal.center_bottom() - at).horizontal_distance() > 2.5 { did = Err("從梯子上被推開了".into()); break; }
        let Some(k) = keys(at, body.velocity, body.on_ground(), goal) else { did = Ok(()); break };
        act::press(bot, k);
        bot.wait_ticks(1).await;
    }
    act::press(bot, (None, false));
    did
}

#[cfg(test)]
mod tests {
    use super::*;
    use azalea::{WalkDirection, entity::LookDirection, core::position::ChunkPos, entity::{Jumping, Physics}, world::{Chunk, ChunkStorage, PartialChunkStorage}};
    use azalea::{ClientMovementState, pathfinder::simulation::{SimulatedPlayerBundle, Simulation}};

    /// 一座照圖蓋好的角樓，地面在 y 69
    fn tower(n: usize) -> (PartialChunkStorage, ChunkStorage, BlockPos) {
        let (cx, cz) = estate::CORNERS[n];
        let from = BlockPos::new(24 - cx, 70, 24 - cz);
        let (mut near, mut chunks) = (PartialChunkStorage::new(4), ChunkStorage::default());
        for x in 0..3 { for z in 0..3 { near.set(&ChunkPos::new(x, z), Some(Chunk::default()), &mut chunks); } }
        for x in 0..48 { for z in 0..48 { chunks.set_block_state(BlockPos::new(x, 69, z), BlockKind::GrassBlock.into()); } }
        let t = estate::Taste::new(2, true);
        for ((x, y, z), w) in estate::design(&t, &[estate::Part::Towers]) {
            let p = from + BlockPos::new(x, y, z);
            if (0..48).contains(&p.x) && (0..48).contains(&p.z) && let Some(s) = estate::state(&w) { chunks.set_block_state(p, s); }
        }
        (near, chunks, from)
    }
    /// 四座角樓的每一層都上得去，樓層跟設計圖對得起來
    #[test]
    fn every_floor_has_a_ladder() {
        for n in 0..4 {
            let (_near, chunks, from) = tower(n);
            let at = |p| chunks.get_block_state(p);
            for y in LEVELS { assert!(open(at, from, n, y), "第 {n} 座的 {y}"); assert_eq!(on(from, landing(from, n, y)), (y > 0).then_some((n, y))); }
            assert_eq!(above(at, from, landing(from, n, 6).up(4)), Some((n, 6)), "站在柱子上");
            assert_eq!(above(at, from, landing(from, n, 0).up(4)), None);
            // 最上面那格還沒裝也上得去，中間少一格就不行
            for y in [6, 12] { chunks.set_block_state(landing(from, n, y).north(1), BlockState::AIR); }
            assert!(open(at, from, n, 6) && !open(at, from, n, 12));
            chunks.set_block_state(landing(from, n, 3).north(1), BlockState::AIR);
            assert!(!open(at, from, n, 6));
        }
    }
    /// 照真的物理爬：每一層到每一層，上去下來都停得住，不摔下去，也不會爬過頭
    #[test]
    fn climbs_between_floors() {
        let (_near, chunks, from) = tower(0);
        // 先走蓋好的，再走那一層以上的梯子還沒裝的
        for short in [false, true] { for a in LEVELS { for b in LEVELS { for (dx, dz) in [(0., 0.), (0.15, 0.1), (-0.15, -0.1)] {
            if a == b { continue; }
            for h in 0..13 { chunks.set_block_state(landing(from, 0, h).north(1), if short && h >= a.max(b) { BlockState::AIR } else { estate::state("ladder facing=south,waterlogged=false").unwrap() }); }
            let (start, goal) = (landing(from, 0, a), landing(from, 0, b));
            let mut sim = Simulation::new(chunks.clone(), SimulatedPlayerBundle::new(start.center_bottom() + Vec3::new(dx, 0., dz)));
            sim.tick();
            let mut t = 0;
            loop {
                let (at, body) = (sim.position(), sim.component::<Physics>().clone());
                let Some((yaw, jump)) = keys(at, body.velocity, body.on_ground(), goal) else { break };
                let mut me = sim.app.world_mut().entity_mut(sim.entity);
                if let Some(yaw) = yaw { me.insert(LookDirection::new(yaw, 0.)); }
                me.get_mut::<ClientMovementState>().unwrap().move_direction = if yaw.is_some() { WalkDirection::Forward } else { WalkDirection::None };
                **me.get_mut::<Jumping>().unwrap() = jump;
                sim.tick();
                t += 1;
                assert!(t < 300, "{a} 到 {b} 卡在 {at:?}");
                let y = sim.position().y - from.y as f64;
                assert!(y > a.min(b) as f64 - 0.1 && y < a.max(b) as f64 + 1.3, "{a} 到 {b} 跑到 {y:.2}");
                assert!(y >= at.y - from.y as f64 - 0.7, "掉太快：{:.2} 到 {y:.2}", at.y - from.y as f64);
            }
            assert_eq!(see::block_at(sim.position()), goal);
            if dx == 0. { println!("{a} 到 {b}：{:.1} 秒", t as f64 / 20.); }
        } } } }
    }
}
