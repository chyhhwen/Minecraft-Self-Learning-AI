//! 進地獄前的準備：記下看過的岩漿池、做打火石和鑽石鎬、著火用水桶自救、澆水做黑曜石。
//! 岩漿很危險：不踩到池子上，只站在岸邊伸手挖；水一直留著，挖開的洞才不會露出底下的岩漿
use crate::{act::{self, Try}, boxes, build, go, see::{self, Fence}};
use azalea::block::{BlockState, fluid_state::{FluidKind, FluidState}};
use azalea::entity::metadata::{Item, ItemItem, OnFire};
use azalea::core::position::{ChunkBlockPos, ChunkPos};
use azalea::{BlockPos, ecs::query::With, physics::collision::BlockWithShape, prelude::*};
use azalea::registry::builtin::{BlockKind, ItemKind};
use azalea::world::{Chunk, ChunkStorage, palette::Palette};
use std::collections::HashSet;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

/// 看過的岩漿池，下一場還記得：x y z 有幾格
const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/lava.txt");
/// 四周幾個區塊內的地面會留意，一個區塊 16 格。伺服器會送來的大概就這麼遠
const WIDE: i32 = 8;
/// 每一步最多看幾個區塊，才不會卡住
const EACH: usize = 40;
/// 離多近算同一個池子
const SAME: i32 = 12;
/// 做一個傳送門要幾個黑曜石，四個角不用
pub const FRAME: i32 = 10;

fn lava(s: BlockState) -> bool { FluidState::from(s).kind == FluidKind::Lava }
/// 不會流的岩漿，澆水才會變成黑曜石
fn source(s: BlockState) -> bool { lava(s) && s.to_trait().property_map().get("level").is_some_and(|l| *l == "0") }
fn firm(s: BlockState) -> bool { s.is_collision_shape_full() }
fn open(s: BlockState) -> bool { s.is_collision_shape_empty() && FluidState::from(s).kind == FluidKind::Empty }
const DIRS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

/// 這個區塊裡，從天上往下看第一個碰到的就是岩漿的那些格子。樹葉遮住的看不到。low 是世界最低的高度
fn open_lava(chunk: &Chunk, corner: ChunkPos, low: i32) -> Vec<BlockPos> {
    let Some(high) = chunk.sections.iter().rposition(|s| s.states.palette != Palette::SingleValue(BlockState::AIR)) else { return vec![] };
    let high = low + (high as i32 + 1) * 16;
    (0..16u8).flat_map(|x| (0..16u8).map(move |z| (x, z))).filter_map(|(x, z)| {
        let (y, s) = (low..high).rev().find_map(|y| chunk.get_block_state(&ChunkBlockPos::new(x, y, z), low).filter(|s| !s.is_air()).map(|s| (y, s)))?;
        source(s).then(|| BlockPos::new(corner.x * 16 + x as i32, y, corner.z * 16 + z as i32))
    }).collect()
}
pub fn load() -> Vec<(BlockPos, i32)> {
    std::fs::read_to_string(FILE).unwrap_or_default().lines().filter_map(|l| {
        let n: Vec<i32> = l.split_whitespace().filter_map(|n| n.parse().ok()).collect();
        let [x, y, z, n] = n[..] else { return None };
        Some((BlockPos::new(x, y, z), n))
    }).collect()
}
fn save(all: &[(BlockPos, i32)]) { std::fs::write(FILE, all.iter().map(|(p, n)| format!("{} {} {} {n}\n", p.x, p.y, p.z)).collect::<String>()).ok(); }
/// 記住一格岩漿。跟已經知道的池子很近就算同一個，記比較大的數字。回傳是不是新的池子
fn keep(all: &mut Vec<(BlockPos, i32)>, p: BlockPos, n: i32) -> bool {
    let near = |q: BlockPos| (q.x - p.x).abs().max((q.z - p.z).abs()) <= SAME && (q.y - p.y).abs() <= 6;
    if let Some(a) = all.iter_mut().find(|a| near(a.0)) { a.1 = a.1.max(n); return false; }
    all.push((p, n));
    true
}

