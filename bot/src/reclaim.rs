//! 回收自己放的工作台和熔爐：用完就收回背包，下次直接拿出來用，不用再做新的。
//! 放過的位置都記下來，經過附近就順手收。沒有記錄的可能是別人的，不碰
use crate::{act::{self, Try}, build, go, home, nether, see::{self, Fence}};
use azalea::registry::builtin::{BlockKind, ItemKind};
use azalea::{BlockPos, prelude::*};
use std::{sync::Mutex, time::{Duration, Instant}};

/// 還沒收回來的，一行一個：x y z
const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/placed.txt");
/// 沒有要做別的事的時候，離這麼近就順路去收
pub const DETOUR: i32 = 16;
/// 這個高度以上算地面（帝國的地面是 63）。更深的都封在隧道裡，走不到，也很便宜，不專程去收
const SHALLOW: i32 = 60;
/// 專程去收的，離家最遠幾格、一趟最多幾個、最多花多久
const FAR: i32 = 100;
const BATCH: usize = 4;
const LONG: Duration = Duration::from_secs(180);
/// 隔幾 tick 專程去收一趟
pub const EVERY: u32 = 12000;
/// 這場試過收不到的
static BAD: Mutex<Vec<BlockPos>> = Mutex::new(vec![]);

fn read(s: &str) -> Vec<BlockPos> {
    let mut all: Vec<BlockPos> = s.lines().filter_map(|l| { let n: Vec<i32> = l.split_whitespace().filter_map(|n| n.parse().ok()).collect(); let [x, y, z] = n[..] else { return None }; Some(BlockPos::new(x, y, z)) }).collect();
    all.sort_by_key(|p| (p.x, p.y, p.z));
    all.dedup();
    all
}
fn load() -> Vec<BlockPos> { read(&std::fs::read_to_string(FILE).unwrap_or_default()) }
/// 地面上和地底各還有幾個沒收回來
pub fn left() -> [usize; 2] { split(&load()) }
fn split(all: &[BlockPos]) -> [usize; 2] { let up = all.iter().filter(|p| p.y >= SHALLOW).count(); [up, all.len() - up] }
fn save(all: &[BlockPos]) { if let Err(e) = crate::trial::save(FILE, all.iter().map(|p| format!("{} {} {}\n", p.x, p.y, p.z)).collect::<String>()) { println!("        放過的位置記不下來：{e}"); } }
/// 剛放了一個
pub fn note(p: BlockPos) { let mut all = load(); all.push(p); save(&all); }
fn forget(p: BlockPos) { let mut all = load(); all.retain(|q| *q != p); save(&all); }

fn item(k: BlockKind) -> Option<ItemKind> { match k { BlockKind::CraftingTable => Some(ItemKind::CraftingTable), BlockKind::Furnace => Some(ItemKind::Furnace), _ => None } }
/// 附近可以去收的，近的排前面
fn near(all: &[BlockPos], me: BlockPos, reach: i32, skip: &[BlockPos]) -> Vec<BlockPos> {
    let mut all: Vec<BlockPos> = all.iter().copied().filter(|p| nether::apart(*p, me) <= reach && (p.y - me.y).abs() <= 6 && !skip.contains(p)).collect();
    all.sort_by_key(|p| p.distance_squared_to(me));
    all
}

