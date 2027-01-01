//! 走到指定的座標，被埋住就自己挖出來。給人把角色移到定點用的，AI 玩的時候只用到游上岸。
//! 只挖天然的土、石頭和礦，還有自己腳下那根鵝卵石柱；不挖旁邊有水的，也只在起點附近挖。
use crate::{State, act, see::{self, Fence}};
use azalea::block::{BlockState, fluid_state::{FluidKind, FluidState}};
use azalea::physics::collision::BlockWithShape;
use azalea::prelude::*;
use azalea::bot::direction_looking_at;
use azalea::{BlockPos, Vec3, WalkDirection};
use mc_self_learn::world::Block;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::time::Duration;

/// 離起點幾格以內可以挖
const DIG: i32 = 12;
/// 找路的時候，離起點和終點最遠看到幾格外
const ROOM: i32 = 24;
/// 要繞過城牆的時候看多遠。帝國約 95 格寬，人在一頭、出口在另一頭也找得到
const WIDE: i32 = 100;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way { Walk, Down, Up, Swim }
/// 走一步：先挖掉 dig（照順序），再到 to
#[derive(Clone, Debug)]
pub struct Move { pub way: Way, pub dig: Vec<BlockPos>, pub to: BlockPos }

/// 指令是 go 就走過去，是 way 就只印出打算怎麼走。做完就離線
pub async fn go(bot: Client, state: State, to: BlockPos, really: bool) {
    let r = tokio::select! {
        r = tokio::time::timeout(Duration::from_secs(2400), travel(&bot, to, really)) => r.unwrap_or_else(|_| Err("40 分鐘內沒走到".into())),
        _ = crate::play::died(&state) => Err("死了".into()),
    };
    println!("{}", r.map_or_else(|e| format!("沒走到：{e}"), |_| if really { "走到了".into() } else { "只看路線，沒有動".into() }));
    bot.disconnect();
}

/// 人離家很遠，要去的地方卻在家裡：不是自己走出來的，傳送回去，不要用走的
fn strayed(me: BlockPos, to: BlockPos, home: BlockPos) -> bool { crate::nether::apart(me, home) > 72 && crate::nether::apart(to, home) <= 64 }

pub async fn travel(bot: &Client, to: BlockPos, really: bool) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // 真的發生過：在家整理箱子，伺服器重開前把她送到 180 格外的重生點，她一路走回箱子前面，在城牆外被四隻精英怪打死
    if really && let Some(home) = crate::build::door() && strayed(see::block_at(bot.position()?), to, home) {
        println!("        忽然離家很遠，傳送回去");
        if !retreat(bot).await? { return Err("離家太遠又傳不回去，先不走".into()); }
    }
    if really { rise(bot).await?; } // 泡在水裡會一直扣血，不能等
    bot.wait_ticks(40).await; // 等四周載入
    if really && let Err(e) = crate::wings::hop(bot, to).await { println!("        飛到一半：{e}"); }
    if really { hike(bot, to).await?; }
    let start = see::block_at(bot.position()?);
    for _ in 0..30 {
        let me = see::block_at(bot.position()?);
        let doors = crate::build::wickets();
        let path = {
            let world = bot.world()?;
            let world = world.read();
            let doors = floored(|p| world.get_block_state(p), &doors);
            plan(|p| ajar(world.get_block_state(p), p, &doors), start, me, to, |p| (p.x, p.z) == (to.x, to.z) && (p.y - to.y).abs() <= 2).ok_or("找不到路")?
        };
        println!("從 {} {} {} 走 {} 步，要挖 {} 格：", me.x, me.y, me.z, path.len(), path.iter().map(|m| m.dig.len()).sum::<usize>());
        for m in path.iter().filter(|m| m.way != Way::Walk || !m.dig.is_empty()) {
            let dig: Vec<String> = m.dig.iter().map(|&p| format!("{} {} {}（{}）", p.x, p.y, p.z, name(bot, p))).collect();
            println!("        {:?} 到 {} {} {}，挖 {}", m.way, m.to.x, m.to.y, m.to.z, dig.join("、"));
        }
        if !really { return Ok(()); }
        match follow(bot, &path, false).await {
            Ok(()) => return Ok(()),
            Err(e) => println!("        {e}，重新找路"),
        }
        bot.walk(WalkDirection::None);
        bot.set_jumping(false);
        rise(bot).await?;
        bot.wait_ticks(10).await;
    }
    Err("重找 30 次路還是走不到".into())
}

/// 只是路過的時候要認哪些門：先只認籬笆的，不然半路會走進小屋又出來。都沒有路，可能人就在小屋裡，才連小屋的也開
pub fn ways() -> [Vec<BlockPos>; 2] { [crate::build::posterns(), crate::build::wickets()] }
/// 八個方向都沒有路
pub const BOXED: &str = "四面都走不出去";
/// 走到一半看到怪物，馬上要處理，不用等
pub const SPOTTED: &str = "看到怪物，先停";
/// 往 turn 度那邊走 far 格左右，那邊不通就換方向。不挖東西，也不踩自己種的小麥
pub async fn detour(bot: &Client, fence: &Fence, turn: f64, far: f64) -> act::Try { stray(bot, fence, turn, far, 0.).await }
/// 同上，但是看得到 alert 格內有普通怪物也先停下來，換成用魔法打
pub async fn patrol(bot: &Client, fence: &Fence, turn: f64, far: f64, alert: f64) -> act::Try { stray(bot, fence, turn, far, alert).await }
/// 要試的方向和距離：先八個方向都走 far 格，都不通才試一半遠和 12 格。
/// 真的發生過：在河邊的轉角，40 格外八個方向都是水或別人的地，近一點其實有路
fn tries(turn: f64, far: f64) -> Vec<(f64, f64)> {
    let mut all = vec![far];
    all.extend([far / 2., 12.].into_iter().filter(|&d| d >= 12. && d < far));
    all.dedup();
    all.into_iter().flat_map(|d| (0..8).map(move |n| (turn + n as f64 * 45., d))).collect()
}
async fn stray(bot: &Client, fence: &Fence, turn: f64, far: f64, alert: f64) -> act::Try {
    let me = see::block_at(bot.position()?);
    let doors = ways();
    let path = {
        let chunks = bot.world()?.read().chunks.clone();
        doors.iter().find_map(|doors| tries(turn, far).into_iter().enumerate().find_map(|(n, (turn, far))| {
            let mid = leg(me, me + BlockPos::new(100, 0, 0), turn, far);
            // 想去的那個方向隔著城牆的話，繞遠一點也去。別的方向只看附近
            let room = if n == 0 && far >= 20. { WIDE } else { ROOM };
            scout(|p| chunks.get_block_state(p), fence, doors, me, mid, |p| (p.x - mid.x).abs().max((p.z - mid.z).abs()) <= 3, room)
        })).ok_or(BOXED)?
    };
    // 邊走邊看，精英怪靠近就停。真的發生過：一次走 20 格不看四周，走完才發現精英怪在 4 格外，被打死了。
    // 出發時就在附近、還不算近的，只要沒有更靠近就繼續走開，不然會走一步停一步
    let start = bot.position()?;
    let wary = act::menace(bot, act::WARY)?.first().map(|f| f.center_bottom().distance_to(start)).filter(|&d| d > act::CLOSE).map_or(act::WARY, |d| d - 1.5);
    let watch = async {
        loop {
            bot.wait_ticks(5).await;
            match act::menace(bot, wary) { Ok(all) if all.is_empty() => {} Ok(_) => return Err(SPOTTED.into()), Err(e) => return Err(e.into()) }
            if alert > 0. && crate::magic::marks(bot)?.first().is_some_and(|f| (crate::magic::least(f.3, false)..=alert).contains(&f.0)) { return Err(SPOTTED.into()); }
        }
    };
    let did = tokio::select! { d = follow(bot, &path, false) => d, d = watch => d };
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    did
}