/// 玩的時候順便留意地面上的岩漿。看過哪些區塊記下來，走到哪就把附近還沒看過的看完，不會漏掉。
/// 以前是跟著人走的一個框慢慢掃，人走得比掃的快，真的看到的只有經過的 15%
#[derive(Default)]
pub struct Scout { seen: HashSet<(i32, i32)> }
impl Scout {
    /// 這一場看過幾個區塊
    pub fn count(&self) -> usize { self.seen.len() }
    pub fn look(&mut self, bot: &Client) -> azalea::Result<()> {
        let me = see::block_at(bot.position()?);
        let found = { let world = bot.world()?; let world = world.read(); self.scan(&world.chunks, me) };
        if found.is_empty() { return Ok(()); }
        let mut all = load();
        for (p, n) in found { if keep(&mut all, p, n) { println!("        看到岩漿池：{} {} {}，至少 {n} 格", p.x, p.y, p.z); } }
        save(&all);
        Ok(())
    }
    /// 近的先看。還沒載入的不算看過，下次再看。回傳露天的岩漿在哪裡，和旁邊一共有幾格
    fn scan(&mut self, chunks: &ChunkStorage, me: BlockPos) -> Vec<(BlockPos, i32)> {
        let (x, z) = (me.x >> 4, me.z >> 4);
        let mut near: Vec<(i32, i32)> = (-WIDE..=WIDE).flat_map(|a| (-WIDE..=WIDE).map(move |b| (a, b))).filter(|&(a, b)| !self.seen.contains(&(x + a, z + b))).collect();
        near.sort_by_key(|&(a, b)| (a * a + b * b, a, b));
        let mut all = vec![];
        for (at, chunk) in near.into_iter().map(|(a, b)| ChunkPos::new(x + a, z + b)).filter_map(|at| Some((at, chunks.get(&at)?))).take(EACH) {
            self.seen.insert((at.x, at.z));
            all.extend(open_lava(&chunk.read(), at, chunks.min_y()));
        }
        let size = |p: BlockPos| (-6..=6).flat_map(|a| (-6..=6).map(move |b| p + BlockPos::new(a, 0, b))).filter(|&q| chunks.get_block_state(q).is_some_and(source)).count() as i32;
        all.into_iter().map(|p| (p, size(p))).collect()
    }
}

/// 走到家裡的工作台前面，太遠會點不到
async fn table(bot: &Client) -> Try {
    let front = build::table().ok_or("沒有工作台")?.south(1);
    build::cross(bot, front).await?;
    if see::block_at(bot.position()?) != front { go::travel(bot, front, true).await?; }
    Ok(())
}
/// 趁在家的工作台前面，把打火石和鑽石鎬做好。回傳做了什麼
pub async fn tools(bot: &Client) -> Try<Vec<&'static str>> {
    let of = |k: ItemKind| act::count(bot, &vec![k].into());
    let mut did = vec![];
    if !act::lacks(bot)?.is_empty() || act::gems(bot, of(ItemKind::Diamond)? as u32)?.is_some() { return Ok(did); }
    // 背包滿了，做好的東西會沒地方放，材料又退回來
    if of(ItemKind::DiamondPickaxe)? > 0 && of(ItemKind::FlintAndSteel)? > 0 { return Ok(did); }
    let full = { let m = bot.menu()?; m.player_slots_range().filter(|&i| m.slot(i).is_none_or(|s| !s.is_present())).count() < 2 };
    if full { boxes::store(bot, &build::boxes(bot)?.unwrap_or_default()).await?; }
    if of(ItemKind::DiamondPickaxe)? == 0 && of(ItemKind::Diamond)? >= 3 {
        if of(ItemKind::Stick)? < 2 { build::make(bot, "stick", 2).await?; }
        table(bot).await?;
        build::make(bot, "diamond_pickaxe", 1).await?;
        did.push("鑽石鎬");
    }
    if of(ItemKind::FlintAndSteel)? == 0 && of(ItemKind::IronIngot)? >= 1 {
        if of(ItemKind::Flint)? == 0 && boxes::holds("flint") > 0 { boxes::take(bot, &build::boxes(bot)?.unwrap_or_default(), "flint").await?; }
        if of(ItemKind::Flint)? > 0 {
            table(bot).await?;
            build::make(bot, "flint_and_steel", 1).await?;
            did.push("打火石");
        }
    }
    Ok(did)
}

