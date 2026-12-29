//! 砍完整棵樹：先砍站著搆得到的，再站進樹幹的位置邊墊高邊往上砍，砍完把墊腳的挖掉下來，把木頭撿起來
use crate::{act::{self, Try}, see::{self, Fence}};
use azalea::prelude::*;
use azalea::registry::builtin::{BlockKind, ItemKind};
use azalea::{BlockPos, block::BlockState, physics::collision::BlockWithShape};
use std::collections::HashSet;

/// 一棵樹最多砍幾根，和最多往旁邊、往上找幾格
pub const MOST: usize = 80;
const REACH: (i32, i32) = (4, 32);

fn log(s: BlockState) -> bool { let k = BlockKind::from(s).to_str(); k.ends_with("_log") && !k.contains("stripped") }

/// 從 first 連在一起的同一種原木，斜的也算。比 first 低的只算一格，不會挖到地底
fn trunk(at: impl Fn(BlockPos) -> Option<BlockState>, first: BlockPos) -> Vec<BlockPos> {
    let Some(kind) = at(first).filter(|&s| log(s)).map(BlockKind::from) else { return vec![] };
    let (mut all, mut seen) = (vec![first], HashSet::from([first]));
    let mut n = 0;
    while n < all.len() && all.len() < MOST {
        let p = all[n];
        n += 1;
        for y in -1..=1 { for x in -1..=1 { for z in -1..=1 {
            let q = p + BlockPos::new(x, y, z);
            let d = q - first;
            if d.x.abs().max(d.z.abs()) > REACH.0 || !(-1..=REACH.1).contains(&d.y) || !seen.insert(q) { continue; }
            if at(q).is_some_and(|s| BlockKind::from(s) == kind) { all.push(q); }
        } } }
    }
    all.sort_by_key(|p| (p.y, p.x, p.z));
    all
}

/// 從 first 開始把整棵砍完。怪物靠近就先下來，砍到幾根算幾根
pub async fn whole(bot: &Client, fence: &Fence, first: BlockPos) -> Try { chop(bot, fence, first, None).await }
/// 自己種的樹，離自己的房子近也整棵砍。以後要蓋東西的地方上面的不碰
pub async fn own(bot: &Client, fence: &Fence, first: BlockPos) -> Try { chop(bot, fence, first, Some(crate::build::vacant(1).into_iter().collect())).await }
async fn chop(bot: &Client, fence: &Fence, first: BlockPos, mine: Option<HashSet<(i32, i32)>>) -> Try {
    let start = see::block_at(bot.position()?);
    let tree = {
        let world = bot.world()?;
        let world = world.read();
        let at = |p| world.get_block_state(p);
        // 靠近人蓋的東西的不碰，那可能是房子的柱子
        let built = if mine.is_some() { vec![] } else { see::theirs(see::buildings(at, first, REACH.0, &fence.farms), fence) };
        trunk(at, first).into_iter().filter(|&p| p == first || !see::close(p, &built) && mine.as_ref().is_none_or(|m| m.contains(&(p.x, p.z)))).collect::<Vec<_>>()
    };
    let kind = act::block(bot, first)?;
    act::break_block(bot, first).await?;
    let done = climb(bot, first, start, &tree).await;
    // 不管砍得怎樣都要下來
    let high = see::block_at(bot.position()?).y - start.y;
    for _ in 0..high.max(0) + 4 {
        if see::block_at(bot.position()?).y <= start.y { break; }
        if let Err(e) = act::down(bot).await {
            println!("        下不來：{e}");
            crate::home::guard(bot).await?;
        }
    }
    if high > 0 { println!("        墊高 {high} 格砍樹，下來了"); }
    done?;
    // 橡樹園缺樹苗的話打樹葉，一片大約 5% 會掉
    if BlockKind::from(kind) == BlockKind::OakLog && let Err(e) = seedlings(bot, first).await { println!("        樹葉沒打完：{e}"); }
    // 木頭會掉在四周
    if tree.len() > 1 {
        for _ in 0..16 {
            act::fetch(bot, fence, |k| k.to_str().ends_with("_log") || matches!(k, ItemKind::OakSapling | ItemKind::Apple))?;
            bot.wait_ticks(5).await;
        }
        bot.walk(azalea::WalkDirection::None);
    }
    Ok(())
}