/// 離開受保護的重生點：往同一個方向走，走到離這裡 FAR 格外。走不通就偏一點
pub async fn depart(bot: &Client, fence: &Fence, turn: f64) -> act::Try {
    const FAR: f64 = 120.;
    let from = bot.position()?;
    let (mut turn, mut fails) = (turn, 0);
    for _ in 0..24 {
        if bot.position()?.distance_to(from) >= FAR { println!("        離開了 {FAR} 格"); return Ok(()); }
        if let Err(e) = detour(bot, fence, turn, 24.).await {
            if e.to_string() == SPOTTED { return Err(e); } // 有怪物，先處理
            fails += 1;
            if fails > 6 { return Err(e); }
            turn += 50.;
        }
    }
    Err("走不到夠遠的地方".into())
}
/// 還沒被打到的話，用指令傳送回家，比跑的安全。戰鬥中伺服器不給傳，不到一秒就知道
pub async fn retreat(bot: &Client) -> azalea::Result<bool> {
    let from = bot.position()?;
    if !crate::build::door().is_some_and(|d| d.center().distance_to(from) > 24.) { return Ok(false); }
    crate::ticket::run(bot, "/home estate");
    for _ in 0..14 { bot.wait_ticks(1).await; if bot.position()?.distance_to(from) > 20. { bot.wait_ticks(20).await; return Ok(true); } }
    Ok(false)
}

/// foe 附近不能走
fn shun(p: BlockPos, foes: &[BlockPos], far: i32) -> bool { foes.iter().any(|f| (f.x - p.x).abs().max((f.z - p.z).abs()) <= far && (f.y - p.y).abs() <= 3) }
/// 從 foe 往反方向是幾度，東邊是 0
fn away(me: BlockPos, foe: BlockPos) -> f64 { ((me.z - foe.z) as f64).atan2((me.x - foe.x) as f64).to_degrees() }

/// 在地面上往怪物的反方向衝刺 far 格左右，正後方不通就偏一點。不挖東西
pub async fn flee(bot: &Client, fence: &Fence, foes: &[BlockPos], far: f64) -> act::Try {
    let path = escape(bot, fence, foes, far)?.ok_or("沒有路可以逃")?;
    tread(bot, &path, true).await
}
/// 照 path 走，走完或中途不行都停下來
pub async fn tread(bot: &Client, path: &[Move], fast: bool) -> act::Try {
    let did = follow(bot, path, fast).await;
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    did
}
/// 逃得掉的路，沒有就是 None
pub fn escape(bot: &Client, fence: &Fence, foes: &[BlockPos], far: f64) -> azalea::Result<Option<Vec<Move>>> {
    let me = see::block_at(bot.position()?);
    let Some(&foe) = foes.first() else { return Ok(None) };
    let path = {
        let world = bot.world()?;
        let world = world.read();
        // 已經貼在身邊的話，自己站的地方也算在附近，所以小一點
        let near = 3.min((foe.x - me.x).abs().max((foe.z - me.z).abs()) - 1).max(0);
        let get = |p| if fence.out(p) || shun(p, foes, near) || fence.crop(p, me) { Some(BlockKind::Cactus.into()) } else { world.get_block_state(p) };
        [0., 40., -40., 80., -80.].iter().find_map(|turn| {
            let mid = leg(me, me + BlockPos::new(100, 0, 0), away(me, foe) + turn, far);
            plan(get, me + BlockPos::new(1000, 0, 1000), me, mid, |p| (p.x - mid.x).abs().max((p.z - mid.z).abs()) <= 4)
        })
    };
    Ok(path)
}

/// 在地底往精英怪的反方向挖 10 格。別人蓋的東西旁邊不挖
pub async fn tunnel(bot: &Client, fence: &Fence, foes: &[BlockPos]) -> act::Try {
    let me = see::block_at(bot.position()?);
    let foe = *foes.first().ok_or("沒有怪物")?;
    let path = {
        let world = bot.world()?;
        let world = world.read();
        burrow(|p| world.get_block_state(p), fence, me, foes, foe).ok_or("沒有地方可以挖出去")?
    };
    tread(bot, &path, true).await
}
fn burrow(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, fence: &Fence, me: BlockPos, foes: &[BlockPos], foe: BlockPos) -> Option<Vec<Move>> {
    let built = see::theirs(see::buildings(at, me, DIG, &fence.farms), fence);
    let get = |p: BlockPos| if shun(p, foes, 1) { Some(BlockKind::Cactus.into()) } else { spare(at, fence, &built, p) };
    let (dx, dz) = (me.x - foe.x, me.z - foe.z);
    let goal = leg(me, me + BlockPos::new(100, 0, 0), away(me, foe), 10.);
    plan(get, me, me, goal, |p| (p.x - me.x).abs().max((p.z - me.z).abs()) >= 10 && (p.x - me.x) * dx + (p.z - me.z) * dz > 0)
}

/// 走不到的時候，挖過去離 to 這麼多格以內。只挖天然的和自己補的石頭，蓋的東西旁邊不挖，也盡量不挖通洞穴
pub async fn dig_by(bot: &Client, fence: &Fence, to: BlockPos, by: i32) -> act::Try {
    let me = see::block_at(bot.position()?);
    let path = {
        let world = bot.world()?;
        let world = world.read();
        bore(|p| world.get_block_state(p), fence, me, to, by).ok_or("挖過去也到不了")?
    };
    tread(bot, &path, false).await
}
fn bore(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, fence: &Fence, me: BlockPos, to: BlockPos, by: i32) -> Option<Vec<Move>> {
    let built = see::theirs(see::buildings(at, me, DIG, &fence.farms), fence);
    let get = |p: BlockPos| if fence.crop(p, me) { Some(BlockKind::Cactus.into()) } else { spare(at, fence, &built, p) };
    let near = |p: BlockPos| (p.x - to.x).abs().max((p.y - to.y).abs()).max((p.z - to.z).abs()) <= by;
    seek(get, me, me, to, near, &Rules { dig: DIG, room: 6, cave: 0, mouth: 6, shun: &|_, _| false }).filter(|p| p.len() <= 24)
}