/// 隔多久才再去一次，沒做成的話
const AGAIN: u32 = 12_000;
/// 只是有怪物來打斷的話，隔這麼久就再去
const SOON: u32 = 600;
/// 池子離家多遠以內才去
const TRIP: i32 = 500;
/// 找岩漿的時候先走到離家多遠，每換三個方向再走遠一點。看得到更前面 128 格，所以不用走到 TRIP
const OUT: (i32, i32) = (170, 60);
/// 接下來去哪個池子：夠大、離家不遠的裡面最近的
fn pick(all: &[(BlockPos, i32)], home: BlockPos, me: BlockPos) -> Option<BlockPos> {
    let far = |a: BlockPos, b: BlockPos| (a.x - b.x).abs().max((a.z - b.z).abs());
    all.iter().filter(|(p, n)| *n >= FRAME && far(*p, home) <= TRIP).min_by_key(|(p, _)| (far(*p, me), p.x, p.z)).map(|a| a.0)
}
/// 還缺黑曜石，又不知道哪裡有夠大的岩漿池，要出去找
pub fn searching(bot: &Client) -> azalea::Result<bool> {
    if act::count(bot, &vec![ItemKind::Obsidian].into())? + boxes::holds("obsidian") >= FRAME || build::planned("地獄傳送門") { return Ok(false); }
    Ok(build::door().is_some_and(|h| pick(&load(), h, h).is_none()))
}
/// 出門往哪個方向走：找岩漿的時候一直往同一邊，走不遠或太遠了才換一邊
pub struct Course { way: f64, legs: u32, mark: Option<BlockPos>, bad: Vec<BlockPos>, /** 走到夠遠幾次了 */ trips: i32 }
impl Course {
    pub fn new(way: f64) -> Self { Course { way, legs: 0, mark: None, bad: vec![], trips: 0 } }
    /// 換一邊。每次轉 137.5 度，幾次以後四面八方都會走到
    pub fn turn(&mut self) { self.way = (self.way + 137.5) % 360.; (self.legs, self.mark) = (0, None); }
    /// 這一趟走到離家多遠
    fn out(&self) -> i32 { (OUT.0 + self.trips / 3 * OUT.1).min(TRIP - WIDE * 16) }
    /// 這裡遇到過精英怪，記住最近 6 個地方，不往那邊走
    pub fn avoid(&mut self, p: BlockPos) {
        if self.bad.iter().any(|b| b.distance_squared_to(p) < 100) { return; }
        if self.bad.len() >= 6 { self.bad.remove(0); }
        self.bad.push(p);
        self.turn();
    }
    /// 往 way 走 20 格或 40 格會不會碰到精英怪待的地方
    fn risky(&self, me: BlockPos, way: f64) -> bool {
        let (c, s) = (way.to_radians().cos(), way.to_radians().sin());
        [20., 40.].iter().any(|d| self.bad.iter().any(|b| ((me.x as f64 + c * d) - b.x as f64).hypot((me.z as f64 + s * d) - b.z as f64) < 30.))
    }
    /// 這一段往幾度走，東邊是 0。離家太遠就往回走
    pub fn next(&mut self, me: BlockPos, home: BlockPos) -> f64 {
        let far = |a: BlockPos, b: BlockPos| (a.x - b.x).abs().max((a.z - b.z).abs());
        if far(me, home) > self.out() {
            // 剛走到這麼遠才算一趟，回頭的路上不重複算
            if self.legs > 0 { self.trips += 1; self.turn(); }
            return ((home.z - me.z) as f64).atan2((home.x - me.x) as f64).to_degrees();
        }
        self.legs += 1;
        // 走了 5 段還沒離開這附近，大概被湖或山擋住。換一邊以後要從 1 開始數，不然下一段又換一邊
        if self.legs % 5 == 1 { if self.mark.is_some_and(|m| far(m, me) < 30) { self.turn(); self.legs = 1; } self.mark = Some(me); }
        for _ in 0..8 { if !self.risky(me, self.way) { break; } self.turn(); }
        self.way
    }
}
/// 裝備和工具都有了，就去看過的岩漿池做黑曜石
#[derive(Default)]
pub struct Miner { next: u32 }
impl Miner {
    /// 回傳有沒有做
    pub async fn step(&mut self, bot: &Client, fence: &Fence, now: u32) -> Try<bool> {
        let of = |k: ItemKind| act::count(bot, &vec![k].into());
        if now < self.next || of(ItemKind::DiamondPickaxe)? == 0 || of(ItemKind::Bucket)? + of(ItemKind::WaterBucket)? == 0 { return Ok(false); }
        // 已經蓋好門，或黑曜石夠了就不用再去
        if of(ItemKind::Obsidian)? + boxes::holds("obsidian") >= FRAME || build::planned("地獄傳送門") { return Ok(false); }
        let (Some(home), me) = (build::door(), see::block_at(bot.position()?)) else { return Ok(false) };
        let Some(pool) = pick(&load(), home, me) else { return Ok(false) };
        let begin = crate::TICKS.load(Relaxed);
        println!("        去岩漿池 {} {} {} 做黑曜石", pool.x, pool.y, pool.z);
        act::halt(bot, me).await?;
        let work = async {
            crate::farm::fill(bot, fence).await?;
            for _ in 0..200 {
                let me = see::block_at(bot.position()?);
                if (me.x - pool.x).abs().max((me.z - pool.z).abs()) <= 16 { break; }
                calm(bot)?;
                crate::ranch::toward(bot, fence, pool.up(1), 8, 6).await?;
            }
            obsidian(bot, fence, pool, FRAME).await
        };
        let did = tokio::time::timeout(Duration::from_secs(600), work).await.unwrap_or_else(|_| Err("10 分鐘內沒做完".into()));
        bot.set_crouching(false);
        self.next = now + (crate::TICKS.load(Relaxed) - begin) + wait(did.as_ref().err().map(|e| e.to_string()).as_deref());
        println!("        做黑曜石：{}", did.map_or_else(|e| format!("沒做成，{e}"), |_| "做好了".into()));
        Ok(true)
    }
}

