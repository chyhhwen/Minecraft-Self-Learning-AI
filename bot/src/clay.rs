//! 做紅磚要的黏土：到水邊找看得到的黏土塊，站在岸上或浮在水面上挖，再撿浮上來的黏土球。
//! 露在外面的方解石也一起挖，白牆要用。不透視：從上面看下去看不到的都不算。
//! 太深的要憋氣潛下去，先不挖
use crate::{act::{self, Try}, go, home, see::{self, Fence}, stock};
use azalea::{BlockPos, Vec3, WalkDirection, block::{BlockState, fluid_state::{FluidKind, FluidState}}, prelude::*};
use azalea::ecs::query::With;
use azalea::entity::metadata::{Item, ItemItem};
use azalea::physics::collision::BlockWithShape;
use azalea::registry::builtin::{BlockKind, ItemKind};
use std::time::Duration;

/// 一趟最多幾秒
const TIME: u64 = 900;
/// 一趟最多撿幾個黏土球。一塊黏土掉 4 個，4 個紅磚才做得出一塊磚頭
const MOST: i32 = 384;
/// 家裡已經有這麼多還沒燒的，就先不去
pub const PILE: i32 = 512;
/// 看幾格內的
const LOOK: i32 = 40;
/// 水最多幾格深，浮在水面上才挖得到
const DEEP: i32 = 3;
/// 從眼睛到方塊最遠幾格
const REACH: f64 = 4.2;
/// 換幾次地方還是沒有就算了，一次走 40 格
const MOVES: u32 = 10;
/// 離帝國幾格以上才挖
const MARGIN: i32 = 4;
/// 往哪個方向找（度），下一趟接著用
const WAY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/clay.txt");
fn way() -> f64 { std::fs::read_to_string(WAY).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0.) }
fn aside(by: f64) -> Try { crate::trial::save(WAY, ((way() + by) % 360.).to_string())?; Ok(()) }

/// 從上面看得到這一格嗎：上面是空的，或只隔著 DEEP 格以內的水
fn bare(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos) -> bool {
    let over = (1..=DEEP + 1).map(|k| at(p.up(k))).find(|s| !s.is_some_and(go::wet));
    over.flatten().is_some_and(|s| s.is_collision_shape_empty() && FluidState::from(s).kind == FluidKind::Empty)
}
/// 這一格是要挖的嗎
fn wanted(s: BlockState, pale: bool) -> bool { match BlockKind::from(s) { BlockKind::Clay => true, BlockKind::Calcite => pale, _ => false } }
/// 可以待的地方：乾的地面，或浮在水面上。回傳眼睛大概在哪裡
fn post(at: impl Fn(BlockPos) -> Option<BlockState>, s: BlockPos) -> Option<Vec3> {
    let dry = |p| at(p).is_some_and(|s| s.is_collision_shape_empty() && FluidState::from(s).kind == FluidKind::Empty);
    if at(s.down(1)).is_some_and(|b| b.is_collision_shape_full()) && dry(s) && dry(s.up(1)) { return Some(s.center_bottom().up(1.62)); }
    (go::surface(&at, s) == Some(s)).then(|| s.center_bottom().up(1.9))
}
/// 挖 p 可以待在哪幾格，近的在前面。正上方的也算，站在黏土上就不行，挖掉會掉下去
fn posts(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos) -> Vec<BlockPos> {
    let top = p.center_bottom().up(1.);
    let mut all: Vec<(BlockPos, f64)> = (-3..=3).flat_map(|x| (-1..=DEEP).flat_map(move |y| (-3..=3).map(move |z| p + BlockPos::new(x, y, z))))
        .filter(|s| *s != p.up(1) || at(*s).is_some_and(go::wet))
        .filter_map(|s| Some((s, post(&at, s)?.distance_to(top)))).filter(|a| a.1 <= REACH).collect();
    all.sort_by(|a, b| a.1.total_cmp(&b.1).then((a.0.x, a.0.y, a.0.z).cmp(&(b.0.x, b.0.y, b.0.z))));
    all.into_iter().map(|a| a.0).collect()
}
/// me 附近看得到、挖得到的，近的在前面
fn seen(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos, pale: bool, no: impl Fn(BlockPos) -> bool) -> Vec<BlockPos> {
    let mut all: Vec<BlockPos> = (-LOOK..=LOOK).flat_map(|x| (-10..=8).flat_map(move |y| (-LOOK..=LOOK).map(move |z| me + BlockPos::new(x, y, z))))
        .filter(|&p| at(p).is_some_and(|s| wanted(s, pale)) && !no(p) && bare(&at, p)).collect();
    all.sort_by_key(|p| { let d = *p - me; (d.x * d.x + d.z * d.z + 3 * d.y * d.y, p.x, p.y, p.z) });
    all
}

