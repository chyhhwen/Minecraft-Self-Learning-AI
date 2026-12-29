//! 整地缺土的時候，到帝國外面挖土回來。附近沒有就往同一個方向走更遠
use crate::{act::{self, Try}, go, home, see::{self, Fence}};
use azalea::{BlockPos, WalkDirection, block::{BlockState, fluid_state::{FluidKind, FluidState}}, prelude::*};
use azalea::physics::collision::BlockWithShape;
use azalea::registry::builtin::{BlockKind, ItemKind};
use std::{sync::atomic::{AtomicBool, Ordering::Relaxed}, time::Duration};

/// 一趟最多挖幾秒
const TIME: u64 = 900;
/// 一趟最多帶幾個土
const MOST: i32 = 448;
/// 看幾格內的土
const LOOK: i32 = 16;
/// 離帝國幾格以上才挖，不然家旁邊會變成坑
const MARGIN: i32 = 8;
/// 換幾次地方還是沒有就算了，一次走 40 格
const MOVES: u32 = 10;
/// 往哪個方向找（度），下一趟接著用
const WAY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/soil.txt");
/// 走了很遠都沒有土，這場蓋新的就不再等填洞
pub static DRY: AtomicBool = AtomicBool::new(false);
fn way() -> f64 { std::fs::read_to_string(WAY).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0.) }

/// 這一趟要挖幾個：洞有幾格，背包放得下幾個。留 4 格空位撿別的
fn load(hole: usize, room: usize) -> i32 { (hole as i32).min(room.saturating_sub(4) as i32 * 64).min(MOST) }

/// 這塊土可以挖嗎：上面是空的，旁邊沒有水，底下是實心的。
/// 旁邊比它高的不能超過一面，所以只會一層一層削平，不會挖出深坑
fn loose(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos) -> bool {
    let dry = |p| at(p).is_some_and(|s| FluidState::from(s).kind == FluidKind::Empty);
    let side = [p.north(1), p.south(1), p.east(1), p.west(1)];
    at(p).is_some_and(|s| matches!(BlockKind::from(s), BlockKind::Dirt | BlockKind::GrassBlock | BlockKind::CoarseDirt))
        && at(p.up(1)).is_some_and(|s| s.is_collision_shape_empty()) && dry(p.up(1)) && at(p.down(1)).is_some_and(|s| s.is_collision_shape_full())
        && side.iter().all(|&q| dry(q)) && side.iter().filter(|q| at(q.up(1)).is_none_or(|s| s.is_collision_shape_full())).count() <= 1
}