/// 做完或沒做成以後，隔多久再去。只是被怪物打斷的很快就再試
fn wait(why: Option<&str>) -> u32 { if why.is_some_and(|w| w.starts_with(act::DISTURBED)) { SOON } else { AGAIN } }

/// 站在門框前面用打火石點著
pub async fn kindle(bot: &Client) -> Try {
    let gate = build::portal().ok_or("還沒蓋門")?;
    let front = gate.south(2);
    build::cross(bot, front).await?;
    if see::block_at(bot.position()?) != front { go::travel(bot, front, true).await?; }
    bot.hold(ItemKind::FlintAndSteel)?;
    let on = gate.down(1);
    if BlockKind::from(act::block(bot, on)?) != BlockKind::Obsidian { return Err("門框還沒蓋好".into()); }
    act::face(bot, act::aim(bot, on, true)?.ok_or("看不到門框底")?).await?;
    bot.block_interact(on);
    for _ in 0..40 { bot.wait_ticks(1).await; if BlockKind::from(act::block(bot, gate)?) == BlockKind::NetherPortal { return Ok(()); } }
    Err("沒點著".into())
}

/// 給畫面看的：進地獄還差什麼。名字、有幾個、要幾個
pub fn progress(bot: &Client) -> azalea::Result<Vec<(&'static str, i32, i32)>> {
    let of = |k: ItemKind| act::count(bot, &vec![k].into());
    let framed = build::portal().is_some_and(|p| act::block(bot, p.down(1)).is_ok_and(|s| BlockKind::from(s) == BlockKind::Obsidian));
    Ok(vec![
        ("鑽石鎬", of(ItemKind::DiamondPickaxe)?.min(1), 1), ("打火石", of(ItemKind::FlintAndSteel)?.min(1), 1), ("一桶水", of(ItemKind::WaterBucket)?.min(1), 1),
        ("找到岩漿池", load().iter().any(|p| p.1 >= FRAME) as i32, 1),
        ("黑曜石", if framed { FRAME } else { (of(ItemKind::Obsidian)? + boxes::holds("obsidian")).min(FRAME) }, FRAME), ("傳送門", framed as i32, 1),
    ])
}
pub fn burning(bot: &Client) -> bool { bot.component::<OnFire>().is_ok_and(|f| f.0) }
/// 著火了又有一桶水，就倒在腳下，火熄了再撈回來。回傳有沒有做
pub async fn douse(bot: &Client) -> Try<bool> {
    if !burning(bot) || bot.physics()?.is_in_water() || act::count(bot, &ItemKind::WaterBucket.into())? == 0 { return Ok(false); }
    let me = see::block_at(bot.position()?);
    if !firm(act::block(bot, me.down(1))?) { return Ok(false); }
    println!("        著火了，倒水");
    pour(bot, me).await?;
    for _ in 0..20 { if !burning(bot) { break; } bot.wait_ticks(1).await; }
    scoop(bot, me).await?;
    Ok(true)
}
/// 站在旁邊或上面，把水倒在 at 那格（底下要是實心的）
async fn pour(bot: &Client, at: BlockPos) -> Try {
    bot.hold(ItemKind::WaterBucket)?;
    act::face(bot, act::aim(bot, at.down(1), true)?.ok_or("看不到要倒水的地方")?).await?;
    act::use_held(bot)?;
    for _ in 0..30 { bot.wait_ticks(1).await; if go::wet(act::block(bot, at)?) { return Ok(()); } }
    Err("水沒倒出來".into())
}
async fn scoop(bot: &Client, at: BlockPos) -> Try {
    bot.hold(ItemKind::Bucket)?;
    act::face(bot, at.center()).await?;
    act::use_held(bot)?;
    for _ in 0..30 { bot.wait_ticks(1).await; if act::count(bot, &ItemKind::WaterBucket.into())? > 0 { return Ok(()); } }
    Err("水沒撈回來".into())
}