fn balls(bot: &Client) -> azalea::Result<i32> { Ok(act::count(bot, &ItemKind::ClayBall.into())? + act::count(bot, &ItemKind::Calcite.into())?) }
/// 出門挖 want 個黏土球，再傳送回家
pub async fn haul(bot: &Client, want: i32) -> Try {
    let want = want.min(MOST).min(act::room(bot)?.saturating_sub(4) as i32 * 64);
    if want < 1 { return Err("背包放不下黏土".into()); }
    println!("        去水邊找黏土，要燒紅磚，想挖 {want} 個");
    crate::mood::topic("挖黏土", want as usize);
    let had = balls(bot)?;
    let fence = Fence { lit: crate::light::load(), farms: crate::farm::load(), ..Default::default() };
    let did = async {
        home::leave(bot).await?;
        tokio::time::timeout(Duration::from_secs(TIME), dig(bot, &fence, had + want)).await.unwrap_or_else(|_| Err("時間到了".into()))
    }.await;
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    let got = balls(bot)? - had;
    println!("        挖了 {got} 個黏土和方解石{}", did.as_ref().err().map_or(String::new(), |e| format!("，{e}")));
    crate::trace::mark(&format!("到水邊挖了 {got} 個黏土"));
    if let Err(e) = go::ashore(bot, &fence).await { println!("        {e}"); }
    for _ in 0..4 {
        if home::warp(bot).await.unwrap_or(false) { return if got > 0 { Ok(()) } else { Err("沒有找到黏土".into()) }; }
        home::guard(bot).await?;
        bot.wait_ticks(200).await;
    }
    Err("挖完黏土回不了家".into())
}
async fn dig(bot: &Client, fence: &Fence, want: i32) -> Try {
    let (mut bad, mut moved, mut missed): (Vec<BlockPos>, u32, u32) = (vec![], 0, 0);
    while balls(bot)? < want {
        crate::mood::topic("挖黏土", (want - balls(bot)?).max(0) as usize);
        if act::room(bot)? < 2 { return Err("背包滿了".into()); }
        if !crate::brawl::dread(bot, act::WARY)?.is_empty() { aside(50.)?; return Err("有精英怪，先回家".into()); }
        home::guard(bot).await?;
        if bot.health()? <= act::HURT { return Err("血不夠，先回家".into()); }
        let me = see::block_at(bot.position()?);
        let pale = stock::WANT.lock().unwrap().contains(&ItemKind::Calcite);
        // 連續三塊都挖不了，多半是別人的領地，走遠一點
        let next = if missed >= 3 { None } else {
            let chunks = bot.world()?.read().chunks.clone();
            let at = |p| chunks.get_block_state(p);
            let built = see::theirs(see::buildings(at, me, LOOK + 3, &fence.farms), fence);
            let all = seen(at, me, pale, |p| bad.contains(&p) || crate::build::empire(p, MARGIN) || see::close(p, &built));
            let (eye, reach) = (bot.eye_position()?, bot.attributes()?.block_interaction_range.calculate() - 0.3);
            // 在這裡就挖得到的先挖。不挖自己站的那一塊
            if let Some(&p) = all.iter().find(|&&p| p != me.down(1) && act::sight(&chunks, eye, reach, p, false).is_some()) { Some((p, me)) }
            else if all.is_empty() { None } else {
                let spots: std::collections::HashMap<BlockPos, BlockPos> = all.iter().take(24).rev().flat_map(|&p| posts(at, p).into_iter().map(move |s| (s, p))).collect();
                let way = go::ways().iter().find_map(|doors| go::tour(at, fence, doors, me, all[0], |s| spots.contains_key(&s)));
                way.and_then(|w| w.last().map(|m| m.to)).map(|s| (spots[&s], s))
            }
        };
        let Some((at, by)) = next else {
            (moved, missed) = (moved + 1, 0);
            if moved > MOVES { aside(130.)?; return Err("走了很遠還是沒看到黏土".into()); }
            println!("        這附近看不到黏土，再走遠一點");
            go::ashore(bot, fence).await?;
            if let Err(e) = go::detour(bot, fence, way(), 40.).await {
                println!("        {e}");
                aside(50.)?;
                if e.to_string() == go::BOXED && home::warp(bot).await.unwrap_or(false) { println!("        換個方向重新出門"); home::leave(bot).await?; }
            }
            continue;
        };
        let did = async {
            if see::block_at(bot.position()?) != by { go::hop(bot, fence, by, 200).await?; float(bot).await?; }
            act::break_block(bot, at).await
        }.await;
        match did { Ok(()) => (moved, missed) = (0, 0), Err(e) => { println!("        挖不到黏土 {} {} {}：{e}", at.x, at.y, at.z); bad.push(at); missed += 1; } }
        float(bot).await?;
        gather(bot, fence).await?;
    }
    Ok(())
}
/// 在水裡的話浮上來，頭出水了才停
async fn float(bot: &Client) -> Try {
    for _ in 0..40 {
        if !bot.physics()?.is_in_water() { break; }
        let chunks = bot.world()?.read().chunks.clone();
        if !crate::swim::under(|p| chunks.get_block_state(p), bot.eye_position()?) { break; }
        act::press(bot, (None, true));
        bot.wait_ticks(1).await;
    }
    act::press(bot, (None, false));
    Ok(())
}
/// 撿旁邊的。黏土球在水裡會浮起來，游到它那一格就撿得到。撿不到就算了
async fn gather(bot: &Client, fence: &Fence) -> Try {
    bot.wait_ticks(8).await; // 等它浮上來
    for _ in 0..4 {
        let me = bot.position()?;
        let drop = see::near::<With<Item>>(bot)?.into_iter().filter(|e| e.get_component::<ItemItem>().is_some_and(|i| matches!(i.0.kind(), ItemKind::ClayBall | ItemKind::Calcite))).filter_map(|e| e.position().ok()).find(|p| p.distance_to(me) < 6.);
        let Some(p) = drop else { break };
        let chunks = bot.world()?.read().chunks.clone();
        let at = |p| chunks.get_block_state(p);
        let b = see::block_at(p);
        let Some(to) = go::surface(at, b).or_else(|| [b, b.up(1)].into_iter().find(|&s| post(at, s).is_some())) else { break };
        if see::block_at(me) == to { bot.wait_ticks(10).await; continue; }
        if let Err(e) = go::hop(bot, fence, to, 12).await { println!("        撿不到黏土：{e}"); break; }
        float(bot).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 高度 64 以下是土。x 0 到 5 是 deep 格深的水池，池底是黏土
    fn pool(deep: i32, p: BlockPos) -> Option<BlockState> {
        let pond = (0..6).contains(&p.x) && (0..6).contains(&p.z);
        Some(if p.y > 64 { BlockKind::Air } else if pond && p.y > 64 - deep { BlockKind::Water } else if pond && p.y == 64 - deep { BlockKind::Clay } else { BlockKind::Dirt }.into())
    }
    #[test]
    fn sees_clay_under_shallow_water() {
        for deep in 1..=6 { assert_eq!(bare(|p| pool(deep, p), BlockPos::new(2, 64 - deep, 2)), deep <= DEEP, "{deep}"); }
        // 埋在土裡的看不到
        let buried = BlockPos::new(-3, 62, 0);
        assert!(!bare(|p| if p == buried { Some(BlockKind::Clay.into()) } else { pool(1, p) }, buried));
        assert_eq!(seen(|p| pool(2, p), BlockPos::new(-4, 65, 2), false, |_| false).len(), 36);
        assert!(seen(|p| pool(5, p), BlockPos::new(-4, 65, 2), false, |_| false).is_empty());
    }
    #[test]
    fn stands_ashore_or_floats() {
        for deep in 1..=DEEP {
            let at = |p| pool(deep, p);
            // 中間的浮在水面上挖，邊邊的站在岸上就挖得到
            let mid = posts(at, BlockPos::new(3, 64 - deep, 3));
            assert!(mid.iter().any(|s| at(*s).is_some_and(go::wet)), "{deep} {mid:?}");
            let side = posts(at, BlockPos::new(0, 64 - deep, 3));
            assert!(deep > 2 || side.iter().any(|s| s.y == 65 && s.x < 0), "{deep} {side:?}");
            assert!(mid.iter().chain(&side).all(|&s| post(at, s).is_some()));
        }
        // 乾的地上不站在要挖的那一塊上面
        let dry = BlockPos::new(-3, 64, 0);
        let at = |p| if p == dry { Some(BlockKind::Clay.into()) } else { pool(1, p) };
        assert!(!posts(at, dry).contains(&dry.up(1)) && !posts(at, dry).is_empty());
    }
    #[test]
    fn takes_calcite_only_when_wanted() {
        let at = |p: BlockPos| if p == BlockPos::new(-3, 64, 0) { Some(BlockKind::Calcite.into()) } else { pool(1, p) };
        let n = |pale| seen(at, BlockPos::new(-4, 65, 2), pale, |_| false).len();
        assert_eq!((n(false), n(true)), (36, 37));
    }
}
