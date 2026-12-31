//! 睡覺：在家、天黑、旁邊沒有怪物，就在地上放床躺一下，起來把床收回背包。一個小時沒躺過，外面會有幻翼。
//! 只在主世界躺，地獄和終界的床會爆炸。伺服器上還有別人的話天不會馬上亮，所以躺一下就起來
use crate::{act::{self, Try}, boxes, manor, see, smith, stock};
use azalea::block::BlockState;
use azalea::entity::metadata::SleepingPos;
use azalea::physics::collision::BlockWithShape;
use azalea::prelude::*;
use azalea::protocol::packets::game::{ServerboundPlayerCommand, s_player_command::Action};
use azalea::registry::builtin::{BlockKind, ItemKind};
use azalea::BlockPos;
use std::sync::{Mutex, atomic::Ordering::Relaxed};
use std::time::{Duration, Instant};

/// 躺過以後隔多久再躺，一天只躺一次
const AGAIN: Duration = Duration::from_secs(1200);
static LAST: Mutex<Option<Instant>> = Mutex::new(None);

/// 現在能不能睡：晴天 12542 到 23460，下雨早一點、晚一點也行
fn late(clock: u32, rain: bool) -> bool { if rain { (12_010..23_992).contains(&clock) } else { (12_542..23_460).contains(&clock) } }
/// 站在家裡：該睡就躺一下。沒有床，有三個白羊毛就做一張
pub async fn rest(bot: &Client) -> Try {
    if !late(crate::clock(), crate::mood::RAIN.load(Relaxed)) || LAST.lock().unwrap().is_some_and(|t| t.elapsed() < AGAIN) { return Ok(()); }
    let have = stock::with(&stock::bag(bot)?, &boxes::all());
    if stock::afford(["white_bed"], &have, 1).is_empty() { return Ok(()); }
    *LAST.lock().unwrap() = Some(Instant::now());
    manor::craft(bot, &[("white_bed".to_string(), 1)].into()).await?;
    nap(bot).await
}
/// 床放哪裡：前面兩格都是空的、底下是實心的。第一格是床尾
fn room(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos) -> Option<BlockPos> {
    let free = |p: BlockPos| at(p).is_some_and(|s| s.is_air()) && at(p.up(1)).is_some_and(|s| s.is_collision_shape_empty()) && at(p.down(1)).is_some_and(|s| s.is_collision_shape_full());
    [(0, -1), (0, 1), (1, 0), (-1, 0)].into_iter().map(|(x, z)| BlockPos::new(x, 0, z)).find(|&d| free(me + d) && free(me + d + d)).map(|d| me + d)
}
/// 放床、躺下、起來、收床。床要在身上
pub async fn nap(bot: &Client) -> Try {
    if bot.world_name()?.to_string() != "minecraft:overworld" { return Err("這裡的床會爆炸，不能睡".into()); }
    if !see::foes(bot)?.is_empty() { return Err("附近有怪物，睡不著".into()); }
    let me = see::block_at(bot.position()?);
    let foot = { let world = bot.world()?; let world = world.read(); room(|p| world.get_block_state(p), me) }.ok_or("旁邊沒地方放床")?;
    let bed = |p: BlockPos| act::block(bot, p).is_ok_and(|s| BlockKind::from(s) == BlockKind::WhiteBed);
    bot.hold(ItemKind::WhiteBed)?;
    act::face(bot, act::aim(bot, foot.down(1), true)?.ok_or("看不到地板")?).await?;
    bot.block_interact(foot.down(1));
    for _ in 0..40 { bot.wait_ticks(1).await; if bed(foot) { break; } }
    if !bed(foot) { return Err("床放不下去".into()); }
    let asleep = || bot.component::<SleepingPos>().is_ok_and(|p| p.0.is_some());
    let did = async {
        act::face(bot, act::aim(bot, foot, false)?.ok_or("看不到床")?).await?;
        bot.block_interact(foot);
        for _ in 0..40 { bot.wait_ticks(1).await; if asleep() { break; } }
        if !asleep() { return Err("躺不下去".into()); }
        for _ in 0..120 { bot.wait_ticks(1).await; if !asleep() { break; } }
        if asleep() { bot.write_packet(ServerboundPlayerCommand { id: bot.minecraft_id()?, action: Action::StopSleeping, data: 0 }); }
        for _ in 0..40 { bot.wait_ticks(1).await; if !asleep() { break; } }
        println!("        睡了一下，現在是 {} 點", (crate::clock() / 1000 + 6) % 24);
        Try::Ok(())
    }.await;
    smith::lift(bot, foot).await?;
    did
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sleeps_only_at_night() {
        for (clock, dry, wet) in [(0, false, false), (6000, false, false), (12_300, false, true), (12_009, false, false), (12_010, false, true), (12_541, false, true), (12_542, true, true), (18_000, true, true), (23_459, true, true), (23_460, false, true), (23_991, false, true), (23_992, false, false), (23_600, false, true), (23_995, false, false)] { assert_eq!((late(clock, false), late(clock, true)), (dry, wet), "{clock}"); }
    }
    /// 床佔兩格，兩格都要空的，底下都要有地板
    #[test]
    fn a_bed_needs_two_cells() {
        let me = BlockPos::new(0, 64, 0);
        let hall = |p: BlockPos| Some(if p.y < 64 || p.z != 0 || p.x < -1 { BlockKind::OakPlanks } else { BlockKind::Air }.into());
        assert_eq!(room(hall, me), Some(BlockPos::new(1, 64, 0)));
        assert_eq!(room(|p| if p.x == 2 { Some(BlockKind::Chest.into()) } else { hall(p) }, me), None, "只剩一格");
        assert_eq!(room(|p| if p.x == 1 { Some(BlockKind::Chest.into()) } else { hall(p) }, me), None, "床尾那格有東西");
        assert_eq!(room(|p| if p.y == 65 && p.x == 2 { Some(BlockKind::Stone.into()) } else { hall(p) }, me), None, "上面太矮");
        assert_eq!(room(|p| if p.y == 63 && p.x == 2 { Some(BlockKind::Air.into()) } else { hall(p) }, me), None, "底下是洞");
    }
}