/// 站的地方、倒水的地方：岸邊要有兩格寬的實地，人站外面那格，水倒在靠岩漿那格，水流會把人往外推，不會推進池子
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bank { stand: BlockPos, water: BlockPos }
/// 池子附近最好的岸邊：伸手挖得到最多岩漿的。站的地方旁邊一格都不能有岩漿
fn bank(at: impl Fn(BlockPos) -> Option<BlockState>, pool: BlockPos) -> Option<Bank> {
    let is = |p: BlockPos, f: fn(BlockState) -> bool| at(p).is_some_and(f);
    let clear = |p: BlockPos| is(p, open) && is(p.up(1), open) && is(p.down(1), firm);
    let around = |p: BlockPos, r: i32| (-r..=r).flat_map(move |a| (-r..=r).map(move |b| p + BlockPos::new(a, 0, b)));
    around(pool, SAME).filter(|&l| is(l, source) && is(l.up(1), open)).flat_map(|l| DIRS.map(|(a, b)| (l, l + BlockPos::new(a, 1, b), l + BlockPos::new(a * 2, 1, b * 2))))
        .filter(|&(_, w, s)| clear(w) && clear(s) && (-1..=2).all(|y| around(s, 1).all(|p| !is(p.up(y), lava))))
        .map(|(_, w, s)| (reach(&at, w, source).len(), Bank { stand: s, water: w }))
        .filter(|a| a.0 as i32 >= FRAME).max_by_key(|(n, b)| (*n, -(b.stand.x - pool.x).abs() - (b.stand.z - pool.z).abs(), b.stand.x, b.stand.z)).map(|a| a.1)
}
/// 站在 from 挖得到的，低一格，近的先
fn reach(at: impl Fn(BlockPos) -> Option<BlockState>, from: BlockPos, f: fn(BlockState) -> bool) -> Vec<BlockPos> {
    let mut all: Vec<(i32, BlockPos)> = (-3..=3).flat_map(|a: i32| (-3..=3).map(move |b: i32| (a * a + b * b, from + BlockPos::new(a, -1, b)))).filter(|&(d, p)| (1..=10).contains(&d) && at(p).is_some_and(f)).collect();
    all.sort_by_key(|a| (a.0, a.1.x, a.1.z));
    all.into_iter().map(|a| a.1).collect()
}
/// 身邊幾格內有沒有岩漿
fn hot(bot: &Client, p: BlockPos, r: i32) -> azalea::Result<bool> {
    let world = bot.world()?;
    let world = world.read();
    Ok((-r..=r).any(|a| (-r..=r).any(|b| (-1..=1).any(|y| world.get_block_state(p + BlockPos::new(a, y, b)).is_none_or(lava)))))
}