/// 專程去收的下一個：地面上、離家不太遠，離人最近的
fn pick(all: &[BlockPos], me: BlockPos, door: BlockPos, skip: &[BlockPos]) -> Option<BlockPos> {
    all.iter().copied().filter(|p| p.y >= SHALLOW && nether::apart(*p, door) <= FAR && !skip.contains(p)).min_by_key(|p| p.distance_squared_to(me))
}
/// 家裡的要留著用，收不到的不再試
fn skips() -> Vec<BlockPos> {
    let mut skip = BAD.lock().unwrap().clone();
    skip.extend(build::table());
    skip.extend(home::load().into_iter().flat_map(|h| h.stations()));
    skip
}
/// 有沒有值得專程去收的
pub fn waiting(me: BlockPos) -> bool { build::door().is_some_and(|d| pick(&load(), me, d, &skips()).is_some()) }
/// 專程出去收幾個，看到精英怪就停。回傳收了幾個
pub async fn errand(bot: &Client, fence: &Fence) -> Try<usize> {
    let door = build::door().ok_or("沒有家")?;
    let (begin, had) = (Instant::now(), load().len());
    if build::enclosed(see::block_at(bot.position()?)) { build::go_out(bot, fence).await?; }
    'next: for _ in 0..BATCH {
        let Some(p) = pick(&load(), see::block_at(bot.position()?), door, &skips()) else { break };
        // 太遠的地方還沒載入，所以一段一段走
        for _ in 0..10 {
            let me = see::block_at(bot.position()?);
            if nether::apart(p, me) <= 4 && (p.y - me.y).abs() <= 6 { break; }
            if begin.elapsed() > LONG || act::full(bot)? || !act::menace(bot, act::HORDE)?.is_empty() { break 'next; }
            if nether::apart(p, me) <= 40 && go::hop_by(bot, fence, p, 40, 2).await.is_ok() { continue; }
            let turn = ((p.z - me.z) as f64).atan2((p.x - me.x) as f64).to_degrees();
            if let Err(e) = go::detour(bot, fence, turn, 24f64.min(nether::apart(p, me).max(4) as f64)).await && e.to_string() == go::SPOTTED { break 'next; }
        }
        sweep(bot, fence, 6, false).await?;
        // 還在就是收不到，這場不再為了它跑
        if load().contains(&p) { BAD.lock().unwrap().push(p); }
    }
    Ok(had.saturating_sub(load().len()))
}

/// 收 reach 格內自己放過的，一次最多 3 個。fire 是還有東西要燒，熔爐先留著。回傳有沒有動過，動過的話背包和位置都要重新看
pub async fn sweep(bot: &Client, fence: &Fence, reach: i32, fire: bool) -> Try<bool> {
    let skip = skips();
    let me = see::block_at(bot.position()?);
    let mut moved = false;
    for p in near(&load(), me, reach, &skip).into_iter().take(3) {
        let Ok(s) = act::block(bot, p) else { continue }; // 還沒載入
        // 已經不在了，被別人收走或炸掉
        let Some(k) = item(s.into()) else { forget(p); continue };
        if fire && k == ItemKind::Furnace { continue; }
        if act::full(bot)? && act::count(bot, &k.into())? == 0 { return Ok(moved); }
        if !act::menace(bot, act::HORDE)?.is_empty() || crate::magic::seen(bot)?.first().is_some_and(|f| f.0 < 16.) { return Ok(moved); }
        // 後來有人在旁邊蓋了東西，就留著
        let built = { let world = bot.world()?; let world = world.read(); nether::others(|q| world.get_block_state(q), p, 0, fence) };
        if see::close(p, &built) { BAD.lock().unwrap().push(p); continue; }
        moved = true;
        match take(bot, fence, p, k).await {
            Ok(()) => { println!("        收回一個{}，在 {} {} {}，身上有 {} 個", if k == ItemKind::Furnace { "熔爐" } else { "工作台" }, p.x, p.y, p.z, act::count(bot, &k.into())?); forget(p); }
            // 東西已經不在那裡了，不要一直算成沒收
            Err(e) if e.to_string() == LOST => { println!("        {} {} {} 的{LOST}", p.x, p.y, p.z); forget(p); }
            Err(e) => { println!("        {} {} {} 的收不回來：{e}", p.x, p.y, p.z); if e.to_string() != act::DISTURBED && e.to_string() != go::SPOTTED { BAD.lock().unwrap().push(p); } }
        }
    }
    Ok(moved)
}
const LOST: &str = "拆了但沒撿到";
async fn take(bot: &Client, fence: &Fence, p: BlockPos, k: ItemKind) -> Try {
    // 走不到就挖過去，領地的地面附近不挖
    if act::aim(bot, p, false)?.is_none() && let Err(e) = go::hop_by(bot, fence, p, 40, 2).await {
        if build::land().is_some_and(|l| l.close(p)) || nether::apart(p, see::block_at(bot.position()?)) > 8 { return Err(e); }
        go::dig_by(bot, fence, p, 1).await?;
    }
    // 到了旁邊還是被擋住，就換四邊和上面試試。真的發生過：中間隔著籬笆，5 個都收不到
    for q in [p.north(1), p.south(1), p.east(1), p.west(1), p.up(1)] {
        if act::aim(bot, p, false)?.is_some() { break; }
        let _ = go::hop_by(bot, fence, q, 40, 0).await;
    }
    act::halt(bot, see::block_at(bot.position()?)).await?;
    let had = act::count(bot, &k.into())?;
    act::break_block(bot, p).await?;
    for _ in 0..60 {
        if act::count(bot, &k.into())? > had { break; }
        act::fetch(bot, fence, |i| i == k)?;
        bot.wait_ticks(1).await;
    }
    act::press(bot, (None, false));
    if act::count(bot, &k.into())? > had { Ok(()) } else { Err(LOST.into()) }
}

/// 身上有現成的，就直接拿出來放，不用先做木板或挖石頭。a 是原本要做的動作，fire 是在準備熔爐，
/// have 是身上有沒有工作台、熔爐，by 是旁邊有沒有
pub fn handy(a: usize, fire: bool, have: (bool, bool), by: (bool, bool), planks: u32) -> usize {
    if fire && have.1 && !by.1 { return 10; }
    if a == 5 && planks < 4 && have.0 && !by.0 { return 7; }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 記錄讀得回來、不重複；只挑附近的，家裡的和收不到的跳過
    #[test]
    fn finds_what_was_left_behind() {
        let all = read("1 64 2\n-300 70 5\n1 64 2\n壞掉的一行\n9 64 2\n1 90 2\n");
        assert_eq!(all.len(), 4);
        let me = BlockPos::new(0, 64, 0);
        let at = |x| BlockPos::new(x, 64, 2);
        assert_eq!(near(&all, me, DETOUR, &[]), [at(1), at(9)]);
        assert_eq!(near(&all, me, 5, &[]), [at(1)]);
        assert_eq!(near(&all, me, DETOUR, &[at(1)]), [at(9)]);
    }
    /// 專程去收的只挑地面上、離家不遠的，近的先
    #[test]
    fn goes_out_only_for_the_near_ones_above_ground() {
        let all = read("20 64 0\n60 64 0\n150 64 0\n5 30 0\n");
        let (me, door) = (BlockPos::new(50, 64, 0), BlockPos::new(0, 64, 0));
        assert_eq!(pick(&all, me, door, &[]), Some(BlockPos::new(60, 64, 0)));
        assert_eq!(pick(&all, me, door, &[BlockPos::new(60, 64, 0)]), Some(BlockPos::new(20, 64, 0)));
        assert_eq!(pick(&all, me, door, &[BlockPos::new(60, 64, 0), BlockPos::new(20, 64, 0)]), None);
        assert_eq!(split(&all), [3, 1]);
    }
    /// 身上有就拿出來放；旁邊已經有，或真的缺木板，就照原本的做
    #[test]
    fn uses_the_one_in_the_bag() {
        assert_eq!(handy(5, false, (true, false), (false, false), 0), 7);
        assert_eq!(handy(5, false, (true, false), (true, false), 0), 5, "旁邊有了，木板是要做東西的");
        assert_eq!(handy(5, false, (false, true), (false, false), 0), 5);
        assert_eq!(handy(2, true, (false, true), (false, false), 0), 10, "不用去挖石頭做新的");
        assert_eq!(handy(11, true, (true, true), (true, true), 0), 11);
        assert_eq!(handy(0, false, (true, true), (false, false), 0), 0);
    }
}