/// 橡樹苗要留幾顆
const YOUNG: i32 = 24;
/// 樹苗不夠，或有金子卻沒有蘋果，就打搆得到的橡樹葉，最多 20 秒，怪物來了就停
async fn seedlings(bot: &Client, tree: BlockPos) -> Try {
    let have = || act::count(bot, &vec![ItemKind::OakSapling].into());
    let fruit = crate::smith::hungry(&crate::stock::with(&crate::stock::bag(bot)?, &crate::boxes::all()));
    let apples = || act::count(bot, &vec![ItemKind::Apple].into());
    if !fruit && have()? + crate::boxes::holds("oak_sapling") >= YOUNG || act::room(bot)? == 0 { return Ok(()); }
    let begin = std::time::Instant::now();
    let mut bad = HashSet::new();
    while begin.elapsed().as_secs() < 20 && if fruit { apples()? == 0 } else { have()? < YOUNG } && act::close(bot)?.is_none() {
        let me = see::block_at(bot.position()?);
        let mut next = None;
        for x in -4..=4 { for y in 0..=6 { for z in -4..=4 {
            let p = me + BlockPos::new(x, y, z);
            if next.is_some() || bad.contains(&p) || (p.x - tree.x).abs().max((p.z - tree.z).abs()) > 4 || BlockKind::from(act::block(bot, p)?) != BlockKind::OakLeaves { continue; }
            if act::aim(bot, p, false)?.is_some() { next = Some(p); }
        } } }
        let Some(p) = next else { break };
        if act::break_block(bot, p).await.is_err() { bad.insert(p); }
    }
    Ok(())
}
async fn climb(bot: &Client, first: BlockPos, start: BlockPos, tree: &[BlockPos]) -> Try {
    let mut bad: HashSet<BlockPos> = HashSet::from([first]);
    let mut moved = false;
    let (begin, hp) = (std::time::Instant::now(), bot.health()?);
    for _ in 0..200 {
        // 怪物來了、被射中，或砍太久，就先下來
        if act::close(bot)?.is_some() || bot.health()? < hp - 1. || begin.elapsed().as_secs() >= 90 { return Ok(()); }
        let me = see::block_at(bot.position()?);
        let mut left = vec![];
        for &p in tree { if !bad.contains(&p) && log(act::block(bot, p)?) { left.push(p); } }
        let Some(top) = left.iter().map(|p| p.y).max() else { return Ok(()) };
        // 腳下踩的留到最後，挖掉會掉下去
        let mut next = None;
        for &p in &left { if p != me.down(1) && act::aim(bot, p, false)?.is_some() { next = Some(p); break; } }
        if let Some(p) = next {
            if let Err(e) = act::break_block(bot, p).await {
                if e.to_string() == act::DISTURBED { return Ok(()); }
                bad.insert(p);
            }
            continue;
        }
        // 搆不到了。剩的比眼睛高才值得墊，身上還要有東西墊，附近不能有精英怪
        if top <= me.y + 1 || me.y - start.y >= REACH.1 || !act::elites(bot, 24.)?.is_empty() { return Ok(()); }
        if act::count(bot, &act::dirt())? + act::count(bot, &vec![ItemKind::Cobblestone].into())? == 0 { println!("        沒有東西可以墊，上面的搆不到"); return Ok(()); }
        if !moved {
            // 站到樹幹原本的位置，往上才會一路碰到樹幹
            moved = true;
            let foot = BlockPos::new(first.x, me.y, first.z);
            let near = (foot.x - me.x).abs() + (foot.z - me.z).abs() == 1;
            if near && act::block(bot, foot)?.is_collision_shape_empty() && act::block(bot, foot.up(1))?.is_collision_shape_empty() && act::block(bot, foot.down(1))?.is_collision_shape_full() { act::walk(bot, foot).await?; continue; }
        }
        act::up(bot).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::act::tests::flat;
    #[test]
    fn finds_the_whole_tree() {
        use BlockKind::*;
        // 12 格高的樹，上面有斜的樹枝；旁邊另一種樹和隔開的樹不算
        let mut put: Vec<(i32, i32, i32, BlockKind)> = (0..12).map(|y| (0, y, 0, OakLog)).collect();
        put.extend([(1, 9, 1, OakLog), (2, 10, 2, OakLog), (1, 0, 0, BirchLog), (-3, 0, 0, OakLog), (0, 12, 0, OakLeaves)]);
        let (_near, chunks) = flat(&put);
        let first = BlockPos::new(8, 70, 8);
        let all = trunk(|p| chunks.get_block_state(p), first);
        assert_eq!((all.len(), all[0], all.last().unwrap().y), (14, first, 81));
        assert!(trunk(|p| chunks.get_block_state(p), first.up(12)).is_empty(), "葉子不是樹幹");
    }
}
