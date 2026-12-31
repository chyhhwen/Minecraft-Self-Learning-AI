//! 順路找材料：探險的時候看到蓋東西缺的花、甘蔗、南瓜、樹葉、草和羊毛，就過去拿。
//! 只拿野外的，別人蓋的東西旁邊和自己家裡的都不碰。甘蔗留最底下一格，會再長。不為了皮革殺野外的動物
use crate::{act::{self, Try}, build, go, nether, ranch, see::{self, Fence}, stock::Pile};
use azalea::block::BlockState;
use azalea::entity::metadata::SheepSheared;
use azalea::{BlockPos, EntityRef, prelude::*};
use azalea::registry::builtin::{BlockKind, EntityKind, ItemKind};
use std::sync::Mutex;

/// 怎麼拿
#[derive(Clone, Copy, Debug, PartialEq)]
enum How { /** 直接拔 */ Pick, /** 要用剪刀剪 */ Shear, /** 底下還有一樣的才砍 */ Upper, /** 先用剪刀刻臉再拿 */ Carve }
/// 要的東西、長在哪種方塊上、怎麼拿
const PLANTS: [(&str, BlockKind, How); 9] = [
    ("cornflower", BlockKind::Cornflower, How::Pick), ("poppy", BlockKind::Poppy, How::Pick), ("dandelion", BlockKind::Dandelion, How::Pick),
    ("pink_tulip", BlockKind::PinkTulip, How::Pick), ("oxeye_daisy", BlockKind::OxeyeDaisy, How::Pick), ("sugar_cane", BlockKind::SugarCane, How::Upper),
    ("carved_pumpkin", BlockKind::Pumpkin, How::Carve), ("oak_leaves", BlockKind::OakLeaves, How::Shear), ("short_grass", BlockKind::ShortGrass, How::Shear),
];
/// 這些缺了要留意，背包滿了也不丟。皮革是吃肉的時候順便拿的
pub const WILD: [&str; 11] = ["cornflower", "poppy", "dandelion", "pink_tulip", "oxeye_daisy", "sugar_cane", "carved_pumpkin", "oak_leaves", "short_grass", "white_wool", "leather"];
/// 這幾種要有剪刀
const SHEARY: [&str; 4] = ["carved_pumpkin", "oak_leaves", "short_grass", "white_wool"];
/// 看幾格內的
const WIDE: i32 = 14;
/// 走到一個地方，伸手拿得到的最多拿幾個
const MANY: usize = 24;
/// 這場拿不到的，不再試
static BAD: Mutex<Vec<BlockPos>> = Mutex::new(vec![]);

