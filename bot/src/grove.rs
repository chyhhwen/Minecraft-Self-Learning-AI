//! 自己的橡樹園：領地裡以後也不蓋東西的空地，種橡樹苗，長大了砍來蓋房子，砍完馬上補種。
//! 甘蔗也在這裡：種在領地的水邊，收的時候留最底下一截，會再長
use crate::{act::{self, Try}, boxes, build, fell, see::{self, Fence}};
use azalea::registry::{builtin::{BlockKind, ItemKind}, holder::default::VANILLA_TAGS, tags::blocks as tag};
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
/// 甘蔗最多種幾叢，隔一格種一叢，打水和釣魚才有地方站
const CANES: usize = 16;
/// 箱子裡有這麼多甘蔗就不再種也不再收。蓋完整個帝國的書櫃大約要這麼多
const PLENTY: i32 = 270;

/// 種哪一種
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Crop { Oak, Cane }
impl Crop {
    /// 種下去的東西，和種好以後是什麼方塊
    fn seed(self) -> (ItemKind, BlockKind) { match self { Crop::Oak => (ItemKind::OakSapling, BlockKind::OakSapling), Crop::Cane => (ItemKind::SugarCane, BlockKind::SugarCane) } }
    fn name(self) -> &'static str { match self { Crop::Oak => "橡樹園", Crop::Cane => "甘蔗" } }
}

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
/// 水邊的這一格：有沒有種甘蔗、長高了沒。能種在什麼上面看遊戲自己的標籤，那塊的旁邊一定要有水。
/// 比 base 低的岸不種，整地的時候會清掉再填土
fn bank(at: impl Fn(BlockPos) -> Option<BlockState>, x: i32, z: i32, base: i32) -> Option<(BlockPos, State)> {
    let cane = |p: BlockPos| at(p).is_some_and(|s| BlockKind::from(s) == BlockKind::SugarCane);
    let wet = |p: BlockPos| at(p).is_some_and(crate::go::wet);
    for y in (base - 5..=base + 4).rev() {
        let p = BlockPos::new(x, y, z);
        let s = at(p)?;
        if cane(p) {
            let mut low = p;
            while cane(low.down(1)) { low = low.down(1); }
            return Some((low, if p == low { State::Young } else { State::Grown }));
        }
        // 橡樹園的樹葉會蓋過來
        if s.is_air() || act::replaceable(s) && !wet(p) || BlockKind::from(s).to_str().ends_with("_leaves") { continue; }
        let open = (1..=3).all(|n| at(p.up(n)).is_some_and(|s| s.is_air() || n == 1 && s.is_collision_shape_empty()));
        let damp = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(a, b)| wet(p + BlockPos::new(a, 0, b)));
        return (VANILLA_TAGS[tag::SUPPORTS_SUGAR_CANE].contains(&s.into()) && y + 1 >= base && damp && open).then_some((p.up(1), State::Bare));
    }
    None
}
/// 種好的都算，再從離 door 近的水邊挑空的，隔一格種一叢。no 是不能種的地方，旁邊沒地方站的也不種
fn banks(at: impl Fn(BlockPos) -> Option<BlockState>, land: &[(i32, i32)], door: BlockPos, no: impl Fn(BlockPos) -> bool) -> Vec<(BlockPos, State)> {
    let (mut got, mut bare): (Vec<_>, Vec<_>) = land.iter().filter_map(|&(x, z)| bank(&at, x, z, door.y)).partition(|s| s.1 != State::Bare);
    bare.retain(|s| !no(s.0) && !stands(&at, door, s.0, 1).is_empty());
    bare.sort_by_key(|s| (s.0.distance_squared_to(door), s.0.x, s.0.z));
    for s in bare { if got.len() < CANES && got.iter().all(|g| (g.0.x - s.0.x).abs().max((g.0.z - s.0.z).abs()) > 1) { got.push(s); } }
    got
}
/// 每一棵樹或每一叢甘蔗的位置和現在怎樣
fn look(bot: &Client, crop: Crop) -> azalea::Result<Vec<(BlockPos, State)>> {
    let Some(door) = build::door() else { return Ok(vec![]) };
    let world = bot.world()?;
    let world = world.read();
    let at = |p| world.get_block_state(p);
    Ok(match crop {
        Crop::Oak => pick(&build::vacant(CLEAR)).into_iter().filter_map(|(x, z)| spot(at, x, z, door.y)).collect(),
        // 離蓋的東西兩格內的水，整地時會填掉。樹苗旁邊和小麥田裡也不種
        Crop::Cane => {
            let (trees, farms) = (pick(&build::vacant(CLEAR)), crate::farm::load());
            banks(at, &build::vacant(4), door, |p| trees.iter().any(|t| (t.0 - p.x).abs().max((t.1 - p.z).abs()) <= 1) || farms.iter().any(|f| f.has(p)))
        }
    })
}
/// 甘蔗夠多了，不用再種也不用再收
fn enough(crop: Crop) -> bool { crop == Crop::Cane && boxes::holds("sugar_cane") >= PLENTY }

