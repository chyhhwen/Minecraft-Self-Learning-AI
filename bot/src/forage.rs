//! 順路找材料：探險的時候看到蓋東西缺的花、甘蔗、南瓜、樹葉、草和羊毛，就過去拿。
//! 只拿野外的，別人蓋的東西旁邊和自己家裡的都不碰。甘蔗留最底下一格，會再長。
//! 做料理要的肉和牛奶、做書櫃要的皮革也在這裡找，見 feast.rs
use crate::{act::{self, Try}, boxes, build, feast, go, nether, ranch, see::{self, Fence}, stock::Pile};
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
/// 這些缺了要留意，背包滿了也不丟
pub const WILD: [&str; 11] = ["cornflower", "poppy", "dandelion", "pink_tulip", "oxeye_daisy", "sugar_cane", "carved_pumpkin", "oak_leaves", "short_grass", "white_wool", "leather"];
/// 這幾種要有剪刀
const SHEARY: [&str; 4] = ["carved_pumpkin", "oak_leaves", "short_grass", "white_wool"];
/// 看幾格內的
const WIDE: i32 = 14;
/// 近的沒有，就看這麼遠。走了 STRIDE 格再重新看一次，看一次要花一點時間
const FAR: i32 = 48;
const STRIDE: i32 = 16;
/// 上次往遠處看的時候站在哪裡
static SEEN: Mutex<Option<BlockPos>> = Mutex::new(None);
/// 走到一個地方，伸手拿得到的最多拿幾個
const MANY: usize = 24;
/// 這場拿不到的，不再試
static BAD: Mutex<Vec<BlockPos>> = Mutex::new(vec![]);
/// 這場追不到的動物
static LOST: Mutex<Vec<i32>> = Mutex::new(vec![]);