/// 缺的東西裡有沒有要用剪刀的
pub fn sheary(lack: &Pile) -> bool { SHEARY.iter().any(|k| lack.contains_key(*k)) }
/// 缺的東西裡有沒有出門找得到的。皮革是殺自己養的牛來的；沒有剪刀就拿不到要剪的
pub fn seek(lack: &Pile, shears: bool) -> bool { WILD.iter().any(|k| *k != "leather" && (shears || !SHEARY.contains(k)) && lack.contains_key(*k)) }
/// 附近可以拿的，近的在前面：在哪裡、拿來做什麼、怎麼拿
fn spots(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos, lack: &Pile, shears: bool, no: impl Fn(BlockPos) -> bool) -> Vec<(BlockPos, &'static str, How)> {
    let want: Vec<_> = PLANTS.iter().filter(|p| lack.get(p.0).is_some_and(|&n| n > 0) && (shears || !matches!(p.2, How::Shear | How::Carve))).collect();
    if want.is_empty() { return vec![]; }
    let mut all: Vec<_> = (-WIDE..=WIDE).flat_map(|x| (-4..=5).flat_map(move |y| (-WIDE..=WIDE).map(move |z| me + BlockPos::new(x, y, z)))).filter_map(|p| {
        let k = BlockKind::from(at(p)?);
        let &&(what, _, how) = want.iter().find(|w| w.1 == k)?;
        let ok = how != How::Upper || at(p.down(1)).is_some_and(|s| BlockKind::from(s) == k);
        (ok && !no(p)).then_some((p, what, how))
    }).collect();
    all.sort_by_key(|(p, ..)| { let d = *p - me; (d.x * d.x + d.z * d.z + 3 * d.y * d.y, p.x, p.y, p.z) });
    all
}
/// 沒剪過毛的大羊，近的在前面
pub fn woolly(bot: &Client) -> azalea::Result<Vec<EntityRef>> {
    let mut all = see::animals(bot)?;
    all.retain(|e| e.kind().is_ok_and(|k| k == EntityKind::Sheep) && !e.get_component::<SheepSheared>().is_some_and(|s| s.0));
    Ok(all)
}
/// 站在羊旁邊剪毛，毛會掉在地上
pub async fn shear(bot: &Client, fence: &Fence, sheep: &EntityRef) -> Try {
    ranch::near(bot, fence, sheep).await?;
    bot.hold(ItemKind::Shears)?;
    for _ in 0..3 {
        act::face(bot, sheep.position().map_err(|_| "羊不見了")?.up(0.7)).await?;
        sheep.interact();
        for _ in 0..10 {
            bot.wait_ticks(1).await;
            if sheep.get_component::<SheepSheared>().is_some_and(|s| s.0) {
                for _ in 0..30 { act::fetch(bot, fence, |k| k.to_str().ends_with("_wool"))?; bot.wait_ticks(1).await; }
                act::press(bot, (None, false));
                return Ok(());
            }
        }
    }
    Err("剪不到毛".into())
}
/// 拿一個
async fn take(bot: &Client, p: BlockPos, how: How) -> Try {
    if matches!(how, How::Shear | How::Carve) { bot.hold(ItemKind::Shears)?; }
    if how == How::Carve {
        act::face(bot, act::aim(bot, p, false)?.ok_or("看不到南瓜")?).await?;
        bot.block_interact(p);
        for _ in 0..20 { bot.wait_ticks(1).await; if BlockKind::from(act::block(bot, p)?) == BlockKind::CarvedPumpkin { break; } }
        if BlockKind::from(act::block(bot, p)?) != BlockKind::CarvedPumpkin { return Err("南瓜刻不了".into()); }
    }
    act::break_block(bot, p).await
}