/// 找路挖東西時看到的世界：不能去的地方當成仙人掌，別人蓋的東西旁邊當成挖不動的，自己補的鵝卵石當成天然的石頭。
/// 最後那個很重要：把自己封起來以後，四面都是鵝卵石，不認得就挖不出去
pub fn spare(at: impl Fn(BlockPos) -> Option<BlockState>, fence: &Fence, built: &[BlockPos], p: BlockPos) -> Option<BlockState> {
    if fence.out(p) { Some(BlockKind::Cactus.into()) } else if see::close(p, built) && at(p).is_some_and(|s| see::solid(s).is_some()) { Some(BlockKind::Bedrock.into()) } else { at(p).map(|s| if act::own(p, s) { BlockKind::Stone.into() } else { s }) }
}

/// 太遠的地方還沒載入，找不到路。所以一段一段走，走到剩 LEG 格以內。路上不挖東西
async fn hike(bot: &Client, to: BlockPos) -> act::Try {
    for _ in 0..40 {
        let me = see::block_at(bot.position()?);
        if ((to.x - me.x) as f64).hypot((to.z - me.z) as f64) <= LEG { return Ok(()); }
        let doors = ways();
        let path = {
            let world = bot.world()?;
            let world = world.read();
            doors.iter().find_map(|doors| {
                let doors = floored(|p| world.get_block_state(p), doors);
                // 前面不通就往旁邊繞
                [0., 40., -40., 80., -80.].iter().find_map(|&turn| {
                    let mid = leg(me, to, turn, LEG);
                    plan(|p| ajar(world.get_block_state(p), p, &doors), me + BlockPos::new(1000, 0, 1000), me, mid, |p| (p.x - mid.x).abs().max((p.z - mid.z).abs()) <= 5)
                })
            }).ok_or("找不到路")?
        };
        println!("從 {} {} {} 往前走 {} 步", me.x, me.y, me.z, path.len());
        if let Err(e) = follow(bot, &path, false).await { println!("        {e}，重新找路"); }
        bot.walk(WalkDirection::None);
        bot.set_jumping(false);
        rise(bot).await?;
    }
    Err("走了 40 段還是沒到".into())
}
const LEG: f64 = 32.;
/// 從 me 往 to 的方向轉 turn 度，再走 far 格會到哪裡
fn leg(me: BlockPos, to: BlockPos, turn: f64, far: f64) -> BlockPos {
    let a = ((to.z - me.z) as f64).atan2((to.x - me.x) as f64) + turn.to_radians();
    me + BlockPos::new((a.cos() * far).round() as i32, 0, (a.sin() * far).round() as i32)
}

/// 柵欄有一格半高，跳不上去，當成仙人掌繞開；打開的柵欄門走得過去，當成空的。真的發生過：一直在自己的柵欄門口跳
fn railing(s: BlockState) -> BlockState {
    let k = BlockKind::from(s).to_str();
    if k.ends_with("_fence_gate") && s.is_collision_shape_empty() { BlockState::AIR } else if k.ends_with("_fence") || k.ends_with("_fence_gate") || k.ends_with("_wall") { BlockKind::Cactus.into() } else { s }
}
/// 自己的門關著也走得過去：外圍籬笆的，和小屋的木門（doors 是下半格，上半格也算）。走到的時候會自己開、過了再關。逃跑的時候來不及開，不算
fn ajar(s: Option<BlockState>, p: BlockPos, doors: &[BlockPos]) -> Option<BlockState> {
    s.map(|s| {
        if s.is_air() { return s; }
        let k = || BlockKind::from(s).to_str();
        if doors.contains(&p) && (k().ends_with("_fence_gate") || k().ends_with("_door")) || doors.contains(&p.down(1)) && k().ends_with("_door") { BlockState::AIR } else { s }
    })
}
/// 底下有地的門才走得過。真的發生過：東門底下的洞還沒填，走進去就懸在洞邊動不了，前後卡了二十幾分鐘
pub fn floored(at: impl Fn(BlockPos) -> Option<BlockState>, doors: &[BlockPos]) -> Vec<BlockPos> { doors.iter().copied().filter(|g| at(g.down(1)).is_none_or(|s| s.is_collision_shape_full())).collect() }
/// 帶著動物的時候不要關門，不然牠會被關在外面。帶完再一起關
pub static HOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 往 to 走最多 most 步，不挖東西，也不踩自己種的小麥
pub async fn hop(bot: &Client, fence: &Fence, to: BlockPos, most: usize) -> act::Try { hop_by(bot, fence, to, most, 0).await }
/// 同上，走到離 to 這麼多格以內就好
pub async fn hop_by(bot: &Client, fence: &Fence, to: BlockPos, most: usize, by: i32) -> act::Try { leap(bot, fence, to, most, by, true, &crate::build::wickets()).await }
/// 同上，to 只是半路的落腳處。huts 是可不可以開小屋的門
pub async fn hop_mid(bot: &Client, fence: &Fence, to: BlockPos, most: usize, huts: bool) -> act::Try { leap(bot, fence, to, most, 1, true, &ways()[huts as usize]).await }
/// 去找怪物的時候用：路上要游泳就不去，在水裡沒辦法打
pub async fn chase(bot: &Client, fence: &Fence, to: BlockPos, most: usize) -> act::Try { leap(bot, fence, to, most, 0, false, &crate::build::wickets()).await }
/// 從 me 走到離 to 這麼多格以內的路，不挖東西。蓋東西選站的地方也用這個，才不會選到走不到的
pub fn route(at: impl Fn(BlockPos) -> Option<BlockState>, fence: &Fence, doors: &[BlockPos], me: BlockPos, to: BlockPos, by: i32) -> Option<Vec<Move>> {
    reach(at, fence, doors, me, to, |p| (p.x - to.x).abs().max((p.z - to.z).abs()) <= by && (p.y - to.y).abs() <= by)
}
/// 同上，走到 done 說可以的地方。to 只用來決定找多遠
pub fn reach(at: impl Fn(BlockPos) -> Option<BlockState>, fence: &Fence, doors: &[BlockPos], me: BlockPos, to: BlockPos, done: impl Fn(BlockPos) -> bool) -> Option<Vec<Move>> { scout(at, fence, doors, me, to, done, ROOM) }
/// 同上，但是看整片地圖，繞得過城牆。
/// 真的發生過：水在東城牆外面，一次只往前看 14 格，在牆邊來回走了 3 分鐘
pub fn tour(at: impl Fn(BlockPos) -> Option<BlockState>, fence: &Fence, doors: &[BlockPos], me: BlockPos, to: BlockPos, done: impl Fn(BlockPos) -> bool) -> Option<Vec<Move>> { scout(at, fence, doors, me, to, done, WIDE) }
fn scout(at: impl Fn(BlockPos) -> Option<BlockState>, fence: &Fence, doors: &[BlockPos], me: BlockPos, to: BlockPos, done: impl Fn(BlockPos) -> bool, room: i32) -> Option<Vec<Move>> {
    let doors = &floored(&at, doors);
    let get = |p| if fence.out(p) || fence.crop(p, me) { Some(BlockKind::Cactus.into()) } else { ajar(at(p), p, doors).map(railing) };
    // 只有起點附近可以挖，把起點說成很遠的地方就都不挖
    seek(get, me + BlockPos::new(1000, 0, 1000), me, to, done, &Rules { dig: DIG, room, cave: 0, mouth: 0, shun: &|_, _| false })
}
/// 這些地方裡面，走過去最近的是哪一個。都走不到就是 None
pub fn nearest(bot: &Client, fence: &Fence, all: &[BlockPos]) -> azalea::Result<Option<BlockPos>> {
    let (me, chunks) = (see::block_at(bot.position()?), bot.world()?.read().chunks.clone());
    Ok(ways().iter().find_map(|doors| tour(|p| chunks.get_block_state(p), fence, doors, me, me, |p| all.contains(&p))).map(|path| path.last().map_or(me, |m| m.to)))
}
/// 正在走的長路，和要去哪裡。走到一半不用重找
static TRAIL: std::sync::Mutex<Option<(BlockPos, Vec<Move>)>> = std::sync::Mutex::new(None);
/// 沒有路的話，這時候以前先不要再找。整片找一次要花一點時間
static LATER: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
/// 照 path 走到一半，現在在 me：剩下哪些。不在路上就是 None
fn rest(path: &[Move], me: BlockPos) -> Option<&[Move]> { path.iter().rposition(|m| m.to == me).map(|n| &path[n + 1..]).filter(|p| !p.is_empty()) }
/// 看整片地圖，往 to 走最多 most 步，走到離它 by 格以內就好。沒有路或沒走成是 false
pub async fn hop_wide(bot: &Client, fence: &Fence, to: BlockPos, most: usize, by: i32) -> azalea::Result<bool> {
    let me = see::block_at(bot.position()?);
    let old = TRAIL.lock().unwrap().take().filter(|t| t.0 == to).and_then(|t| rest(&t.1, me).map(<[Move]>::to_vec));
    let path = if let Some(p) = old { p } else {
        let begin = std::time::Instant::now();
        if LATER.lock().unwrap().is_some_and(|t| begin < t) { return Ok(false); }
        let chunks = bot.world()?.read().chunks.clone();
        let near = |p: BlockPos| (p.x - to.x).abs().max((p.z - to.z).abs()) <= by && (p.y - to.y).abs() <= by;
        let Some(p) = ways().iter().find_map(|doors| tour(|p| chunks.get_block_state(p), fence, doors, me, to, near)) else {
            *LATER.lock().unwrap() = Some(std::time::Instant::now() + begin.elapsed() * 10);
            return Ok(false);
        };
        p
    };
    let went = tread(bot, &path[..most.min(path.len())], false).await.is_ok();
    if went { *TRAIL.lock().unwrap() = Some((to, path)); }
    Ok(went)
}
async fn leap(bot: &Client, fence: &Fence, to: BlockPos, most: usize, by: i32, swim: bool, doors: &[BlockPos]) -> act::Try {
    let me = see::block_at(bot.position()?);
    let path = {
        let world = bot.world()?;
        let world = world.read();
        route(|p| world.get_block_state(p), fence, doors, me, to, by).ok_or("找不到路")?
    };
    if !swim && path.iter().any(|m| m.way == Way::Swim) { return Err("要游泳，不去".into()); }
    tread(bot, &path[..most.min(path.len())], false).await
}