/// 站在箱子旁邊：有地方要種，就把樹苗或甘蔗帶在身上
pub async fn pack(bot: &Client, crop: Crop) -> Try {
    let seed = crop.seed().0;
    let name = boxes::name(seed);
    if enough(crop) || boxes::holds(&name) == 0 { return Ok(()); }
    // 樹砍了要補種，甘蔗收了會自己長
    let want = look(bot, crop)?.iter().filter(|s| s.1 == State::Bare || crop == Crop::Oak && s.1 == State::Grown).count() as i32;
    if act::count(bot, &vec![seed].into())? >= want { return Ok(()); }
    let all = build::boxes(bot)?.ok_or("沒有箱子")?;
    boxes::some(bot, &all, &name, 1).await
}
/// 去砍長好的，再把空的位置種上。最多 secs 秒
pub async fn tend(bot: &Client, fence: &Fence, crop: Crop, secs: u64) -> Try {
    if enough(crop) { return Ok(()); }
    let begin = Instant::now();
    let (mut cut, mut put, mut bad) = (0, 0, HashSet::new());
    let (mut why, mut fails) = (String::new(), 0);
    // 一直做不到就不要耗在這裡
    while begin.elapsed().as_secs() < secs && fails < 4 {
        let me = see::block_at(bot.position()?);
        let left = act::count(bot, &vec![crop.seed().0].into())?;
        // 籬笆同一邊的先做完，長好的先砍，再來是最近的。真的發生過：裡外輪流挑，一直進出北門
        let next = look(bot, crop)?.into_iter().filter(|(p, s)| !bad.contains(p) && (*s == State::Grown || *s == State::Bare && left > 0)).min_by_key(|(p, s)| (build::enclosed(*p) != build::enclosed(me), *s != State::Grown, p.distance_squared_to(me)));
        let Some((p, state)) = next else { if crop == Crop::Cane && left > 0 && look(bot, crop)?.is_empty() { why = "領地的水邊沒有地方種".into(); } break };
        if !act::menace(bot, act::WARY)?.is_empty() || !see::look(bot, fence)?.foes.is_empty() { why = "有怪物，先不管".into(); break; }
        crate::home::guard(bot).await?;
        let did = async {
            beside(bot, fence, p).await?;
            match (state == State::Grown, crop) { (true, Crop::Oak) => fell::own(bot, fence, p).await, (true, Crop::Cane) => reap(bot, fence, p).await, _ => plant(bot, p, crop).await }
        }.await;
        match did {
            Ok(()) if state == State::Grown => cut += 1,
            Ok(()) => { put += 1; bad.insert(p); }
            Err(e) => { println!("        {} {} {} {} {state:?}：{e}", crop.name(), p.x, p.y, p.z); fails += 1; bad.insert(p); }
        }
        // 樹幹沒砍乾淨的，和收過的甘蔗，這趟不再試
        if state == State::Grown && matches!(BlockKind::from(act::block(bot, p)?), BlockKind::OakLog | BlockKind::SugarCane) { bad.insert(p); }
    }
    // 真的發生過：砍完樹在領地的東北角，走不出來，接著的狩獵 0 分鐘就結束。遠的話傳送回家再出門
    if cut + put + fails > 0 && build::door().is_some_and(|d| d.distance_squared_to(see::block_at(bot.position().unwrap_or_default())) > 24 * 24) && crate::home::warp(bot).await? { build::leave(bot).await?; }
    if cut + put > 0 || !why.is_empty() { println!("        {}：收了 {cut} 棵，種了 {put} 棵{}", crop.name(), if why.is_empty() { String::new() } else { format!("，{why}") }); }
    Ok(())
}
/// 走到 p 旁邊那格，要過籬笆就走門
pub async fn beside(bot: &Client, fence: &Fence, p: BlockPos) -> Try {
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
/// 收甘蔗：只打第二截，上面的會跟著掉下來，最底下那截留著
async fn reap(bot: &Client, fence: &Fence, p: BlockPos) -> Try {
    act::break_block(bot, p.up(1)).await?;
    for _ in 0..40 { act::fetch(bot, fence, |k| k == ItemKind::SugarCane)?; bot.wait_ticks(1).await; }
    act::press(bot, (None, false));
    Ok(())
}
async fn plant(bot: &Client, p: BlockPos, crop: Crop) -> Try {
    let (seed, young) = crop.seed();
    if !act::block(bot, p)?.is_air() { act::break_block(bot, p).await?; } // 雜草
    bot.hold(seed)?;
    let on = p.down(1);
    act::face(bot, act::aim(bot, on, true)?.ok_or("看不到那塊地")?).await?;
    bot.block_interact(on);
    for _ in 0..30 { bot.wait_ticks(1).await; if BlockKind::from(act::block(bot, p)?) == young { return Ok(()); } }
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
    /// 照 wiki 的規則：那塊要能種、旁邊同一層要有水，斜的和底下的不算。長到兩截以上才收
    #[test]
    fn plants_cane_only_beside_water() {
        use BlockKind::*;
        let see = |put: &[(i32, i32, i32, BlockKind)]| { let (_near, chunks) = flat(put); bank(|p| chunks.get_block_state(p), 8, 8, 70) };
        let p = BlockPos::new(8, 70, 8);
        let lake = (1, -1, 0, Water);
        for k in [GrassBlock, Dirt, CoarseDirt, RootedDirt, Podzol, Mycelium, Sand, RedSand, MossBlock, Mud] { assert_eq!(see(&[lake, (0, -1, 0, k)]), Some((p, State::Bare)), "{k:?}"); }
        for k in [Farmland, Gravel, Clay, Stone, OakPlanks, Water] { assert_eq!(see(&[lake, (0, -1, 0, k)]), None, "{k:?}"); }
        assert_eq!(see(&[]), None, "旁邊沒有水");
        assert_eq!(see(&[(1, -1, 1, Water), (0, -2, 0, Water)]), None, "斜的和底下的水不算");
        assert_eq!(see(&[lake, (0, 0, 0, ShortGrass)]), Some((p, State::Bare)), "雜草不擋");
        for (x, z) in [(1, 0), (-1, 0), (0, 1), (0, -1)] { assert!(see(&[(x, -1, z, Water)]).is_some(), "{x} {z}"); }
        assert_eq!(see(&[(1, 0, 0, Water), (-1, -2, 0, Water)]), None, "高一格、低一格的水不算");
        for y in 1..=2 { assert_eq!(see(&[lake, (0, y, 0, OakLeaves)]), None, "上面 {y} 格有樹葉，長不高"); }
        assert_eq!(see(&[(1, -2, 0, Water), (0, -1, 0, Air), (0, -2, 0, Dirt)]), None, "比地面低的岸整地會填掉");
        assert_eq!(see(&[lake, (0, 0, 0, Water)]), None, "在水裡種不了");
        assert_eq!(see(&[lake, (0, 0, 0, SugarCane)]), Some((p, State::Young)));
        for high in 1..=3 { assert_eq!(see(&(0..=high).map(|y| (0, y, 0, SugarCane)).chain([lake, (0, 4, 0, OakLeaves)]).collect::<Vec<_>>()), Some((p, State::Grown)), "{} 截，樹葉蓋過來也收得到", high + 1); }
    }
    /// 種好的一定還在名單上，新的隔一格挑，湖邊留得下打水站的地方
    #[test]
    fn leaves_room_to_stand_at_the_lake() {
        use BlockKind::*;
        let mut put: Vec<_> = (-8..8).flat_map(|x| (0..3).map(move |z| (x, -1, z, Water))).collect();
        put.push((3, 0, -1, SugarCane));
        let (_near, chunks) = flat(&put);
        let land: Vec<(i32, i32)> = (0..16).flat_map(|x| (0..16).map(move |z| (x, z))).collect();
        let door = BlockPos::new(8, 70, 4);
        let got = banks(|p| chunks.get_block_state(p), &land, door, |_| false);
        assert!(got.contains(&(BlockPos::new(11, 70, 7), State::Young)));
        assert!(got.len() > 8 && got.len() <= CANES, "{got:?}");
        assert!(got.iter().all(|(p, _)| p.y == 70 && [7, 11].contains(&p.z)), "只在湖的兩邊 {got:?}");
        for (i, a) in got.iter().enumerate() { for b in &got[..i] { assert!((a.0.x - b.0.x).abs().max((a.0.z - b.0.z).abs()) > 1); } }
        // 不能種的那邊就不種，種過的還是要收
        let got = banks(|p| chunks.get_block_state(p), &land, door, |p| p.z == 7);
        assert_eq!(got.iter().filter(|a| a.0.z == 7).count(), 1);
    }
    /// 三條水中間夾著土：先種離門近的，種到 16 叢為止；四面都是水的小島沒地方站，不種；種過頭的也都要收
    #[test]
    fn stops_at_sixteen_and_skips_islands() {
        use BlockKind::*;
        let ditch: Vec<_> = (-8..8).flat_map(|x| [-7, -3, 1, 5].map(|z| (x, -1, z, Water))).collect();
        let land: Vec<(i32, i32)> = (0..16).flat_map(|x| (0..16).map(move |z| (x, z))).collect();
        let door = BlockPos::new(8, 70, 0);
        let see = |put: &[(i32, i32, i32, BlockKind)]| { let (_near, chunks) = flat(put); banks(|p| chunks.get_block_state(p), &land, door, |_| false) };
        let got = see(&ditch);
        assert_eq!(got.len(), CANES);
        assert!(got.iter().all(|a| a.0.z <= 6), "先種離門近的 {got:?}");
        let grown: Vec<_> = (-8..8).flat_map(|x| [-6, 0].map(|z| (x, 0, z, SugarCane))).collect();
        assert_eq!(see(&[ditch, grown].concat()).len(), 32, "種過頭的都要收");
        let island: Vec<_> = (-8..8).flat_map(|x| (-8..8).map(move |z| (x, -1, z, Water))).filter(|w| (w.0, w.2) != (0, 0)).collect();
        assert_eq!(see(&island), []);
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