/// 附近有缺的就去拿一次。回傳有沒有做，做了的話人會移動
pub async fn step(bot: &Client, fence: &Fence, lack: &Pile) -> Try<bool> {
    let shears = act::count(bot, &ItemKind::Shears.into())? > 0;
    if act::room(bot)? < 2 || !seek(lack, shears) { return Ok(false); }
    let me = see::block_at(bot.position()?);
    let land = build::land();
    let mine = |p: BlockPos| land.as_ref().is_some_and(|l| l.holds(p)) || fence.farms.iter().any(|f| f.has(p) || f.has(p.down(1)));
    if pluck(bot, fence, lack, shears, mine).await? { return Ok(true); }
    // 羊毛
    if shears && lack.contains_key("white_wool") {
        let built = { let world = bot.world()?; let world = world.read(); nether::others(|p| world.get_block_state(p), me, WIDE, fence) };
        for s in woolly(bot)? {
            let Ok(p) = s.position().map(see::block_at) else { continue };
            if nether::apart(p, me) > WIDE || (p.y - me.y).abs() > 6 || mine(p) || see::close(p, &built) || BAD.lock().unwrap().contains(&p) { continue; }
            match shear(bot, fence, &s).await { Ok(()) => println!("        找材料：剪了一隻羊"), Err(e) => { println!("        剪羊毛：{e}"); BAD.lock().unwrap().push(p); } }
            return Ok(true);
        }
    }
    Ok(false)
}
/// 拿附近長在地上的，no 是不能拿的地方。回傳有沒有做
pub async fn pluck(bot: &Client, fence: &Fence, lack: &Pile, shears: bool, no: impl Fn(BlockPos) -> bool) -> Try<bool> {
    let look = |me: BlockPos| -> azalea::Result<Vec<(BlockPos, &'static str, How)>> {
        let bad = BAD.lock().unwrap().clone();
        let world = bot.world()?;
        let world = world.read();
        let at = |p| world.get_block_state(p);
        let all = spots(at, me, lack, shears, |p| bad.contains(&p) || no(p) || fence.out(p));
        if all.is_empty() { return Ok(all); }
        let built = nether::others(at, me, WIDE, fence);
        Ok(all.into_iter().filter(|a| !see::close(a.0, &built)).collect())
    };
    if let Some(&(p, what, _)) = look(see::block_at(bot.position()?))?.first() {
        if act::aim(bot, p, false)?.is_none() && let Err(e) = go::hop_by(bot, fence, p, 60, 2).await { println!("        走不到 {what}：{e}"); BAD.lock().unwrap().push(p); return Ok(true); }
        act::halt(bot, see::block_at(bot.position()?)).await?;
        let of = || -> Try<i32> { Ok(act::count(bot, &vec![what.parse::<ItemKind>().map_err(|_| "沒有這種東西")?].into())?) };
        let had = of()?;
        let want = lack.get(what).copied().unwrap_or(1);
        // 站在同一個地方，伸手拿得到的都拿
        for (q, _, how) in look(see::block_at(bot.position()?))?.into_iter().filter(|a| a.1 == what).take(MANY * 4) {
            if of()? - had >= want.min(MANY as i32) { break; }
            if act::aim(bot, q, false)?.is_none() { if q == p { BAD.lock().unwrap().push(q); } continue; }
            if let Err(e) = take(bot, q, how).await { BAD.lock().unwrap().push(q); if e.to_string() == act::DISTURBED { return Err(e); } }
        }
        // 掉在旁邊的撿起來
        for _ in 0..40 { act::fetch(bot, fence, |k| k.to_str().trim_start_matches("minecraft:") == what)?; bot.wait_ticks(1).await; }
        act::press(bot, (None, false));
        println!("        找材料：{what} 拿到 {} 個，還缺 {} 個", of()? - had, (want - of()? + had).max(0));
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use BlockKind::*;
    /// 皮革不用出門找；要剪的，有剪刀才算
    #[test]
    fn seeks_only_what_is_out_there() {
        let lack = |all: &[&str]| all.iter().map(|k| (k.to_string(), 3)).collect::<Pile>();
        for (all, bare, sharp) in [(&[][..], false, false), (&["leather", "glass"], false, false), (&["oak_leaves", "white_wool", "leather"], false, true), (&["poppy"], true, true), (&["sugar_cane", "oak_leaves"], true, true)] {
            assert_eq!((seek(&lack(all), false), seek(&lack(all), true)), (bare, sharp), "{all:?}");
        }
    }
    /// 只挑缺的；甘蔗留最底下那格；沒有剪刀就不剪樹葉
    #[test]
    fn picks_only_what_is_missing() {
        let me = BlockPos::new(0, 64, 0);
        let at = |p: BlockPos| Some(match (p.x, p.y, p.z) { (_, ..64, _) => GrassBlock, (3, 64..=66, 0) => SugarCane, (2, 64, 2) => Cornflower, (1, 64, 1) => Poppy, (4, 66, 4) => OakLeaves, (5, 64, 0) => Pumpkin, _ => Air }.into());
        let lack: Pile = [("sugar_cane", 5), ("cornflower", 1), ("oak_leaves", 9), ("carved_pumpkin", 1)].map(|(k, n)| (k.to_string(), n)).into();
        let got = |shears: bool| spots(at, me, &lack, shears, |_| false).into_iter().map(|a| (a.0.x, a.0.y, a.1)).collect::<Vec<_>>();
        assert_eq!(got(false), [(2, 64, "cornflower"), (3, 65, "sugar_cane"), (3, 66, "sugar_cane")]);
        assert_eq!(got(true).len(), 5);
        assert!(spots(at, me, &lack, true, |p| p.x > 1).is_empty(), "別人家旁邊的不拿");
        assert!(spots(at, me, &Pile::new(), true, |_| false).is_empty());
    }
    /// 清單上的東西都是真的，要剪刀的也都在清單裡
    #[test]
    fn names_are_real() {
        for k in WILD { assert!(k.parse::<ItemKind>().is_ok(), "{k}"); }
        for (k, ..) in PLANTS { assert!(WILD.contains(&k), "{k}"); }
        for k in SHEARY { assert!(WILD.contains(&k), "{k}"); }
    }
}