/// 頭在水裡就先游到水面。上不去就馬上放棄，離線才不會繼續扣血
async fn rise(bot: &Client) -> act::Try {
    let look = |p| -> azalea::Result<Option<BlockState>> { Ok(bot.world()?.read().get_block_state(p)) };
    let mut me = see::block_at(bot.position()?);
    while look(me.up(2))?.is_none() || look(me)?.is_none() { bot.wait_ticks(1).await; me = see::block_at(bot.position()?); }
    let mut under = false;
    for _ in 0..200 {
        let eye = bot.eye_position()?;
        let head = BlockPos::new(eye.x.floor() as i32, eye.y.floor() as i32, eye.z.floor() as i32);
        if !look(head)?.is_some_and(wet) { if under { println!("        頭出水了，高度 {:.1}，血 {}", eye.y, bot.health()?); } return Ok(()); }
        under = true;
        if bot.health()? <= 4. { return Err("快淹死了，先離線".into()); }
        if look(head.up(1))?.is_none_or(|s| !s.is_collision_shape_empty()) { return Err("頭在水裡，上面又被擋住".into()); }
        bot.set_jumping(true);
        bot.wait_ticks(1).await;
    }
    Err("10 秒還沒游到水面".into())
}
/// AI 玩的時候泡進水裡：游到水面，再到最近的岸上。沒有泡水就什麼都不做
pub async fn ashore(bot: &Client, fence: &Fence) -> act::Try {
    if !bot.physics()?.is_in_water() { return Ok(()); }
    println!("        掉進水裡了，先游上岸");
    let r = async {
        rise(bot).await?;
        let me = see::block_at(bot.position()?);
        let path = {
            let world = bot.world()?;
            let world = world.read();
            let get = |p| world.get_block_state(p);
            plan(get, me, me, me, |p| !fence.out(p) && !get(p).is_some_and(wet)).ok_or("附近沒有岸可以上")?
        };
        follow(bot, &path, false).await
    }.await;
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    r
}

/// 可以游過去的水
pub fn wet(s: BlockState) -> bool { s.is_collision_shape_empty() && FluidState::from(s).kind == FluidKind::Water }

/// 這根柱子可以游泳的水面：不流動的水，上面兩格空著。從腳上面一格往下找四格
pub fn surface(at: impl Fn(BlockPos) -> Option<BlockState>, foot: BlockPos) -> Option<BlockPos> {
    let still = |s: BlockState| wet(s) && FluidState::from(s).amount >= 8 && !matches!(BlockKind::from(s), BlockKind::BubbleColumn);
    let clear = |p| at(p).is_some_and(|s| s.is_collision_shape_empty() && FluidState::from(s).kind == FluidKind::Empty && see::solid(s).is_none());
    [1, 0, -1, -2].map(|y| foot.up(y)).into_iter().find(|&p| at(p).is_some_and(still) && clear(p.up(1)) && clear(p.up(2)))
}
/// 正浮在水面上的話，是哪一格水面
pub fn afloat(bot: &Client) -> azalea::Result<Option<BlockPos>> {
    if !bot.physics()?.is_in_water() { return Ok(None); }
    let (world, me) = (bot.world()?, see::block_at(bot.position()?));
    let world = world.read();
    Ok(surface(|p| world.get_block_state(p), me).filter(|p| (p.y - me.y).abs() <= 1))
}
/// 游到或下水到 to，這一刻要往幾度按前進、要不要跳。到了就是 None
pub fn stroke(at: Vec3, in_water: bool, on_ground: bool, to: BlockPos, shore: bool) -> Option<(Option<f32>, bool)> {
    let c = to.center_bottom();
    let far = (c - at).horizontal_distance();
    let there = see::block_at(at) == to;
    if there && if shore { on_ground } else { in_water && far < 0.35 } { return None; }
    Some(((far > 0.1).then(|| direction_looking_at(at, c).y_rot()), in_water || to.y > see::block_at(at).y))
}

