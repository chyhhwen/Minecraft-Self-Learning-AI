//! 快泳：頭潛進水裡按衝刺，趴平往前游，比浮在水面快一倍。
//! Azalea 還沒做這個，所以照遊戲的規則自己補。按著衝刺和前進、頭又在水裡，就會開始。
use crate::{act::{self, Try}, go::wet};
use azalea::{BlockPos, SprintDirection, Vec3, WalkDirection, block::BlockState, prelude::*};
use azalea::app::App;
use azalea::bot::direction_looking_at;
use azalea::core::tick::GameTick;
use azalea::ecs::prelude::*;
use azalea::entity::{LocalEntity, LookDirection, Physics, Position, metadata::{AirSupply, Sprinting}};
use azalea::local_player::WorldHolder;
use azalea::ClientMovementState;
use std::collections::HashSet;

/// 這一點在不在水裡。最上面那層水只有 0.89 格高
pub fn under(at: impl Fn(BlockPos) -> Option<BlockState>, p: Vec3) -> bool {
    let b = crate::see::block_at(p);
    let b = BlockPos::new(b.x, p.y.floor() as i32, b.z);
    at(b).is_some_and(wet) && (p.y - p.y.floor() < 0.88 || at(b.up(1)).is_some_and(wet))
}

pub fn plugin(app: &mut App) {
    app.add_systems(GameTick, paddle
        .in_set(azalea::physics::PhysicsSystems)
        .after(azalea::physics::fluids::update_swimming)
        .before(azalea::physics::ai_step));
}

/// 每個 tick 在移動之前：該趴平游就設成衝刺，照看的方向上浮或下潛
pub fn paddle(mut on: Local<HashSet<Entity>>, mut all: Query<(Entity, &ClientMovementState, &Position, &LookDirection, &WorldHolder, &mut Physics, &mut Sprinting), With<LocalEntity>>) {
    for (me, keys, pos, look, world, mut body, mut sprint) in &mut all {
        if !(keys.trying_to_sprint && keys.move_direction == WalkDirection::Forward && body.is_in_water()) { on.remove(&me); continue; }
        let world = world.shared.read();
        let at = |p| world.get_block_state(p);
        if !on.contains(&me) {
            // 站著的眼睛要先進水裡，像按著蹲下一樣往下沉
            if !under(at, pos.up(1.62)) { body.velocity.y -= 0.04; continue; }
            on.insert(me);
        }
        **sprint = true;
        let y = -(look.x_rot() as f64).to_radians().sin();
        if y <= 0. || under(at, pos.up(0.9)) { body.velocity.y += (y - body.velocity.y) * if y < -0.2 { 0.085 } else { 0.06 }; }
    }
}

/// 最少連續幾格才值得潛下去，和最後留幾格浮上來
pub const LONG: usize = 10;
const REST: usize = 3;
/// 空氣滿的時候是 300，一 tick 少 1。剩這麼少就上來，補到夠多才再潛
const LOW: i32 = 120;
const FULL: i32 = 280;

/// 往 to 游要看哪裡。腳保持在水面那格的一半以下，趴著的頭才在水裡
pub fn look(at: Vec3, to: BlockPos) -> (f32, f32) {
    let deep = at.y - (to.y as f64 - 0.5);
    (direction_looking_at(at, to.center_bottom()).y_rot(), (deep * 60.).clamp(-35., 35.) as f32)
}