/// 在這個池子做黑曜石，挖到身上有 want 個。要有一桶水和鑽石鎬
pub async fn obsidian(bot: &Client, fence: &Fence, pool: BlockPos, want: i32) -> Try {
    let of = |k: ItemKind| act::count(bot, &vec![k].into());
    if of(ItemKind::WaterBucket)? == 0 { return Err("沒有水".into()); }
    if of(ItemKind::DiamondPickaxe)? == 0 { return Err("沒有鑽石鎬".into()); }
    let room = { let m = bot.menu()?; m.player_slots_range().any(|i| m.slot(i).is_none_or(|s| !s.is_present())) };
    if !room && of(ItemKind::Obsidian)? == 0 { return Err("背包滿了，挖到也撿不起來".into()); }
    let spot = { let world = bot.world()?; let world = world.read(); bank(|p| world.get_block_state(p), pool) }.ok_or("沒有安全的岸邊")?;
    println!("        站在 {} {} {}，水倒在 {} {} {}", spot.stand.x, spot.stand.y, spot.stand.z, spot.water.x, spot.water.y, spot.water.z);
    for _ in 0..30 { if see::block_at(bot.position()?) == spot.stand { break; } calm(bot)?; go::hop(bot, fence, spot.stand, 3).await?; }
    act::halt(bot, spot.stand).await?;
    pour(bot, spot.water).await?;
    let did = mine(bot, fence, spot, want).await;
    bot.set_crouching(false);
    bot.walk(azalea::WalkDirection::None);
    // 水桶一定要拿回來
    if of(ItemKind::WaterBucket)? == 0 {
        if see::block_at(bot.position()?) != spot.stand { go::hop(bot, fence, spot.stand, 8).await.ok(); }
        if let Err(e) = scoop(bot, spot.water).await { println!("        {e}"); }
    }
    did
}
async fn mine(bot: &Client, fence: &Fence, spot: Bank, want: i32) -> Try {
    let have = || act::count(bot, &vec![ItemKind::Obsidian].into());
    bot.wait_ticks(60).await; // 等水流出去，岩漿變成黑曜石
    if hot(bot, spot.water, 2)? { return Err("水沒把旁邊的岩漿蓋住，不靠近".into()); }
    go::hop(bot, fence, spot.water, 2).await?;
    bot.set_crouching(true); // 蹲著才不會被水沖下去
    let begin = Instant::now();
    let mut dug = have()?;
    while have()? < want && begin.elapsed() < Duration::from_secs(300) {
        calm(bot)?;
        if burning(bot) || bot.health()? <= act::HURT { return Err("受傷了，先停".into()); }
        if hot(bot, spot.water, 2)? { return Err("旁邊又有岩漿，不挖了".into()); }
        let next = { let world = bot.world()?; let world = world.read(); reach(|p| world.get_block_state(p), spot.water, |s| BlockKind::from(s) == BlockKind::Obsidian) }.into_iter().find(|&p| act::aim(bot, p, false).is_ok_and(|a| a.is_some()));
        let Some(p) = next.filter(|_| dug < want) else { break };
        act::break_block(bot, p).await?;
        dug += 1;
        bot.wait_ticks(10).await;
    }
    bot.set_crouching(false);
    // 撿掉下去的。旁邊有岩漿的不去撿
    let end = Instant::now();
    while have()? < want && end.elapsed() < Duration::from_secs(40) {
        let drops: Vec<BlockPos> = see::near::<With<Item>>(bot)?.into_iter().filter(|e| e.get_component::<ItemItem>().is_some_and(|i| i.0.kind() == ItemKind::Obsidian)).filter_map(|e| e.position().ok()).map(see::block_at).collect();
        let Some(to) = drops.into_iter().find(|&p| (p.x - spot.water.x).abs().max((p.z - spot.water.z).abs()) <= 8 && hot(bot, p, 1).is_ok_and(|h| !h)) else { break };
        if go::hop_by(bot, fence, to, 3, 1).await.is_err() { bot.wait_ticks(10).await; }
    }
    println!("        身上有 {} 個黑曜石", have()?);
    if have()? >= want { Ok(()) } else { Err("還不夠，下次再挖".into()) }
}
fn calm(bot: &Client) -> Try { if see::look(bot, &Fence::default())?.foes.is_empty() { Ok(()) } else { Err(act::DISTURBED.into()) } }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::act::tests::flat;
    use BlockKind::*;
    /// 6×6 的岩漿池，四周是草地
    fn pool() -> Vec<(i32, i32, i32, BlockKind)> { (-3..3).flat_map(|x| (-3..3).map(move |z| (x, -1, z, Lava))).collect() }

    #[test]
    fn stands_back_from_the_lava() {
        let world = flat(&pool());
        let at = |p| world.1.get_block_state(p);
        let b = bank(at, BlockPos::new(8, 69, 8)).expect("有岸邊");
        assert!(at(b.stand.down(1)).is_some_and(firm) && at(b.water.down(1)).is_some_and(firm));
        assert_eq!((b.stand.x - b.water.x).abs() + (b.stand.z - b.water.z).abs(), 1);
        for a in -1..=1 { for c in -1..=1 { assert!(!at(b.stand + BlockPos::new(a, -1, c)).is_some_and(lava)); } }
        assert!(reach(at, b.water, source).len() as i32 >= FRAME);
    }
    /// 太小的、太遠的不去，其他的先去最近的
    #[test]
    fn picks_the_nearest_big_pool() {
        let (home, me) = (BlockPos::new(0, 64, 0), BlockPos::new(10, 64, 0));
        let all = [(BlockPos::new(12, 63, 0), 4), (BlockPos::new(600, 63, 0), 50), (BlockPos::new(-150, 63, 0), 30), (BlockPos::new(90, 63, 0), 12)];
        assert_eq!(pick(&all, home, me), Some(BlockPos::new(90, 63, 0)));
        assert_eq!(pick(&all[..2], home, me), None);
    }
    /// 順利就一直往同一邊，卡住和太遠才換
    #[test]
    fn keeps_going_one_way() {
        let home = BlockPos::new(0, 64, 0);
        let mut c = Course::new(0.);
        for n in 0..8 { assert_eq!(c.next(BlockPos::new(n * 20, 64, 0), home), 0.); }
        for x in [180, 178] { assert_eq!(c.next(BlockPos::new(x, 64, 0), home).abs(), 180., "太遠了，往回走"); }
        assert_eq!((c.way, c.trips), (137.5, 1), "回頭的路上不會一直換方向");
        // 走過三趟就走遠一點，但池子要在會去的範圍裡
        assert_eq!([0, 2, 3, 99].map(|trips| Course { trips, ..Course::new(0.) }.out()), [170, 170, 230, TRIP - 128]);
        let mut c = Course::new(0.);
        for _ in 0..5 { assert_eq!(c.next(home, home), 0.); }
        // 以前換一邊以後，下一段又再換，永遠走不出去
        for _ in 0..5 { assert_eq!(c.next(home, home), 137.5, "被擋住了，換一邊，而且要走一陣子"); }
        assert_eq!(c.next(home, home), 275.);
        // 真的發生過：剛從精英怪那裡逃回來，又往同一個方向走，被打死了
        let mut c = Course::new(90.);
        assert_eq!(c.next(home, home), 90.);
        c.avoid(BlockPos::new(0, 64, 60));
        for _ in 0..12 { let way = c.next(home, home); assert!(!c.risky(home, way), "{way}"); c.turn(); }
    }
    /// 太小的池子不夠做一個門，不去
    #[test]
    fn skips_puddles() {
        let world = flat(&[(0, -1, 0, Lava), (1, -1, 0, Lava)]);
        assert_eq!(bank(|p| world.1.get_block_state(p), BlockPos::new(8, 69, 8)), None);
    }
    #[test]
    fn comes_back_soon_after_a_monster() {
        assert_eq!((wait(Some(act::DISTURBED)), wait(Some("沒有安全的岸邊")), wait(None)), (SOON, AGAIN, AGAIN));
    }
    /// 一直往東走，經過的地方兩邊 8 個區塊內的池子都要看到，而且高低都行。以前只看得到一小部分
    #[test]
    fn misses_nothing_along_the_way() {
        let mut chunks = ChunkStorage::default();
        let mut keep = vec![]; // 世界只是指過去，要有人拿著
        let pools: Vec<BlockPos> = (0..20).map(|n| BlockPos::new(n * 16 + 5, 40 + n * 7, (n * 7 % 15 - 7) * 16 + 9)).collect();
        for x in -9..32 { for z in -9..=9 {
            let mut c = Chunk::default();
            for p in pools.iter().filter(|p| (p.x >> 4, p.z >> 4) == (x, z)) { c.set_block_state(&ChunkBlockPos::new((p.x & 15) as u8, p.y, (p.z & 15) as u8), Lava.into(), -64); }
            keep.push(chunks.upsert(ChunkPos::new(x, z), c));
        } }
        let (mut s, mut seen) = (Scout::default(), HashSet::new());
        for n in 0..24 { seen.extend(s.scan(&chunks, BlockPos::new(n * 16, 70, 0)).into_iter().map(|a| (a.0.x, a.0.y, a.0.z))); }
        let missed: Vec<_> = pools.iter().filter(|p| !seen.contains(&(p.x, p.y, p.z))).collect();
        assert!(missed.is_empty(), "漏掉 {missed:?}");
    }
    /// 露天的才看得到，蓋住的看不到；還沒載入的之後會再看；同一個池子只記一次
    #[test]
    fn sees_only_open_lava() {
        let mut put = pool();
        put.push((0, 3, 0, OakLeaves));
        let world = flat(&put);
        let mut s = Scout::default();
        let found = s.scan(&world.1, BlockPos::new(8, 70, 8));
        assert!(found.iter().any(|a| a.0 == BlockPos::new(9, 69, 8) && a.1 == 36));
        assert_eq!((found.len(), found.iter().any(|a| a.0 == BlockPos::new(8, 69, 8)), s.count()), (35, false, 1));
        assert!(s.scan(&world.1, BlockPos::new(8, 70, 8)).is_empty(), "看過了不用再看");
        let mut all = vec![];
        assert!(keep(&mut all, BlockPos::new(9, 69, 8), 20) && !keep(&mut all, BlockPos::new(6, 69, 6), 30) && keep(&mut all, BlockPos::new(60, 69, 6), 5));
        assert_eq!(all[0].1, 30);
    }
}