/// 缺的東西裡有沒有要用剪刀的
pub fn sheary(lack: &Pile) -> bool { SHEARY.iter().any(|k| lack.contains_key(*k)) }
/// 缺的東西裡有沒有出門找得到的。沒有剪刀就拿不到要剪的
pub fn seek(lack: &Pile, shears: bool) -> bool { feast::game(lack) || WILD.iter().any(|k| (shears || !SHEARY.contains(k)) && lack.contains_key(*k)) }
/// wide 格內可以拿的，近的在前面：在哪裡、拿來做什麼、怎麼拿
fn spots(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos, wide: i32, lack: &Pile, shears: bool, no: impl Fn(BlockPos) -> bool) -> Vec<(BlockPos, &'static str, How)> {
    let want: Vec<_> = PLANTS.iter().filter(|p| lack.get(p.0).is_some_and(|&n| n > 0) && (shears || !matches!(p.2, How::Shear | How::Carve))).collect();
    if want.is_empty() { return vec![]; }
    let mut all: Vec<_> = (-wide..=wide).flat_map(|x| (-4..=5).flat_map(move |y| (-wide..=wide).map(move |z| me + BlockPos::new(x, y, z)))).filter_map(|p| {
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
    if pluck(bot, fence, lack, shears, mine).await? || visit(bot, fence, lack, shears, mine).await? { return Ok(true); }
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
    if feast::game(lack) { graze(bot, fence, lack).await } else { Ok(false) }
}
/// 料理要的肉和牛奶、書櫃要的皮革：看到野外的牛、豬、羊就過去。柵欄裡的、有名字的、別人蓋的東西旁邊的都不碰。回傳有沒有做
async fn graze(bot: &Client, fence: &Fence, lack: &Pile) -> Try<bool> {
    let (me, gates) = (see::block_at(bot.position()?), build::gates(bot)?);
    let all: Vec<(EntityRef, EntityKind, BlockPos)> = see::animals(bot)?.into_iter().filter_map(|e| { let (k, p) = (e.kind().ok()?, see::block_at(e.position().ok()?)); Some((e, k, p)) }).filter(|a| !ranch::penned(&gates, a.2)).collect();
    if all.is_empty() || !act::menace(bot, act::WARY)?.is_empty() { return Ok(false); }
    let hides = lack.get("leather").copied().unwrap_or(0);
    let mut short = feast::short(&feast::larder(bot, &boxes::all())?);
    if hides > 0 { short.insert("leather".into(), hides); }
    let bucket = act::count(bot, &ItemKind::Bucket.into())? > 0;
    for (i, milk) in feast::prey(&all.iter().map(|a| (a.1, ranch::local(&gates, a.2))).collect::<Vec<_>>(), &short, bucket) {
        let (e, k, p) = &all[i];
        let id = e.minecraft_id()?.0;
        if nether::apart(*p, me) > FAR || (p.y - me.y).abs() > 12 || fence.out(*p) || fence.farms.iter().any(|f| f.has(*p) || f.has(p.down(1))) || LOST.lock().unwrap().contains(&id) { continue; }
        let built = { let world = bot.world()?; let world = world.read(); nether::others(|q| world.get_block_state(q), *p, 0, fence) };
        if see::close(*p, &built) { continue; }
        let name = match k { EntityKind::Cow => "牛", EntityKind::Pig => "豬", _ => "羊" };
        println!("        找材料：看到{name}，在 {} 格外，過去{}", nether::apart(*p, me), if milk { "擠牛奶" } else if hides > 0 && *k == EntityKind::Cow { "打來拿皮革" } else { "打來做料理" });
        let skin = || act::count(bot, &vec![ItemKind::Leather].into());
        let had = skin()?;
        let did = tokio::time::timeout(std::time::Duration::from_secs(90), async {
            ranch::near(bot, fence, e).await?;
            if milk { return milk_from(bot, e).await; }
            act::hunt(bot, fence, see::block_at(e.position().map_err(|_| "動物不見了")?)).await?;
            // 一隻會掉好幾塊
            for _ in 0..30 { act::fetch(bot, fence, |k| feast::GAME.iter().any(|g| k.to_str().trim_start_matches("minecraft:") == g.0) || k == ItemKind::Leather)?; bot.wait_ticks(1).await; }
            Ok(())
        }).await.unwrap_or_else(|_| Err("追太久了".into()));
        act::press(bot, (None, false));
        match did {
            Ok(()) => { let got = skin()? - had; if got > 0 { println!("        找材料：皮革拿到 {got} 張，還缺 {} 張", (hides - got).max(0)); } let left = feast::short(&feast::larder(bot, &boxes::all())?); println!("        找材料：拿到了，{}", if left.is_empty() { "料理要的都齊了".into() } else { "還缺 ".to_string() + & left.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join("、") }); }
            Err(e) => { println!("        {name}沒拿成：{e}"); LOST.lock().unwrap().push(id); }
        }
        return Ok(true);
    }
    Ok(false)
}
/// 站在牛旁邊，拿空桶子擠一桶
async fn milk_from(bot: &Client, cow: &EntityRef) -> Try {
    let of = || act::count(bot, &vec![ItemKind::MilkBucket].into());
    let had = of()?;
    bot.hold(ItemKind::Bucket)?;
    for _ in 0..3 {
        act::face(bot, cow.position().map_err(|_| "牛不見了")?.up(0.9)).await?;
        cow.interact();
        for _ in 0..10 { bot.wait_ticks(1).await; if of()? > had { return Ok(()); } }
    }
    Err("擠不到牛奶".into())
}
/// 近的沒有就往遠處看，看到就走過去拿。每一種缺的都一樣找，不用先知道在哪裡。回傳有沒有做。
/// 真的發生過：領地北邊外面 8 格就有甘蔗，只看 14 格內，路過好幾天都沒拿
async fn visit(bot: &Client, fence: &Fence, lack: &Pile, shears: bool, no: impl Fn(BlockPos) -> bool) -> Try<bool> {
    let me = see::block_at(bot.position()?);
    { let mut seen = SEEN.lock().unwrap(); if seen.is_some_and(|p| nether::apart(p, me) < STRIDE) { return Ok(false); } *seen = Some(me); }
    let found = {
        let bad = BAD.lock().unwrap().clone();
        let world = bot.world()?;
        let world = world.read();
        let at = |p| world.get_block_state(p);
        let mut all = spots(at, me, FAR, lack, shears, |p| bad.contains(&p) || no(p) || fence.out(p));
        let mut got = None;
        // 別人蓋的東西旁邊不拿。一次看一片，最多看 4 片
        for _ in 0..4 {
            let Some(&(p, what, _)) = all.first() else { break };
            if !see::close(p, &nether::others(at, p, WIDE, fence)) { got = Some((p, what)); break; }
            all.retain(|a| nether::apart(a.0, p) > WIDE);
        }
        got
    };
    let Some((p, what)) = found else { return Ok(false) };
    println!("        找材料：看到 {what}，在 {} 格外，走過去拿", nether::apart(p, me));
    let went = async {
        build::pass(bot, fence, p).await?;
        for _ in 0..40 {
            if nether::apart(see::block_at(bot.position()?), p) <= 2 { return Try::Ok(()); }
            // 有怪物不是走不到，等一下再重新看
            if !act::menace(bot, act::WARY)?.is_empty() { *SEEN.lock().unwrap() = None; return Err(act::DISTURBED.into()); }
            ranch::toward(bot, fence, p, 8, 2).await?;
        }
        Err("走太久了".into())
    }.await;
    match went {
        Ok(()) => { pluck(bot, fence, lack, shears, no).await?; }
        Err(e) if e.to_string() == act::DISTURBED => return Err(e),
        Err(e) => { println!("        走不到 {what}：{e}"); BAD.lock().unwrap().push(p); *SEEN.lock().unwrap() = None; }
    }
    Ok(true)
}
/// 拿附近長在地上的，no 是不能拿的地方。回傳有沒有做
pub async fn pluck(bot: &Client, fence: &Fence, lack: &Pile, shears: bool, no: impl Fn(BlockPos) -> bool) -> Try<bool> {
    let look = |me: BlockPos| -> azalea::Result<Vec<(BlockPos, &'static str, How)>> {
        let bad = BAD.lock().unwrap().clone();
        let world = bot.world()?;
        let world = world.read();
        let at = |p| world.get_block_state(p);
        let all = spots(at, me, WIDE, lack, shears, |p| bad.contains(&p) || no(p) || fence.out(p));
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
    /// 要剪的，有剪刀才算；缺皮革也要出門找牛
    #[test]
    fn seeks_only_what_is_out_there() {
        let lack = |all: &[&str]| all.iter().map(|k| (k.to_string(), 3)).collect::<Pile>();
        for (all, bare, sharp) in [(&[][..], false, false), (&["glass"], false, false), (&["leather", "glass"], true, true), (&["oak_leaves", "white_wool"], false, true), (&["poppy"], true, true), (&["sugar_cane", "oak_leaves"], true, true)] {
            assert_eq!((seek(&lack(all), false), seek(&lack(all), true)), (bare, sharp), "{all:?}");
        }
    }
    /// 只挑缺的；甘蔗留最底下那格；沒有剪刀就不剪樹葉
    #[test]
    fn picks_only_what_is_missing() {
        let me = BlockPos::new(0, 64, 0);
        let at = |p: BlockPos| Some(match (p.x, p.y, p.z) { (_, ..64, _) => GrassBlock, (3, 64..=66, 0) => SugarCane, (2, 64, 2) => Cornflower, (1, 64, 1) => Poppy, (4, 66, 4) => OakLeaves, (5, 64, 0) => Pumpkin, _ => Air }.into());
        let lack: Pile = [("sugar_cane", 5), ("cornflower", 1), ("oak_leaves", 9), ("carved_pumpkin", 1)].map(|(k, n)| (k.to_string(), n)).into();
        let got = |shears: bool| spots(at, me, WIDE, &lack, shears, |_| false).into_iter().map(|a| (a.0.x, a.0.y, a.1)).collect::<Vec<_>>();
        assert_eq!(got(false), [(2, 64, "cornflower"), (3, 65, "sugar_cane"), (3, 66, "sugar_cane")]);
        assert_eq!(got(true).len(), 5);
        assert!(spots(at, me, WIDE, &lack, true, |p| p.x > 1).is_empty(), "別人家旁邊的不拿");
        assert!(spots(at, me, WIDE, &Pile::new(), true, |_| false).is_empty());
        // 14 格外的甘蔗，近的看不到，往遠處看才看得到
        let lake = |p: BlockPos| Some(match (p.x, p.y, p.z) { (_, ..64, _) => GrassBlock, (30, 64..=66, -20) => SugarCane, _ => Air }.into());
        let seen = |wide: i32| spots(lake, me, wide, &lack, false, |_| false).first().map(|a| a.0);
        assert_eq!((seen(WIDE), seen(FAR)), (None, Some(BlockPos::new(30, 65, -20))));
    }
    /// 清單上的東西都是真的，要剪刀的也都在清單裡
    #[test]
    fn names_are_real() {
        for k in WILD { assert!(k.parse::<ItemKind>().is_ok(), "{k}"); }
        for (k, ..) in PLANTS { assert!(WILD.contains(&k), "{k}"); }
        for k in SHEARY { assert!(WILD.contains(&k), "{k}"); }
    }
}