/// 浮在水面往隔壁那格游，或爬上岸
pub async fn swim(bot: &Client, to: BlockPos) -> act::Try {
    let shore = !bot.world()?.read().get_block_state(to).is_some_and(wet);
    loop {
        let (at, body) = (bot.position()?, bot.physics()?);
        if (to.center_bottom() - at).horizontal_distance() > 2.5 { return Err("被沖走了".into()); }
        let Some(keys) = stroke(at, body.is_in_water(), body.on_ground(), to, shore) else { return Ok(()) };
        act::press(bot, keys);
        bot.wait_ticks(1).await;
    }
}

fn name(bot: &Client, p: BlockPos) -> String {
    bot.world().ok().and_then(|w| w.read().get_block_state(p)).map_or("沒載入".into(), |s| format!("{:?}", BlockKind::from(s)))
}

/// 血少的時候，把身上的東西吃到飽再走
async fn heal(bot: &Client) -> act::Try {
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    for _ in 0..8 {
        match act::eat(bot).await {
            Ok(true) => println!("        吃了東西，飽食 {} 血 {:.1}", bot.hunger()?.food, bot.health()?),
            Ok(false) => break,
            Err(e) => { println!("        {e}"); break; }
        }
    }
    Ok(())
}

/// fast 是在逃命：直線用衝刺，也不停下來吃東西。長途走路遇到精英怪也會衝刺
async fn follow(bot: &Client, path: &[Move], fast: bool) -> act::Try {
    let plain = |m: &Move| m.way == Way::Walk && m.dig.is_empty();
    let mut from = see::block_at(bot.position()?);
    let mut skip = 0; // 快泳已經游過的
    let doors = crate::build::wickets();
    // 圖上有門、還沒裝上的，直接走過去
    let hung = |p: BlockPos| doors.contains(&p) && act::block(bot, p).is_ok_and(|s| s.property::<azalea::block::properties::Open>().is_some());
    let mut behind = Some(from).filter(|&p| hung(p)); // 剛走過的門，離開那格再關
    for (i, m) in path.iter().enumerate() {
        let way = m.to - from;
        from = m.to;
        if i < skip { continue; }
        // 籬笆或小屋的門：停下來開，過去再關
        let gate = m.way == Way::Walk && hung(m.to);
        if !fast && (gate || behind.is_some()) && m.way == Way::Walk && m.dig.is_empty() {
            act::halt(bot, m.to - way).await?;
            if gate { crate::home::swing(bot, m.to, true).await?; }
            act::walk(bot, m.to).await?;
            if let Some(b) = behind.take() && !HOLD.load(std::sync::atomic::Ordering::Relaxed) { crate::home::swing(bot, b, false).await?; }
            if gate { behind = Some(m.to); }
            continue;
        }
        // 前面是一長段直的、夠深的水就快泳
        if m.way == Way::Swim && way.y == 0 && bot.physics()?.is_in_water() {
            let line: Vec<BlockPos> = {
                let world = bot.world()?;
                let world = world.read();
                let ahead = path[i..].iter().enumerate().map(|(n, s)| (s, m.to + BlockPos::new(way.x * n as i32, 0, way.z * n as i32)));
                ahead.take_while(|(s, p)| s.way == Way::Swim && s.to == *p && [0, 1].iter().all(|&d| world.get_block_state(p.down(d)).is_some_and(wet))).map(|(_, p)| p).collect()
            };
            let n = crate::swim::dash(bot, &line).await?;
            if n > 0 { skip = i + n; continue; }
        }
        // 這格和下一格都只是走路就不停下來。快沒血的話要停下來吃東西
        let fast = fast || !act::elites(bot, 20.)?.is_empty();
        if plain(m) && (fast || bot.health()? > act::HURT) {
            let on = path.get(i + 1).filter(|n| plain(n)).map(|n| n.to - m.to).filter(|n| (n.x, n.z) == (way.x, way.z)).map(|n| (n.x, n.z));
            let ahead: Vec<BlockPos> = path[i..].iter().take(3).take_while(|n| plain(n)).map(|n| n.to).collect();
            let fast = fast && act::level(m.to - way, &ahead);
            tokio::time::timeout(Duration::from_secs(30), act::glide(bot, m.to, on, fast)).await.map_err(|_| "這一步 30 秒沒做完")??;
            // 接下來要挖或游泳，先停好
            if path.get(i + 1).is_none_or(|n| !plain(n)) { act::halt(bot, m.to).await?; }
            continue;
        }
        if m.way != Way::Swim && !fast && bot.health()? <= act::HURT { heal(bot).await?; }
        tokio::time::timeout(Duration::from_secs(30), async {
            if m.way != Way::Swim { bot.walk(WalkDirection::None); bot.set_jumping(false); }
            for &p in &m.dig {
                // 挖寬隧道的時候可能已經順手挖掉了。真的發生過：要轉彎的那格已經是空的，一直說看不到那個方塊，
                // 同一層連續失敗六次就回家了
                if act::block(bot, p).is_ok_and(|s| see::solid(s).is_none()) { continue; }
                act::break_block(bot, p).await?;
            }
            match m.way {
                Way::Walk => act::walk(bot, m.to).await,
                Way::Down => act::sink(bot).await,
                Way::Up => act::up(bot).await,
                Way::Swim => return swim(bot, m.to).await,
            }
        }).await.map_err(|_| "這一步 30 秒沒做完")??;
        if m.way != Way::Swim { bot.set_jumping(false); }
        if m.way != Way::Swim && see::block_at(bot.position()?) != m.to { return Err("停在別的地方".into()); }
    }
    Ok(())
}

/// 這些格子要清空，得挖掉哪些。只挖天然的，或 own 說是自己放的；旁邊有水或岩漿、上面有沙子會掉下來的都不行
pub fn clear(at: impl Fn(BlockPos) -> Option<BlockState>, cells: &[BlockPos], own: impl Fn(BlockPos) -> bool) -> Option<Vec<BlockPos>> {
    let kind = |p| at(p).map_or(Some(Block::Water), see::solid);
    let dig: Vec<BlockPos> = cells.iter().copied().filter(|&p| kind(p).is_some()).collect();
    dig.iter().all(|&p| {
        let natural = matches!(kind(p), Some(Block::Stone | Block::Dirt | Block::Coal | Block::Iron | Block::Diamond));
        let loose = !dig.contains(&p.up(1)) && at(p.up(1)).is_some_and(|s| matches!(s.into(), BlockKind::Gravel | BlockKind::Sand | BlockKind::RedSand));
        (natural || own(p)) && !loose && [p.up(1), p.down(1), p.north(1), p.south(1), p.east(1), p.west(1)].iter().all(|&n| kind(n) != Some(Block::Water))
    }).then_some(dig)
}

