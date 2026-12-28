//! 自己的橡樹園：領地裡以後也不蓋東西的空地，種橡樹苗，長大了砍來蓋房子，砍完馬上補種
use crate::{act::{self, Try}, boxes, build, fell, see::{self, Fence}};
use azalea::registry::builtin::{BlockKind, ItemKind};
use azalea::{BlockPos, block::BlockState, physics::collision::BlockWithShape, prelude::*};
use std::collections::HashSet;
use std::time::Instant;

/// 離蓋的東西幾格以上，樹葉才不會長進房子裡
const CLEAR: i32 = 3;
/// 樹跟樹隔幾格
const APART: i32 = 5;
/// 樹苗上面要空幾格才長得高
const SKY: i32 = 8;
/// 最多種幾棵
const MOST: usize = 24;

/// 從空地裡挑出樹的位置，彼此隔開
fn pick(all: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut got: Vec<(i32, i32)> = vec![];
    for &(x, z) in all { if got.len() < MOST && got.iter().all(|g| (g.0 - x).abs().max((g.1 - z).abs()) >= APART) { got.push((x, z)); } }
    got
}
#[derive(Debug, PartialEq)]
enum State { /** 可以種 */ Bare, /** 還在長 */ Young, /** 長好了，最下面那根原木在這裡 */ Grown }
fn soil(s: BlockState) -> bool { matches!(BlockKind::from(s), BlockKind::Dirt | BlockKind::GrassBlock | BlockKind::CoarseDirt | BlockKind::Podzol) }
/// 這一格要種在哪個高度、現在怎樣。base 是房子地板的高度。不是泥土或上面有東西就不種
fn spot(at: impl Fn(BlockPos) -> Option<BlockState>, x: i32, z: i32, base: i32) -> Option<(BlockPos, State)> {
    for y in (base - 5..=base + 8).rev() {
        let p = BlockPos::new(x, y, z);
        let s = at(p)?;
        if s.is_air() || act::replaceable(s) || BlockKind::from(s).to_str().ends_with("_leaves") { continue; }
        if BlockKind::from(s) == BlockKind::OakSapling { return Some((p, State::Young)); }
        if BlockKind::from(s) == BlockKind::OakLog {
            let mut low = p;
            while at(low.down(1)).is_some_and(|s| BlockKind::from(s) == BlockKind::OakLog) { low = low.down(1); }
            return soil(at(low.down(1))?).then_some((low, State::Grown));
        }
        let open = (1..=SKY).all(|n| at(p.up(n)).is_some_and(|s| s.is_air() || n == 1 && act::replaceable(s) && s.is_collision_shape_empty()));
        return (soil(s) && open).then_some((p.up(1), State::Bare));
    }
    None
}
/// 每一棵樹的位置和現在怎樣
fn look(bot: &Client) -> azalea::Result<Vec<(BlockPos, State)>> {
    let Some(door) = build::door() else { return Ok(vec![]) };
    let world = bot.world()?;
    let world = world.read();
    Ok(pick(&build::vacant(CLEAR)).into_iter().filter_map(|(x, z)| spot(|p| world.get_block_state(p), x, z, door.y)).collect())
}
fn saplings(bot: &Client) -> azalea::Result<i32> { act::count(bot, &vec![ItemKind::OakSapling].into()) }

