//! 釣魚：沒東西可蓋的時候去家附近的水邊釣，釣到的賣掉存錢。有魚竿才去，看到怪物、受傷或背包快滿就收竿。
//! 魚有沒有上鉤看伺服器送來的浮標狀態
use crate::{act::{self, Try}, build, ranch, see::{self, Fence}};
use azalea::{BlockPos, Vec3, ecs::query::With, prelude::*};
use azalea::block::BlockState;
use azalea::physics::collision::BlockWithShape;
use azalea::entity::metadata::{Biting, FishingBobber, Item};
use azalea::registry::builtin::{BlockKind, ItemKind};
use std::time::{Duration, Instant};

/// 離家幾格以內的水才去
const REACH: i32 = 48;
/// 一次最多釣多久
const LONG: Duration = Duration::from_secs(600);
/// 走到水邊最多花多久
const WALK: Duration = Duration::from_secs(120);
/// 甩一次最多等多久，一般 5 到 30 秒
const WAIT: u32 = 900;
/// 背包剩這麼多格就收竿
const ROOM: usize = 3;
/// 釣到幾次就回頭撿一次。掉在地上 5 分鐘會消失
const HEAP: u32 = 3;
/// 釣到的會飛過頭，掉在身後，幾格以內的都去撿
const NEAR: f64 = 9.;
/// 連續幾次甩不進水裡就換地方
const MISS: u32 = 3;

/// 站在 0、看著 1 那格水甩竿
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bank(BlockPos, BlockPos);

/// 釣到的會朝人飛過來、常常飛過頭，所以看背後：0 有牆擋住會掉在腳邊，1 一樣高，2 低一階會掉下去。浮標近的比較不會飛過頭
fn catches(at: impl Fn(BlockPos) -> Option<BlockState>, b: &Bank) -> (u8, i32) {
    let d = b.0 - b.1;
    let back = b.0 + BlockPos::new(d.x.signum(), 0, d.z.signum());
    let full = |p: BlockPos| at(p).is_some_and(|s| s.is_collision_shape_full());
    (if full(back.up(1)) && (full(back) || full(back.up(2))) { 0 } else if full(back) || full(back.down(1)) { 1 } else { 2 }, d.x.abs().max(d.z.abs()))
}
/// 離 home 近的水邊，好接魚的排前面。水要 3×3，上面兩格是空的；站的地方要踏實，看過去沒東西擋住
fn banks(at: impl Fn(BlockPos) -> Option<BlockState>, home: BlockPos) -> Vec<Bank> {
    let water = |p: BlockPos| at(p).is_some_and(|s| BlockKind::from(s) == BlockKind::Water);
    let air = |p: BlockPos| at(p).is_some_and(|s| s.is_air());
    let pool = |p: BlockPos| (-1..=1).all(|x| (-1..=1).all(|z| { let q = p + BlockPos::new(x, 0, z); water(q) && air(q.up(1)) && air(q.up(2)) }));
    let mut found = vec![];
    for x in -REACH..=REACH { for z in -REACH..=REACH { for y in -6..=4 {
        let p = home + BlockPos::new(x, y, z);
        if !water(p) || !pool(p) { continue; }
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] { for far in 3..=5 { for up in 1..=2 {
            let s = p + BlockPos::new(dx * far, up, dz * far);
            if !air(s) || !air(s.up(1)) || !at(s.down(1)).is_some_and(|b| b.is_collision_shape_full()) { continue; }
            if (1..far).all(|n| { let q = p + BlockPos::new(dx * n, 1, dz * n); (0..=up).all(|h| air(q.up(h))) }) { found.push(Bank(s, p)); }
        } } }
    } } }
    found.sort_by_key(|b| (catches(&at, b), b.0.distance_squared_to(home), b.0.x, b.0.z, b.1.x, b.1.z));
    found
}

pub fn rod(bot: &Client) -> azalea::Result<bool> { Ok(act::count(bot, &vec![ItemKind::FishingRod].into())? > 0) }
/// 釣得到的魚
pub const CATCH: [ItemKind; 4] = [ItemKind::Cod, ItemKind::Salmon, ItemKind::Pufferfish, ItemKind::TropicalFish];