/// 找路最多記住幾格方塊
const MEMO: i64 = 4_000_000;
/// 站在 from 挖開 dig 以後，旁邊本來就空著的格子，也就是通到洞穴的口。同一格可能出現兩次
fn holes(at: impl Fn(BlockPos) -> Option<BlockState>, from: BlockPos, dig: &[BlockPos]) -> impl Iterator<Item = BlockPos> {
    dig.iter().flat_map(|&p| [p.up(1), p.down(1), p.north(1), p.south(1), p.east(1), p.west(1)]).filter(move |q| *q != from && *q != from.up(1) && !dig.contains(q) && at(*q).is_some_and(|s| see::solid(s).is_none()))
}
/// 同上，每格只算一次，低的在前，堵的時候才有東西可以貼
pub fn mouths(at: impl Fn(BlockPos) -> Option<BlockState>, from: BlockPos, dig: &[BlockPos]) -> Vec<BlockPos> {
    let mut all: Vec<BlockPos> = holes(at, from, dig).collect();
    all.sort_by_key(|q| (q.y, q.x, q.z));
    all.dedup();
    all
}

/// 找路的規矩
pub struct Rules<'a> {
    /// 離起點幾格以內可以挖，和最遠看到起點、終點的幾格外
    pub dig: i32, pub room: i32,
    /// 走過本來就空著的地方要多算幾格。地底的洞穴有怪物，寧可多挖幾格繞過去。不是 0 就也不游泳
    pub cave: u32,
    /// 挖破洞穴的牆，每通一格多算幾格。真的發生過：沿著洞穴旁邊挖，三隻苦力怕從破口看到人，4 秒內炸死
    pub mouth: u32,
    /// 不能站的地方。前面那個是用來看方塊的
    pub shun: &'a dyn Fn(&dyn Fn(BlockPos) -> Option<BlockState>, BlockPos) -> bool,
}
/// 找最省力的路，走到 done 說可以的地方。start 是最早的位置，只能在它附近挖；goal 只用來決定找多遠
fn plan(at: impl Fn(BlockPos) -> Option<BlockState>, start: BlockPos, from: BlockPos, goal: BlockPos, done: impl Fn(BlockPos) -> bool) -> Option<Vec<Move>> {
    seek(at, start, from, goal, done, &Rules { dig: DIG, room: ROOM, cave: 0, mouth: 0, shun: &|_, _| false })
}
pub fn seek(at: impl Fn(BlockPos) -> Option<BlockState>, start: BlockPos, from: BlockPos, goal: BlockPos, done: impl Fn(BlockPos) -> bool, rules: &Rules) -> Option<Vec<Move>> {
    use BlockKind::*;
    // 同一格會問很多次，問過的記下來。目標太遠的話格子太多，就不記
    // 看得再遠，上下也只看 ROOM 格，不然格子太多
    let tall = rules.room.min(ROOM);
    let edge = |a: i32, b: i32, room: i32| (a.min(b) - room - 3, (a - b).abs() + 2 * room + 7);
    let [(x0, w), (y0, h), (z0, d)] = [edge(from.x, goal.x, rules.room), edge(from.y, goal.y, tall), edge(from.z, goal.z, rules.room)];
    let size = w as i64 * h as i64 * d as i64;
    let seen = std::cell::RefCell::new(vec![None; if size <= MEMO { size as usize } else { 0 }]);
    let at = |p: BlockPos| {
        let (x, y, z) = (p.x - x0, p.y - y0, p.z - z0);
        if size > MEMO || !(0..w).contains(&x) || !(0..h).contains(&y) || !(0..d).contains(&z) { return at(p); }
        let i = ((y * d + z) * w + x) as usize;
        let known = seen.borrow()[i];
        known.unwrap_or_else(|| { let s = at(p); seen.borrow_mut()[i] = Some(s); s })
    };
    let kind = |p| at(p).map_or(Some(Block::Water), see::solid); // 沒載入的當成過不去
    let is = |p, any: &[BlockKind]| at(p).is_some_and(|s| any.contains(&s.into()));
    let close = |p: BlockPos| (p.x - start.x).abs() <= rules.dig && (p.z - start.z).abs() <= rules.dig;
    // 這些格子要清空，得挖掉哪些。清不掉就是 None。自己腳下那根鵝卵石柱可以挖
    let open = |cells: &[BlockPos]| clear(&at, cells, |p| (p.x, p.z) == (start.x, start.z) && p.y < start.y && is(p, &[Cobblestone, CobbledDeepslate])).filter(|dig| dig.iter().all(|&p| close(p)));
    let floor = |p: BlockPos| kind(p.down(1)).is_some_and(|b| b != Block::Water);
    // 水面：身體在水裡，頭在外面
    let float = |p: BlockPos| at(p).is_some_and(wet) && kind(p.up(1)).is_none();
    let from = (0..4).map(|n| from.up(n)).find(|&p| float(p)).filter(|_| at(from).is_some_and(wet)).unwrap_or(from);
    let inside = |p: BlockPos| [(p.x, from.x, goal.x, rules.room), (p.y, from.y, goal.y, tall), (p.z, from.z, goal.z, rules.room)].iter().all(|&(v, a, b, room)| (a.min(b) - room..=a.max(b) + room).contains(&v));

    let mut best: HashMap<BlockPos, (u32, Option<(BlockPos, Move)>)> = HashMap::from([(from, (0, None))]);
    let mut todo = BinaryHeap::from([Reverse((0u32, (from.x, from.y, from.z)))]);
    while let Some(Reverse((cost, (x, y, z)))) = todo.pop() {
        let me = BlockPos::new(x, y, z);
        if best[&me].0 < cost { continue; }
        if done(me) {
            let (mut path, mut p) = (vec![], me);
            while let Some((before, m)) = best[&p].1.clone() { path.push(m); p = before; }
            path.reverse();
            return Some(path);
        }
        let mut ways = vec![];
        for (dx, dz) in [(0, -1), (0, 1), (-1, 0), (1, 0)] {
            for up in [0, 1, -1] {
                let to = BlockPos::new(x + dx, y + up, z + dz);
                let clear = kind(to.up(1)).is_none() && (up < 1 || kind(me.up(2)).is_none()) && (up > -1 || kind(to.up(2)).is_none());
                if clear && rules.cave == 0 && (float(to) || float(me) && floor(to) && kind(to).is_none()) { ways.push((3, Move { way: Way::Swim, dig: vec![], to })); }
                if !floor(to) || float(me) { continue; }
                let cells = match up { 1 => vec![me.up(2), to.up(1), to], 0 => vec![to.up(1), to], _ => vec![to.up(2), to.up(1), to] };
                if let Some(dig) = open(&cells) { ways.push((1, Move { way: Way::Walk, dig, to })); }
            }
        }
        // 往下挖和往上墊，不在起點附近就不要用
        if close(me) && !float(me) {
            // down 自己會挖腳下那格
            if floor(me.down(1)) && open(&[me.down(1)]).is_some_and(|d| d.len() == 1) { ways.push((5, Move { way: Way::Down, dig: vec![], to: me.down(1) })); }
            if let Some(dig) = open(&[me.up(2)]) { ways.push((4, Move { way: Way::Up, dig, to: me.up(1) })); }
        }
        for (c, m) in ways {
            let (to, mut cost) = (m.to, cost + c + 4 * m.dig.len() as u32 + if m.way == Way::Walk && m.dig.is_empty() { rules.cave } else { 0 });
            let known = best.get(&to).map_or(u32::MAX, |b| b.0);
            if !inside(to) || known <= cost || (rules.shun)(&at, to) { continue; }
            if rules.mouth > 0 { cost += rules.mouth * holes(&at, me, if m.way == Way::Down { std::slice::from_ref(&to) } else { &m.dig }).count() as u32; }
            if known <= cost { continue; }
            best.insert(to, (cost, Some((me, m))));
            todo.push(Reverse((cost, (to.x, to.y, to.z))));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOAL: BlockPos = BlockPos { x: 8, y: 0, z: 0 };
    /// 地面在 0，下面都是石頭。put 換掉其中幾格
    fn way(from: BlockPos, put: &[(BlockPos, BlockKind)]) -> Option<Vec<Move>> {
        let put: HashMap<_, _> = put.iter().copied().collect();
        plan(|p| Some(put.get(&p).copied().unwrap_or(if p.y < 0 { BlockKind::Stone } else { BlockKind::Air }).into()), from, from, GOAL, |p| p == GOAL)
    }
    fn at(x: i32, y: i32, z: i32) -> BlockPos { BlockPos::new(x, y, z) }

    /// 目標在一道 80 格長的牆外面，只有另一頭有缺口：附近找不到路，看整片地圖就繞得過去。走到一半不用重找
    #[test]
    fn walks_around_a_long_wall() {
        let land = |p: BlockPos| Some(if p.y < 0 || p.x == 10 && (-60..=20).contains(&p.z) && p.y < 7 || p.z == -61 && p.y < 7 { BlockKind::Stone } else { BlockKind::Air }.into());
        let (me, to) = (at(0, 0, -40), at(12, 0, -40));
        let near = |p: BlockPos| p == to;
        assert!(reach(land, &Fence::default(), &[], me, to, near).is_none(), "24 格內繞不過去");
        let path = tour(land, &Fence::default(), &[], me, to, near).expect("從南邊繞");
        assert!((130..=140).contains(&path.len()) && path.iter().any(|m| m.to.z == 21), "走 {} 步", path.len());
        assert_eq!(rest(&path, path[9].to).map(<[Move]>::len), Some(path.len() - 10));
        assert!(rest(&path, me).is_none() && rest(&path, to).is_none() && rest(&path, at(5, 5, 5)).is_none());
    }
    /// 在家做事的時候被伺服器送走，不用走的回去；本來就在家附近，或真的要去遠的地方，照走
    #[test]
    fn warps_home_when_thrown_far_away() {
        let home = at(-294, 64, -42);
        assert!(strayed(at(-112, 70, -32), at(-297, 64, -46), home));
        assert!(!strayed(at(-294, 64, -20), at(-297, 64, -46), home) && !strayed(at(-342, 64, -80), at(-297, 64, -46), home));
        assert!(!strayed(at(-112, 70, -32), at(300, 70, 40), home) && !strayed(at(-294, 64, -36), at(-112, 70, -32), home));
    }
    #[test]
    fn a_long_way_goes_in_legs() {
        assert_eq!(leg(at(0, 70, 0), at(-300, 64, 0), 0., LEG), at(-32, 70, 0));
        assert_eq!(leg(at(0, 70, 0), at(0, 64, 300), 90., LEG), at(-32, 70, 0));
    }

    /// 遠的八個方向都不通才試近的，不會比原本更遠
    #[test]
    fn tries_a_shorter_way_before_giving_up() {
        let far = |d: f64| { let mut all: Vec<f64> = tries(30., d).iter().map(|a| a.1).collect(); all.dedup(); all };
        assert_eq!((far(40.), far(24.), far(12.), far(4.)), (vec![40., 20., 12.], vec![24., 12.], vec![12.], vec![4.]));
        assert_eq!(tries(30., 40.)[..2], [(30., 40.), (75., 40.)]);
        assert_eq!(tries(30., 40.).len(), 24);
    }
    /// 隧道裡怪物在西邊：往東挖，不會往牠那邊走，也不會挖別人家旁邊
    #[test]
    fn burrows_away_from_the_foe() {
        let (me, foe) = (at(0, -20, 0), at(-6, -20, 0));
        let rock = |p: BlockPos| Some(if p.y >= 0 || p.z == 0 && (-10..=0).contains(&p.x) && (-20..=-19).contains(&p.y) { BlockKind::Air } else { BlockKind::Stone }.into());
        let path = burrow(rock, &Fence::default(), me, &[foe], foe).unwrap();
        assert!(path.last().unwrap().to.x > 0 && path.iter().all(|m| m.to.x >= -1), "{:?}", path.iter().map(|m| m.to).collect::<Vec<_>>());
        // 東邊 4 格有人蓋的木板，5 格內都不能挖
        let home = at(4, -20, 0);
        let built = |p: BlockPos| if p == home { Some(BlockKind::OakPlanks.into()) } else { rock(p) };
        let path = burrow(built, &Fence::default(), me, &[foe], foe);
        assert!(path.iter().flatten().flat_map(|m| &m.dig).all(|p| !see::close(*p, &[home])));
        assert_eq!((away(me, foe), away(at(0, 0, 0), at(0, 0, 5))), (0., -90.));
        assert!(shun(at(-5, -20, 1), &[foe], 1) && !shun(at(-3, -20, 0), &[foe], 1));
    }

    /// 中間隔著石頭就挖過去；是別人蓋的就不挖
    #[test]
    fn digs_to_what_it_left_behind() {
        let (me, to) = (at(0, 34, 0), at(5, 34, 0));
        let rock = |p: BlockPos| Some(if p == to { BlockKind::CraftingTable } else if p == me || p == me.up(1) { BlockKind::Air } else { BlockKind::Stone }.into());
        let path = bore(rock, &Fence::default(), me, to, 1).expect("挖得過去");
        assert!(path.iter().any(|m| !m.dig.is_empty()) && path.iter().all(|m| !m.dig.contains(&to)));
        let wall = |p: BlockPos| if p.x == 2 { Some(BlockKind::OakPlanks.into()) } else { rock(p) };
        assert!(bore(wall, &Fence::default(), me, to, 1).is_none());
    }
    #[test]
    fn walks_without_digging() {
        let p = way(at(0, 0, 0), &[]).unwrap();
        assert!(p.len() == 8 && p.iter().all(|m| m.way == Way::Walk && m.dig.is_empty()));
    }

    /// 站在自己墊的柱子上，頭頂和四周都碰得到水：要先挖回去再繞開，而且一格旁邊有水的都不挖
    #[test]
    fn digs_out_below_the_water() {
        let me = at(0, -6, 0);
        let mut put = vec![(at(0, -6, 0), BlockKind::Air), (at(0, -5, 0), BlockKind::Air), (at(0, -4, 0), BlockKind::Water)];
        for y in -9..-6 { put.push((at(0, y, 0), BlockKind::Cobblestone)); }
        for y in -7..-3 { for (x, z) in [(2, 0), (-2, 0), (0, 2), (0, -2)] { put.push((at(x, y, z), BlockKind::Water)); } }
        let p = way(me, &put).unwrap();
        assert_eq!(p[0].way, Way::Down);
        assert_eq!(p.last().unwrap().to, GOAL);
        for d in p.iter().flat_map(|m| &m.dig) { for (w, k) in &put {
            assert!(*k != BlockKind::Water || (d.x - w.x).abs() + (d.y - w.y).abs() + (d.z - w.z).abs() > 1, "{d:?} 旁邊有水");
        } }
    }

    /// 從水裡出發：游到岸邊爬上去，再用走的
    #[test]
    fn swims_to_the_shore() {
        let pool: Vec<_> = (-3..=3).flat_map(|x| (-3..=3).flat_map(move |z| (-5..0).map(move |y| (at(x, y, z), BlockKind::Water)))).collect();
        for y in [-1, -2] {
            let p = way(at(0, y, 0), &pool).unwrap();
            assert!(p.iter().all(|m| m.dig.is_empty()));
            assert_eq!(p.iter().map(|m| m.way == Way::Swim).collect::<Vec<_>>(), [true, true, true, true, false, false, false, false]);
            assert_eq!(p[3].to, at(4, 0, 0));
        }
    }

    /// 柵欄有一格半高，跳不過去：要繞路，整個圍起來就沒有路；打開的柵欄門可以走
    #[test]
    fn never_jumps_over_fences() {
        let ring = |gate: BlockKind| (-2..=2).flat_map(|a| [(a, 2), (a, -2), (2, a), (-2, a)]).map(|(x, z)| (at(x, 0, z), if (x, z) == (2, 0) { gate } else { BlockKind::OakFence })).collect::<Vec<_>>();
        // 有 railing 和沒有的都要這樣，巡邏和逃跑的路沒有用 railing
        for railed in [false, true] {
            let go = |put: Vec<(BlockPos, BlockKind)>, open: bool| {
                let put: HashMap<_, _> = put.into_iter().collect();
                plan(|p| {
                    let s: BlockState = put.get(&p).copied().unwrap_or(if p.y < 0 { BlockKind::Stone } else { BlockKind::Air }).into();
                    let s = if open && p == at(2, 0, 0) { (0..=BlockState::MAX_ID).filter_map(|id| BlockState::try_from(id).ok()).find(|s| BlockKind::from(*s) == BlockKind::OakFenceGate && s.is_collision_shape_empty()).expect("有打開的門") } else { s };
                    Some(if railed { railing(s) } else { s })
                }, at(1000, 0, 1000), at(0, 0, 0), GOAL, |p| p == GOAL)
            };
            assert!(go(ring(BlockKind::OakFence), false).is_none(), "圍起來 {railed}");
            assert!(go(ring(BlockKind::OakFenceGate), false).is_none(), "門關著 {railed}");
            assert!(go(ring(BlockKind::OakFenceGate), true).is_some_and(|p| p.iter().any(|m| m.to == at(2, 0, 0))), "門開著 {railed}");
        }
    }

    /// 自己外圍籬笆的門關著也算走得過去，別的門（例如豬圈的）不算
    #[test]
    fn walks_through_its_own_gates() {
        let ring: HashMap<_, _> = (-2..=2).flat_map(|a| [(a, 2), (a, -2), (2, a), (-2, a)]).map(|(x, z)| (at(x, 0, z), if (x, z) == (2, 0) { BlockKind::OakFenceGate } else { BlockKind::OakFence })).collect();
        for railed in [false, true] {
            let go = |doors: &[BlockPos]| plan(|p| {
                let s = ajar(Some(ring.get(&p).copied().unwrap_or(if p.y < 0 { BlockKind::Stone } else { BlockKind::Air }).into()), p, doors)?;
                Some(if railed { railing(s) } else { s })
            }, at(1000, 0, 1000), at(0, 0, 0), GOAL, |p| p == GOAL);
            assert!(go(&[]).is_none(), "別的門 {railed}");
            assert!(go(&[at(0, 0, 2)]).is_none(), "那裡是柵欄不是門 {railed}");
            let path = go(&[at(2, 0, 0)]).expect("自己的門");
            assert!(path.iter().any(|m| m.to == at(2, 0, 0) && m.way == Way::Walk && m.dig.is_empty()), "用走的過門 {railed}");
        }
    }
    /// 小屋的木門有兩格高，上下兩格都要當成空的。別人的門不開
    #[test]
    fn walks_through_the_door_of_a_hut() {
        let mut hut: HashMap<BlockPos, BlockKind> = (-2..=2).flat_map(|a| [(a, 2), (a, -2), (2, a), (-2, a)]).flat_map(|(x, z)| (0..3).map(move |y| (at(x, y, z), BlockKind::OakPlanks))).collect();
        for x in -2..=2 { for z in -2..=2 { hut.insert(at(x, 3, z), BlockKind::OakPlanks); } }
        for y in 0..2 { hut.insert(at(2, y, 0), BlockKind::OakDoor); }
        let go = |doors: &[BlockPos]| route(|p| Some(hut.get(&p).copied().unwrap_or(if p.y < 0 { BlockKind::Stone } else { BlockKind::Air }).into()), &Fence::default(), doors, at(0, 0, 0), at(6, 0, 0), 0);
        assert!(go(&[]).is_none(), "別人的門");
        assert!(go(&[at(2, 0, 0)]).is_some_and(|p| p.iter().any(|m| m.to == at(2, 0, 0) && m.way == Way::Walk && m.dig.is_empty())));
    }

    /// 別人蓋的牆不挖，繞過去；整個圍起來就說沒有路
    #[test]
    fn never_breaks_buildings() {
        let wall = |r: i32, k| (-r..=r).flat_map(move |a| (-3..6).flat_map(move |y| [(at(a, y, r), k), (at(a, y, -r), k), (at(r, y, a), k), (at(-r, y, a), k)])).collect::<Vec<_>>();
        let mut box_ = wall(2, BlockKind::OakPlanks);
        for x in -2..=2 { for z in -2..=2 { for y in [-3, 5] { box_.push((at(x, y, z), BlockKind::OakPlanks)); } } }
        assert!(way(at(0, 0, 0), &box_).is_none());
        let row: Vec<_> = (-3..=3).flat_map(|z| (-9..4).map(move |y| (at(4, y, z), BlockKind::Cobblestone))).collect();
        let p = way(at(0, 0, 0), &row).unwrap();
        assert!(p.iter().all(|m| m.dig.iter().all(|d| !row.iter().any(|r| r.0 == *d))));
    }
}