/// 出門挖土，再傳送回家。hole 是還有幾格要填。要在家裡叫，回來時也在家裡
pub async fn haul(bot: &Client, hole: usize) -> Try {
    let want = load(hole, act::room(bot)?);
    if want < 1 { return Err("背包放不下土".into()); }
    println!("        整地缺土，去外面挖 {want} 個");
    crate::mood::topic("挖土", want as usize);
    let had = act::count(bot, &act::dirt())?;
    let did = async {
        home::leave(bot).await?;
        tokio::time::timeout(Duration::from_secs(TIME), dig(bot, had + want)).await.unwrap_or_else(|_| Err("時間到了".into()))
    }.await;
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    let got = act::count(bot, &act::dirt())? - had;
    println!("        挖了 {got} 個土{}", did.as_ref().err().map_or(String::new(), |e| format!("，{e}")));
    crate::trace::mark(&format!("到外面挖了 {got} 個土"));
    // 剛打完架不能傳送，等一下再試
    for _ in 0..4 {
        if home::warp(bot).await.unwrap_or(false) { return Ok(()); }
        home::guard(bot).await?;
        bot.wait_ticks(200).await;
    }
    Err("挖完土回不了家".into())
}
async fn dig(bot: &Client, want: i32) -> Try {
    let fence = Fence { lit: crate::light::load(), farms: crate::farm::load(), ..Default::default() };
    let have = || act::count(bot, &act::dirt());
    let (mut bad, mut moved, mut missed): (Vec<BlockPos>, u32, u32) = (vec![], 0, 0);
    while have()? < want {
        crate::mood::topic("挖土", (want - have()?).max(0) as usize);
        if act::room(bot)? < 2 { return Err("背包滿了".into()); }
        if !crate::brawl::dread(bot, act::WARY)?.is_empty() { crate::trial::save(WAY, ((way() + 50.) % 360.).to_string())?; return Err("有精英怪，先回家".into()); }
        home::guard(bot).await?;
        if bot.health()? <= act::HURT { return Err("血不夠，先回家".into()); }
        let me = see::block_at(bot.position()?);
        // 連續三塊都挖不了，多半是別人的領地，走遠一點
        let next = if missed >= 3 { None } else {
            let (eye, reach) = (bot.eye_position()?, bot.attributes()?.block_interaction_range.calculate());
            let world = bot.world()?;
            let world = world.read();
            let at = |p| world.get_block_state(p);
            let built = see::theirs(see::buildings(at, me, LOOK + 3, &fence.farms), &fence);
            let mut all: Vec<BlockPos> = (-LOOK..=LOOK).flat_map(|x| (-5..=6).flat_map(move |y| (-LOOK..=LOOK).map(move |z| me + BlockPos::new(x, y, z))))
                .filter(|&p| p != me.down(1) && loose(at, p) && !crate::build::empire(p, MARGIN) && !bad.contains(&p) && !see::close(p, &built)).collect();
            // 近的先，高的先
            all.sort_by_key(|p| { let d = *p - me; d.x * d.x + d.z * d.z - 3 * d.y });
            // 站在這裡就挖得到的先挖，不用一塊走一次
            all.iter().copied().find(|&p| act::sight(&world.chunks, eye, reach - 0.5, p, false).is_some()).map(|p| (p, me)).or_else(|| all.into_iter().take(40).find_map(|p|
                mc_self_learn::world::DIRS.iter().flat_map(|&(x, z)| (-1..=1).map(move |y| p + BlockPos::new(x, y, z)))
                    .find(|&s| at(s.down(1)).is_some_and(|s| s.is_collision_shape_full()) && [s, s.up(1)].iter().all(|&q| at(q).is_some_and(|s| s.is_collision_shape_empty()))).map(|s| (p, s))))
        };
        // 要走開以前，先把掉在旁邊的撿起來
        if next.is_none_or(|(_, by)| by != me) {
            for _ in 0..30 { act::fetch(bot, &fence, |k| k == ItemKind::Dirt)?; bot.wait_ticks(1).await; }
            let _ = act::halt(bot, see::block_at(bot.position()?)).await; // 斜坡上停不穩沒關係
        }
        let Some((at, by)) = next else {
            moved += 1;
            missed = 0;
            if moved > MOVES { crate::trial::save(WAY, ((way() + 130.) % 360.).to_string())?; DRY.store(true, Relaxed); return Err("走了很遠還是沒有土".into()); }
            println!("        這附近沒有能挖的土，再走遠一點");
            if let Err(e) = go::detour(bot, &fence, way(), 40.).await {
                println!("        {e}");
                crate::trial::save(WAY, ((way() + 50.) % 360.).to_string())?;
                // 走進出不來的凹地，換方向也沒用，傳送回家重新出門。
                // 真的發生過：在同一個凹地換了九次方向，只帶兩個土回家
                if e.to_string() == go::BOXED && home::warp(bot).await.unwrap_or(false) { println!("        換個方向重新出門"); home::leave(bot).await?; }
            }
            continue;
        };
        let did = async { if see::block_at(bot.position()?) != by { go::hop(bot, &fence, by, 200).await?; } act::break_block(bot, at).await }.await;
        match did { Ok(()) => (moved, missed) = (0, 0), Err(e) => { println!("        挖不到土 {} {} {}：{e}", at.x, at.y, at.z); bad.push(at); missed += 1; } }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 高度 64 以下是土，pit 裡的格子是空的
    fn land(pit: &[(i32, i32, i32)], p: BlockPos) -> Option<BlockState> {
        Some(if p.y > 64 || pit.contains(&(p.x, p.y, p.z)) { BlockKind::Air.into() } else if p.y == 64 { BlockKind::GrassBlock.into() } else { BlockKind::Dirt.into() })
    }
    #[test]
    fn peels_layers_not_pits() {
        assert!(loose(|p| land(&[], p), BlockPos::new(0, 64, 0)));
        assert!(!loose(|p| land(&[], p), BlockPos::new(0, 63, 0)));
        // 只挖了一格，不能再往下挖；上面一層挖寬了才行
        assert!(!loose(|p| land(&[(0, 64, 0)], p), BlockPos::new(0, 63, 0)));
        assert!(loose(|p| land(&[(0, 64, 0), (1, 64, 0), (-1, 64, 0), (0, 64, 1)], p), BlockPos::new(0, 63, 0)));
    }
    #[test]
    fn keeps_away_from_water() {
        let wet = |p: BlockPos| if p == BlockPos::new(1, 64, 0) { Some(BlockKind::Water.into()) } else { land(&[], p) };
        assert!(!loose(wet, BlockPos::new(0, 64, 0)) && loose(wet, BlockPos::new(-3, 64, 0)));
    }
    #[test]
    fn takes_what_fits() {
        assert_eq!((load(880, 36), load(100, 36), load(880, 6), load(880, 3)), (MOST, 100, 128, 0));
    }
}