/// 自己的浮標：離自己最近的那個
fn bobber(bot: &Client) -> azalea::Result<Option<azalea::EntityRef>> {
    let me = bot.position()?;
    Ok(see::near::<With<FishingBobber>>(bot)?.into_iter().find(|e| e.position().is_ok_and(|p| p.distance_to(me) < 10.)))
}
/// 掉在附近、不在水裡的東西在哪一格
fn drops(bot: &Client) -> azalea::Result<Vec<BlockPos>> {
    let me = bot.position()?;
    let near: Vec<BlockPos> = see::near::<With<Item>>(bot)?.into_iter().filter_map(|e| e.position().ok()).filter(|p| p.distance_to(me) < NEAR && (p.y - me.y).abs() < 4.).map(see::block_at).collect();
    let mut dry = vec![];
    for p in near { if BlockKind::from(act::block(bot, p)?) != BlockKind::Water { dry.push(p); } }
    Ok(dry)
}
/// 把釣到的撿起來。真的發生過：魚飛過頭掉在身後 4 格，釣了好幾條，背包裡一條都沒有
async fn gather(bot: &Client, fence: &Fence) -> Try {
    // 剛拉上來的還在飛
    bot.wait_ticks(20).await;
    for _ in 0..8 {
        let Some(&p) = drops(bot)?.first() else { break };
        if act::room(bot)? == 0 || !see::look(bot, &Fence::default())?.foes.is_empty() { break; }
        if ranch::toward(bot, fence, p, 8, 1).await.is_err() { break; }
        for _ in 0..30 { act::fetch(bot, fence, |_| true)?; bot.wait_ticks(1).await; }
        bot.walk(azalea::WalkDirection::None);
        bot.set_jumping(false);
    }
    act::halt(bot, see::block_at(bot.position()?)).await.or(Ok(()))
}
async fn walk_to(bot: &Client, fence: &Fence, to: BlockPos) -> Try {
    let walk = async { for _ in 0..40 { if see::block_at(bot.position()?) == to { return Try::Ok(()); } ranch::toward(bot, fence, to, 8, 0).await?; } Err("走不到水邊".into()) };
    tokio::time::timeout(WALK, walk).await.unwrap_or_else(|_| Err("太久還沒走到水邊".into()))
}
/// 還能不能繼續釣，不能的話說為什麼
fn stop(bot: &Client, hp: f32) -> Try<Option<&'static str>> {
    Ok(if bot.health()? < hp - 0.5 { Some("受傷了") }
        else if !see::look(bot, &Fence::default())?.foes.is_empty() || !act::menace(bot, act::WARY)?.is_empty() { Some("有怪物") }
        else if act::room(bot)? < ROOM { Some("背包快滿了") }
        else if !rod(bot)? { Some("魚竿壞了") } else { None })
}
/// 去釣一次魚
pub async fn trip(bot: &Client) -> Try {
    if !rod(bot)? { return Err("沒有魚竿".into()); }
    let home = build::door().ok_or("還沒有家")?;
    let fence = Fence { lit: crate::light::load(), farms: crate::farm::load(), ..Default::default() };
    let spots = { let world = bot.world()?; let world = world.read(); banks(|p| world.get_block_state(p), home) };
    // 人站在自己的領地裡。河在領地外幾格，往外甩不會動到別人的東西
    let land = build::land();
    let mine: Vec<&Bank> = spots.iter().filter(|b| land.as_ref().is_some_and(|l| l.holds(b.0))).collect();
    if mine.is_empty() { return Err(format!("站在領地裡釣不到水（外面有 {} 處）", spots.len()).into()); }
    // 好接魚的先，但是要走得到。真的發生過：選到東城牆外面的河邊，走不過去
    let mut good: Vec<BlockPos> = vec![];
    for b in &mine { if !good.contains(&b.0) { good.push(b.0); } if good.len() >= 32 { break; } }
    let mut near = None;
    for some in good.chunks(8) { near = crate::go::nearest(bot, &fence, some)?; if near.is_some() { break; } }
    let near = near.ok_or("沒有一處水邊走得到")?;
    let &&Bank(stand, pool) = mine.iter().find(|b| b.0 == near).unwrap();
    println!("        去 {} {} {} 釣魚", stand.x, stand.y, stand.z);
    walk_to(bot, &fence, stand).await?;
    let count = || CATCH.iter().try_fold(0, |n, &k| azalea::Result::Ok(n + act::count(bot, &vec![k].into())?));
    let (begin, had, hp) = (Instant::now(), count()?, bot.health()?);
    let (mut casts, mut miss, mut bites) = (0, 0, 0);
    let why = loop {
        if begin.elapsed() > LONG { break "時間到了"; }
        if let Some(why) = stop(bot, hp)? { break why; }
        if miss >= MISS { break "甩不進水裡"; }
        bot.hold(ItemKind::FishingRod)?;
        act::face(bot, Vec3::new(pool.x as f64 + 0.5, pool.y as f64 + 1., pool.z as f64 + 0.5)).await?;
        bot.wait_ticks(4).await;
        bot.start_use_item();
        casts += 1;
        let mut out = false;
        for t in 0..WAIT {
            bot.wait_ticks(1).await;
            match bobber(bot)? {
                Some(b) => { out = true; if b.get_component::<Biting>().is_some_and(|b| b.0) { bites += 1; break; } }
                // 浮標不見了，或根本沒甩出去
                None if out || t > 40 => break,
                None => {}
            }
            if t % 20 == 19 && stop(bot, hp)?.is_some() { break; }
        }
        miss = if out { 0 } else { miss + 1 };
        // 還在水裡就收回來。不在的話再點一下會變成又甩一次
        if bobber(bot)?.is_some() { bot.start_use_item(); }
        bot.wait_ticks(25).await;
        if bites >= HEAP { bites = 0; gather(bot, &fence).await?; walk_to(bot, &fence, stand).await?; }
    };
    if let Err(e) = gather(bot, &fence).await { println!("        釣到的沒撿完：{e}"); }
    let got = count()? - had;
    println!("        釣魚：{} 秒，甩 {casts} 次，釣到 {got} 條，{why}", begin.elapsed().as_secs());
    if got > 0 { crate::trace::mark(&format!("釣到 {got} 條魚")); }
    if casts > 3 && got == 0 { return Err("一條都沒釣到".into()); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 小水坑不釣，被擋住的不釣，站的地方不能懸空
    #[test]
    fn picks_a_bank() {
        let home = BlockPos::new(0, 64, 0);
        // x 10 到 14 是池子，水面在 63
        let pond = |wide: i32, wall: bool| move |p: BlockPos| Some(match (p.x, p.y, p.z) {
            (x, 63, z) if (10..10 + wide).contains(&x) && z.abs() <= 2 => BlockKind::Water,
            (9, 64, _) if wall => BlockKind::Stone,
            (_, ..=63, _) => BlockKind::Stone,
            _ => BlockKind::Air,
        }.into());
        let all = banks(pond(5, false), home);
        assert!(!all.is_empty());
        assert_eq!((all[0].0.y, all[0].1.y), (64, 63));
        assert!(all.iter().all(|b| pond(5, false)(b.0.down(1)) == Some(BlockKind::Stone.into())), "{all:?}");
        // 一樣高的地上，站近一點；背後有牆的先選
        assert_eq!(all[0].0.distance_squared_to(all[0].1), 10, "{:?}", all[0]);
        let back = |p: BlockPos| if p.x == 7 && (64..=66).contains(&p.y) { Some(BlockKind::Stone.into()) } else { pond(5, false)(p) };
        assert_eq!(banks(back, home)[0].0.x, 8, "背後那面牆");
        assert!(banks(pond(2, false), home).is_empty(), "太小");
        assert!(banks(pond(5, true), home).iter().all(|b| b.0.x != 8 && b.0.x != 7), "中間有牆");
    }
}