/// 沿著一直線的水面格子快泳，回傳游過了幾格。空氣或飽食不夠就不游，回傳 0
pub async fn dash(bot: &Client, cells: &[BlockPos]) -> Try<usize> {
    let air = || bot.query_self::<&AirSupply, _>(|a| **a);
    if cells.len() < LONG || bot.hunger()?.food <= 6 || air()? < FULL { return Ok(0); }
    let end = cells[cells.len() - 1 - REST];
    let did = async {
        let mut t = 0;
        // 游太久、空氣少了，或快到了，就上來。被怪物打的時候不停，游走比較安全
        while t < 200 && air()? > LOW {
            let at = bot.position()?;
            if (end.center_bottom() - at).horizontal_distance() < 0.7 { break; }
            // 只看直線上前面 3 格，被水流推歪才會慢慢回來
            let near = nearest(cells, at);
            // 潛了一秒半還沒趴平游起來，就別再沉下去。真的發生過，沉到水底慢慢走，被打死
            if t == 30 && !bot.query_self::<&Sprinting, _>(|s| **s)? { println!("        快泳沒有游起來"); break; }
            if (cells[near].center_bottom() - at).horizontal_distance() > 1.5 { break; }
            let (yaw, pitch) = look(at, cells[(near + 3).min(cells.len() - 1)]);
            bot.set_direction(yaw, pitch);
            bot.set_jumping(false);
            bot.sprint(SprintDirection::Forward); // 不能再叫 walk，它會把衝刺取消
            bot.wait_ticks(1).await;
            t += 1;
        }
        Try::Ok(t)
    }.await;
    // 不管怎樣都要放開衝刺，把頭浮出水面
    let up = async {
        bot.walk(WalkDirection::Forward); // 取消衝刺
        for _ in 0..60 {
            let (eye, at) = (bot.eye_position()?, bot.position()?);
            if !{ let world = bot.world()?; let world = world.read(); under(|p| world.get_block_state(p), eye) } { return Try::Ok(()); }
            let to = cells[(nearest(cells, at) + 1).min(cells.len() - 1)];
            act::press(bot, (Some(direction_looking_at(at, to.center_bottom()).y_rot()), true));
            bot.wait_ticks(1).await;
        }
        Err("游完浮不上來".into())
    }.await;
    if did? == 0 { return Ok(0); }
    up?;
    let n = nearest(cells, bot.position()?) + 1;
    println!("        快泳 {n} 格");
    Ok(n)
}
fn nearest(cells: &[BlockPos], at: Vec3) -> usize {
    let far = |c: &BlockPos| (c.center_bottom() - at).horizontal_distance();
    (0..cells.len()).min_by(|&a, &b| far(&cells[a]).total_cmp(&far(&cells[b]))).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::act::tests::flat;
    use azalea::{movement::{StartSprintEvent, StartWalkEvent}, entity::Jumping, pathfinder::simulation::{SimulatedPlayerBundle, Simulation}, registry::builtin::BlockKind};

    /// 14 格長的水池，用真的物理跑：要比浮著游快，全程不撞到池邊，最後頭要出水
    #[test]
    fn swims_flat_and_fast() {
        for deep in 2..=4 {
            let mut put = vec![];
            for x in 1..15 { for z in 6..11 { for y in 1..=deep { put.push((x - 8, -y, z - 8, BlockKind::Water)); } put.push((x - 8, -deep - 1, z - 8, BlockKind::Stone)); } }
            let world = flat(&put);
            let at = |p| world.1.get_block_state(p);
            let run = |fast: bool| {
                let mut sim = Simulation::new(world.1.clone(), SimulatedPlayerBundle::new(BlockPos::new(1, 69, 8).center_bottom()));
                plugin(&mut sim.app);
                let (mut t, mut flat, mut top) = (0, 0, 0f64);
                let end = BlockPos::new(13, 69, 8);
                while sim.position().x < 11.5 || under(at, sim.position().up(1.62)) {
                    let p = sim.position();
                    let go = fast && p.x < 10.5;
                    let (yaw, pitch) = if go { look(p, end) } else { (-90., 0.) };
                    let mut me = sim.app.world_mut().entity_mut(sim.entity);
                    me.insert(LookDirection::new(yaw, pitch));
                    **me.get_mut::<Jumping>().unwrap() = !go;
                    // 跟 bot.sprint、bot.walk 送的一樣
                    let entity = sim.entity;
                    if go { sim.app.world_mut().write_message(StartSprintEvent { entity, direction: SprintDirection::Forward }); } else { sim.app.world_mut().write_message(StartWalkEvent { entity, direction: WalkDirection::Forward }); }
                    sim.tick();
                    t += 1;
                    if *sim.component::<Sprinting>() { flat += 1; }
                    top = top.max(sim.position().x - p.x);
                    assert!(t < 300, "{deep} 格深，停在 {:?}", sim.position());
                    assert!(sim.position().x < 14.5 && (sim.position().z - 8.5).abs() < 0.5);
                }
                (t, flat, top)
            };
            let (slow, fast) = (run(false), run(true));
            println!("{deep} 格深：浮著 {slow:?}，快泳 {fast:?}");
            assert!(slow.1 == 0 && fast.1 > 20 && fast.2 > 0.15 && fast.0 < slow.0, "{deep}: {slow:?} {fast:?}");
        }
    }
}