/// 站在箱子旁邊：有地方要種，就把樹苗帶在身上
pub async fn pack(bot: &Client) -> Try {
    let want = look(bot)?.iter().filter(|s| s.1 != State::Young).count() as i32;
    if want == 0 || saplings(bot)? >= want || boxes::holds("oak_sapling") == 0 { return Ok(()); }
    let all = build::boxes(bot)?.ok_or("沒有箱子")?;
    boxes::some(bot, &all, "oak_sapling", 1).await
}
/// 去砍長好的，再把空的位置種上。最多 secs 秒
pub async fn tend(bot: &Client, fence: &Fence, secs: u64) -> Try {
    let begin = Instant::now();
    let (mut cut, mut put, mut bad) = (0, 0, HashSet::new());
    let (mut why, mut fails) = (String::new(), 0);
    // 一直做不到就不要耗在這裡
    while begin.elapsed().as_secs() < secs && fails < 4 {
        let me = see::block_at(bot.position()?);
        let left = saplings(bot)?;
        // 籬笆同一邊的先做完，長好的先砍，再來是最近的。真的發生過：裡外輪流挑，一直進出北門
        let next = look(bot)?.into_iter().filter(|(p, s)| !bad.contains(p) && (*s == State::Grown || *s == State::Bare && left > 0)).min_by_key(|(p, s)| (build::enclosed(*p) != build::enclosed(me), *s != State::Grown, p.distance_squared_to(me)));
        let Some((p, state)) = next else { break };
        if !act::menace(bot, act::WARY)?.is_empty() || !see::look(bot, fence)?.foes.is_empty() { why = "有怪物，先不管樹".into(); break; }
        crate::home::guard(bot).await?;
        let did = async {
            beside(bot, fence, p).await?;
            if state == State::Grown { fell::own(bot, fence, p).await } else { plant(bot, p).await }
        }.await;
        match did {
            Ok(()) if state == State::Grown => cut += 1,
            Ok(()) => { put += 1; bad.insert(p); }
            Err(e) => { println!("        樹 {} {} {} {state:?}：{e}", p.x, p.y, p.z); fails += 1; bad.insert(p); }
        }
        // 樹幹沒砍乾淨的話這趟不再試
        if state == State::Grown && BlockKind::from(act::block(bot, p)?) == BlockKind::OakLog { bad.insert(p); }
    }
    // 真的發生過：砍完樹在領地的東北角，走不出來，接著的狩獵 0 分鐘就結束。遠的話傳送回家再出門
    if cut + put + fails > 0 && build::door().is_some_and(|d| d.distance_squared_to(see::block_at(bot.position().unwrap_or_default())) > 24 * 24) && crate::home::warp(bot).await? { build::leave(bot).await?; }
    if cut + put > 0 || !why.is_empty() { println!("        橡樹園：砍了 {cut} 棵，種了 {put} 棵{}", if why.is_empty() { String::new() } else { format!("，{why}") }); }
    Ok(())
}
/// 走到 p 旁邊那格，要過籬笆就走門
async fn beside(bot: &Client, fence: &Fence, p: BlockPos) -> Try {
    build::pass(bot, fence, p).await?;
    if feet(bot, p, 1)?.is_empty() { clear(bot, fence, p).await?; }
    let by = *feet(bot, p, 1)?.first().ok_or("旁邊沒地方站")?;
    walk(bot, fence, by).await
}
/// p 的東西南北 far 格，站得下的地方，近的在前
fn stands(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos, p: BlockPos, far: i32) -> Vec<BlockPos> {
    let empty = |q: BlockPos| at(q).is_some_and(|s| s.is_collision_shape_empty());
    let mut all: Vec<BlockPos> = [(far, 0), (-far, 0), (0, far), (0, -far)].iter().flat_map(|&(x, z)| (-1..=1).map(move |y| p + BlockPos::new(x, y, z))).filter(|&q| empty(q) && empty(q.up(1)) && at(q.down(1)).is_some_and(|s| s.is_collision_shape_full())).collect();
    all.sort_by_key(|q| q.distance_squared_to(me));
    all
}
fn feet(bot: &Client, p: BlockPos, far: i32) -> azalea::Result<Vec<BlockPos>> {
    let me = see::block_at(bot.position()?);
    let world = bot.world()?;
    let world = world.read();
    Ok(stands(|q| world.get_block_state(q), me, p, far))
}
/// 從 from 直直走到樹幹 p 旁邊，擋住身體的樹葉，外面的在前
fn leaves(at: impl Fn(BlockPos) -> Option<BlockState>, from: BlockPos, p: BlockPos) -> Vec<BlockPos> {
    let (x, z) = ((p.x - from.x).signum(), (p.z - from.z).signum());
    let far = (p.x - from.x).abs().max((p.z - from.z).abs());
    (1..far).flat_map(|n| [2, 1, 0].map(|y| BlockPos::new(from.x + x * n, from.y + y, from.z + z * n))).filter(|&q| at(q).is_some_and(|s| BlockKind::from(s).to_str().ends_with("_leaves"))).collect()
}
/// 樹葉長得低，樹幹旁邊只剩一格高：站到樹外面，把擋路的樹葉打掉。
/// 真的發生過：四棵長好的橡樹都說旁邊沒地方站，一棵也砍不到
async fn clear(bot: &Client, fence: &Fence, p: BlockPos) -> Try {
    let mut why = "旁邊沒地方站".to_string();
    for from in [feet(bot, p, 3)?, feet(bot, p, 4)?].concat() {
        if let Err(e) = walk(bot, fence, from).await { why = e.to_string(); continue; }
        for _ in 0..9 {
            let next = { let world = bot.world()?; let world = world.read(); leaves(|q| world.get_block_state(q), from, p).first().copied() };
            let Some(q) = next else { break };
            crate::home::guard(bot).await?;
            if let Err(e) = act::break_block(bot, q).await { why = format!("樹葉打不掉：{e}"); break; }
        }
        if !feet(bot, p, 1)?.is_empty() { return Ok(()); }
    }
    Err(why.into())
}
async fn walk(bot: &Client, fence: &Fence, by: BlockPos) -> Try {
    for _ in 0..40 {
        if see::block_at(bot.position()?) == by { return act::halt(bot, by).await; }
        crate::home::guard(bot).await?;
        crate::ranch::toward(bot, fence, by, 8, 0).await?;
    }
    Err("走不到".into())
}
async fn plant(bot: &Client, p: BlockPos) -> Try {
    if !act::block(bot, p)?.is_air() { act::break_block(bot, p).await?; } // 雜草
    bot.hold(ItemKind::OakSapling)?;
    let on = p.down(1);
    act::face(bot, act::aim(bot, on, true)?.ok_or("看不到那塊地")?).await?;
    bot.block_interact(on);
    for _ in 0..30 { bot.wait_ticks(1).await; if BlockKind::from(act::block(bot, p)?) == BlockKind::OakSapling { return Ok(()); } }
    Err("伺服器沒讓它種下去".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::act::tests::flat;
    #[test]
    fn keeps_trees_apart() {
        let all: Vec<(i32, i32)> = (0..12).flat_map(|x| (0..12).map(move |z| (x, z))).collect();
        let got = pick(&all);
        assert_eq!(got.len(), 9);
        for (i, a) in got.iter().enumerate() { for b in &got[..i] { assert!((a.0 - b.0).abs().max((a.1 - b.1).abs()) >= APART); } }
    }
    #[test]
    fn knows_what_each_spot_needs() {
        use BlockKind::*;
        let see = |put: &[(i32, i32, i32, BlockKind)]| { let (_near, chunks) = flat(put); spot(|p| chunks.get_block_state(p), 8, 8, 70) };
        let p = BlockPos::new(8, 70, 8);
        assert_eq!(see(&[(0, -1, 0, GrassBlock)]), Some((p, State::Bare)));
        assert_eq!(see(&[(0, -1, 0, GrassBlock), (0, 0, 0, ShortGrass)]), Some((p, State::Bare)), "雜草不擋");
        assert_eq!(see(&[(0, -1, 0, Dirt), (0, 0, 0, OakSapling)]), Some((p, State::Young)));
        assert_eq!(see(&[(0, -1, 0, Dirt), (0, 0, 0, OakLog), (0, 1, 0, OakLog), (0, 2, 0, OakLog), (0, 3, 0, OakLeaves)]), Some((p, State::Grown)));
        assert_eq!(see(&[(0, -1, 0, Stone)]), None, "石頭上種不了");
        assert_eq!(see(&[(0, -1, 0, Dirt), (0, 5, 0, OakPlanks)]), None, "上面有東西");
        assert_eq!(see(&[(0, -1, 0, Stone), (0, 0, 0, OakLog)]), None, "不是長在土上的不是樹");
    }
    /// 四格高的橡樹，樹葉只離地一格：旁邊站不下，要從外面往裡打樹葉
    #[test]
    fn clears_low_leaves_from_outside() {
        use BlockKind::*;
        let mut put = vec![];
        for x in -4..=4 { for z in -4..=4 { put.push((x, -1, z, GrassBlock)); } }
        for x in -2..=2 { for z in -2..=2 { for y in 1..=2 { if (x, z) != (0, 0) { put.push((x, y, z, OakLeaves)); } } } }
        put.extend((0..4).map(|y| (0, y, 0, OakLog)));
        let (_near, chunks) = flat(&put);
        let (p, me) = (BlockPos::new(8, 70, 8), BlockPos::new(12, 70, 8));
        let at = |q| chunks.get_block_state(q);
        assert!(stands(at, me, p, 1).is_empty());
        let from = stands(at, me, p, 3)[0];
        assert_eq!(from, BlockPos::new(11, 70, 8));
        let cut = leaves(at, from, p);
        assert_eq!(cut, [(10, 72), (10, 71), (9, 72), (9, 71)].map(|(x, y)| BlockPos::new(x, y, 8)));
        let after = |q: BlockPos| if cut.contains(&q) { Some(Air.into()) } else { at(q) };
        assert_eq!(stands(after, me, p, 1), [BlockPos::new(9, 70, 8)]);
        assert!(leaves(after, from, p).is_empty());
    }
    #[test]
    fn real_land_has_room_for_trees() {
        if std::env::var("LAND").is_err() { return; }
        let got = pick(&build::vacant(CLEAR));
        println!("橡樹園 {} 棵：{got:?}", got.len());
        assert!(got.len() >= 8);
        let pen = build::pen().unwrap();
        println!("畜欄 {pen:?}");
        assert!((pen[2] - pen[0]) < 30 && (pen[3] - pen[1]) < 30, "畜欄不會大到佔掉整塊地");
        assert!(got.iter().all(|&(x, z)| x < pen[0] || z < pen[1] || x > pen[2] || z > pen[3]), "畜欄裡面不種樹");
    }
}
