//! 進地獄前的準備：記下看過的岩漿池、做打火石和鑽石鎬、著火用水桶自救、澆水做黑曜石。
//! 岩漿很危險：不踩到池子上，只站在岸邊伸手挖；水一直留著，挖開的洞才不會露出底下的岩漿
use crate::{act::{self, Try}, boxes, build, dig::{self, Trip}, go, see::{self, Fence}};
use azalea::block::{BlockState, fluid_state::{FluidKind, FluidState}};
use azalea::entity::metadata::{Item, ItemItem, OnFire};
use azalea::core::position::{ChunkBlockPos, ChunkPos};
use azalea::{BlockPos, Vec3, WalkDirection, bot::direction_looking_at, ecs::query::With, physics::collision::BlockWithShape, prelude::*};
use azalea::registry::builtin::{BlockKind, ItemKind};
use azalea::world::{Chunk, ChunkStorage, palette::Palette};
use mc_self_learn::life::TREK;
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
pub fn source(s: BlockState) -> bool { lava(s) && s.to_trait().property_map().get("level").is_some_and(|l| *l == "0") }
fn glassy(s: BlockState) -> bool { BlockKind::from(s) == BlockKind::Obsidian }
/// 挖得到黑曜石的：岩漿，或上次澆過水、還沒挖完的
fn rich(s: BlockState) -> bool { source(s) || glassy(s) }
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
fn save(all: &[(BlockPos, i32)]) { crate::trial::save(FILE, all.iter().map(|(p, n)| format!("{} {} {} {n}\n", p.x, p.y, p.z)).collect::<String>()).ok(); }
/// 很近，算同一個池子
pub fn same(p: BlockPos, q: BlockPos) -> bool { apart(p, q) <= SAME && (q.y - p.y).abs() <= 6 }
/// 記住一格岩漿。跟已經知道的池子很近就算同一個，記比較大的數字；記成 0 的是不能用的，不改。回傳是不是新的池子
fn keep(all: &mut Vec<(BlockPos, i32)>, p: BlockPos, n: i32) -> bool {
    if let Some(a) = all.iter_mut().find(|a| same(a.0, p)) { if a.1 > 0 { a.1 = a.1.max(n); } return false; }
    all.push((p, n));
    true
}
/// p 這附近有夠大的池子
pub fn note(p: BlockPos) { let mut all = load(); keep(&mut all, p, FRAME); save(&all); }
/// 記住的池子裡還沒挖完、離 me 最近的。bad 是這趟去過不行的
pub fn known(me: BlockPos, bad: &[BlockPos]) -> Option<BlockPos> {
    load().into_iter().filter(|(p, n)| *n >= FRAME && p.y < DEEP && apart(*p, me) <= BACK && !bad.iter().any(|&b| same(b, *p))).map(|a| a.0).min_by_key(|p| (apart(*p, me), p.x, p.z))
}
/// 在地底，這麼近的池子才回頭去挖
const BACK: i32 = 64;
/// 記住的這一池已經沒有好挖的岸邊了
pub fn spent(p: BlockPos) { if load().iter().any(|a| a.1 > 0 && same(a.0, p)) { forget(p); } }
/// p 這附近的池子挖完了或不能用，以後不去
pub fn forget(p: BlockPos) {
    let mut all = load();
    all.retain(|a| !same(a.0, p));
    all.push((p, 0));
    save(&all);
}

/// 找過岩漿的區塊，下一場不用再看：一行一個，x z
const LOOKED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/looked.txt");
/// 多看了這麼多個就存一次
const SAVE: usize = 20;
type Chunks = HashSet<(i32, i32)>;

/// 玩的時候順便留意地面上的岩漿。看過哪些區塊記下來，走到哪就把附近還沒看過的看完，不會漏掉。
/// 以前是跟著人走的一個框慢慢掃，人走得比掃的快，真的看到的只有經過的 15%
#[derive(Default)]
pub struct Scout { pub seen: Chunks, /** 已經存了幾個 */ kept: usize }
impl Scout {
    /// 接著以前看過的
    pub fn load() -> Self {
        let seen: Chunks = std::fs::read_to_string(LOOKED).unwrap_or_default().lines().filter_map(|l| { let (x, z) = l.split_once(' ')?; Some((x.parse().ok()?, z.parse().ok()?)) }).collect();
        Scout { kept: seen.len(), seen }
    }
    fn save(&mut self) {
        let mut all: Vec<_> = self.seen.iter().collect();
        all.sort();
        if let Err(e) = crate::trial::save(LOOKED, all.iter().map(|(x, z)| format!("{x} {z}\n")).collect::<String>()) { println!("        看過的地方存不起來：{e}"); }
        self.kept = self.seen.len();
    }
    /// 一共看過幾個區塊
    pub fn count(&self) -> usize { self.seen.len() }
    pub fn look(&mut self, bot: &Client) -> azalea::Result<()> {
        let me = see::block_at(bot.position()?);
        let found = { let world = bot.world()?; let world = world.read(); self.scan(&world.chunks, me) };
        if self.count() >= self.kept + SAVE { self.save(); }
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

/// 四周 4 個區塊內，不管蓋住沒有，y 0 以下、0 到 49、50 以上各有幾格岩漿。只用來確認伺服器送來的資料認得出岩漿
pub fn depths(bot: &Client) -> azalea::Result<[usize; 3]> {
    let (me, world) = (see::block_at(bot.position()?), bot.world()?);
    let world = world.read();
    let (low, mut n) = (world.chunks.min_y(), [0; 3]);
    for a in -4..=4 { for b in -4..=4 {
        let Some(chunk) = world.chunks.get(&ChunkPos::new((me.x >> 4) + a, (me.z >> 4) + b)) else { continue };
        let chunk = chunk.read();
        for y in low..low + chunk.sections.len() as i32 * 16 { for x in 0..16 { for z in 0..16 {
            if chunk.get_block_state(&ChunkBlockPos::new(x, y, z), low).is_some_and(source) { n[match y { ..0 => 0, 0..50 => 1, _ => 2 }] += 1; }
        } } }
    } }
    Ok(n)
}

/// 四周 4 個區塊內地底的岩漿池：上面是空氣、夠做一個門的，高的在前。只用來看，玩的時候不用
pub fn buried(bot: &Client) -> azalea::Result<Vec<(BlockPos, i32)>> {
    let (me, world) = (see::block_at(bot.position()?), bot.world()?);
    let world = world.read();
    let (low, mut all) = (world.chunks.min_y(), Vec::<(BlockPos, i32)>::new());
    for a in -4..=4 { for b in -4..=4 {
        let at = ChunkPos::new((me.x >> 4) + a, (me.z >> 4) + b);
        let Some(chunk) = world.chunks.get(&at) else { continue };
        let chunk = chunk.read();
        let get = |x, y, z| chunk.get_block_state(&ChunkBlockPos::new(x, y, z), low);
        for y in low..low + chunk.sections.len() as i32 * 16 - 1 { for x in 0..16 { for z in 0..16 {
            if !get(x, y, z).is_some_and(source) || !get(x, y + 1, z).is_some_and(|s| s.is_air()) { continue; }
            let p = BlockPos::new(at.x * 16 + x as i32, y, at.z * 16 + z as i32);
            match all.iter_mut().find(|q| q.0.y == y && apart(q.0, p) <= SAME) { Some(q) => q.1 += 1, None => all.push((p, 1)) }
        } } }
    } }
    all.retain(|a| a.1 >= FRAME);
    all.sort_by_key(|a| -a.0.y);
    Ok(all)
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
    // 往地底挖一趟，上半段大約用掉半把石鎬。真的發生過：挖到一半鎬壞了，用手挖，箱子裡明明有 20 把
    if see::total(bot, &[ItemKind::StonePickaxe, ItemKind::IronPickaxe])? < 100 && boxes::holds("stone_pickaxe") > 0 {
        boxes::some(bot, &build::boxes(bot)?.unwrap_or_default(), "stone_pickaxe", 1).await?;
        did.push("準備（從箱子拿了備用的石鎬）");
    }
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
/// 找岩漿最遠走到離家多遠。看得到更前面 128 格，所以不用走到 TRIP
const EDGE: i32 = TRIP - WIDE * 16;
/// 接下來去哪個池子：夠大、離家不遠的裡面最近的
fn pick(all: &[(BlockPos, i32)], home: BlockPos, me: BlockPos) -> Option<BlockPos> {
    let far = |a: BlockPos, b: BlockPos| (a.x - b.x).abs().max((a.z - b.z).abs());
    all.iter().filter(|(p, n)| *n >= FRAME && far(*p, home) <= TRIP).min_by_key(|(p, _)| (far(*p, me), p.x, p.z)).map(|a| a.0)
}
/// 橫的或直的比較遠的那個
pub fn apart(a: BlockPos, b: BlockPos) -> i32 { (a.x - b.x).abs().max((a.z - b.z).abs()) }
/// 從 me 往 way 一直走有多划算：最多平均走一格能多看到幾個沒看過的區塊。不走到離家 EDGE 以外
fn worth(seen: &Chunks, me: BlockPos, home: BlockPos, way: f64) -> f64 {
    let (c, s) = (way.to_radians().cos(), way.to_radians().sin());
    let (mut new, mut best) = (Chunks::new(), 0f64);
    for n in 1..=48 {
        let d = n as f64 * 16.;
        let p = BlockPos::new(me.x + (c * d).round() as i32, me.y, me.z + (s * d).round() as i32);
        if apart(p, home) > EDGE { break; }
        for a in -WIDE..=WIDE { for b in -WIDE..=WIDE { let k = ((p.x >> 4) + a, (p.z >> 4) + b); if !seen.contains(&k) { new.insert(k); } } }
        best = best.max(new.len() as f64 / (d + 80.));
    }
    best
}
/// 從 me 往 way 走 far 個區塊，沿路看得到、以前沒看過的區塊。不走到離家 EDGE 以外
fn ahead(seen: &Chunks, me: BlockPos, home: BlockPos, way: f64, far: i32) -> Chunks {
    let (c, s) = (way.to_radians().cos(), way.to_radians().sin());
    let at = |n: i32| BlockPos::new(me.x + (c * n as f64 * 16.).round() as i32, me.y, me.z + (s * n as f64 * 16.).round() as i32);
    (1..=far).map(at).take_while(|&p| apart(p, home) <= EDGE)
        .flat_map(|p| (-WIDE..=WIDE).flat_map(move |a| (-WIDE..=WIDE).map(move |b| ((p.x >> 4) + a, (p.z >> 4) + b)))).filter(|k| !seen.contains(k)).collect()
}
/// 出門往哪個方向走：往沒看過的地方最多的那邊一直走，被擋住或有精英怪就換一邊
pub struct Course { way: f64, legs: u32, mark: Option<BlockPos>, bad: Vec<BlockPos>, /** 在哪裡、往幾度走被擋住過 */ shut: Vec<(BlockPos, f64)>, /** 說過都看過了 */ told: bool }
impl Course {
    pub fn new(way: f64) -> Self { Course { way, legs: 0, mark: None, bad: vec![], shut: vec![], told: false } }
    /// 換一邊。每次轉 137.5 度，幾次以後四面八方都會走到
    pub fn turn(&mut self) { self.way = (self.way + 137.5) % 360.; (self.legs, self.mark) = (0, None); }
    /// 這裡遇到過精英怪，記住最近 6 個地方，不往那邊走
    pub fn avoid(&mut self, p: BlockPos) {
        if self.bad.iter().any(|b| b.distance_squared_to(p) < 100) { return; }
        if self.bad.len() >= 6 { self.bad.remove(0); }
        self.bad.push(p);
        self.turn();
    }
    /// 往 way 走 20 格或 40 格會不會碰到精英怪待的地方
    pub fn risky(&self, me: BlockPos, way: f64) -> bool {
        let (c, s) = (way.to_radians().cos(), way.to_radians().sin());
        [20., 40.].iter().any(|d| self.bad.iter().any(|b| ((me.x as f64 + c * d) - b.x as f64).hypot((me.z as f64 + s * d) - b.z as f64) < 30.))
    }
    /// 不久前在這附近往那邊走，被擋住了
    fn blocked(&self, me: BlockPos, way: f64) -> bool {
        self.shut.iter().any(|&(p, w)| apart(p, me) < 40 && ((way - w + 540.).rem_euclid(360.) - 180.).abs() < 30.)
    }
    /// 16 個方向裡走得通、又沒有精英怪的，從現在的方向開始排
    fn open(&self, me: BlockPos) -> Vec<(usize, f64)> {
        (0..16).map(|k| (self.way + k as f64 * 22.5) % 360.).enumerate().filter(|&(_, w)| !self.risky(me, w) && !self.blocked(me, w)).collect()
    }
    /// 再往外走 TREK 格，最多看得到幾個沒看過的區塊
    pub fn fresh(&self, me: BlockPos, home: BlockPos, seen: &Chunks) -> u32 {
        self.open(me).into_iter().map(|(_, w)| ahead(seen, me, home, w, TREK / 16).len()).max().unwrap_or(0) as u32
    }
    /// 這一段往幾度走，東邊是 0。seen 是看過的區塊
    pub fn next(&mut self, me: BlockPos, home: BlockPos, seen: &Chunks) -> f64 {
        self.legs += 1;
        // 走了 5 段還沒離開這附近，大概被湖或山擋住，記住這邊不通，只記最近 6 次
        if self.legs % 5 == 1 {
            if self.mark.is_some_and(|m| apart(m, me) < 30) { self.shut.push((me, self.way)); if self.shut.len() > 6 { self.shut.remove(0); } }
            self.mark = Some(me);
        }
        // 挑最划算的。原本的方向多算一點，才不會一直換來換去
        let good = self.open(me).into_iter().map(|(k, w)| (worth(seen, me, home, w) * if k == 0 { 1.5 } else { 1. }, w)).max_by(|a, b| a.0.total_cmp(&b.0));
        match good {
            Some((v, w)) if v > 0. => self.way = w,
            // 都看過了，或四面都不行：太遠就回頭，不然就到處走走
            _ if apart(me, home) > EDGE => return ((home.z - me.z) as f64).atan2((home.x - me.x) as f64).to_degrees(),
            _ => {
                if good.is_some() && !self.told { self.told = true; println!("        離家 {TRIP} 格內能看的都看過了，沒有露天的岩漿池"); }
                if self.legs % 5 == 1 { let legs = self.legs; self.turn(); (self.legs, self.mark) = (legs, Some(me)); }
                if let Some(&(_, w)) = self.open(me).first() { self.way = w; }
            }
        }
        self.way
    }
}
/// 裝備和工具都有了，就去做黑曜石：看過露天的池子就走過去，不然從家旁邊往地底挖
pub struct Miner { next: u32, trip: Option<Trip>, /** 下一趟在底下先往哪邊挖 */ way: usize, /** 要去挖哪種石頭、挖到身上有幾個，和多久以後才能再去 */ rock: Option<(ItemKind, i32)>, again: u32 }
/// 離家這麼近才開始往下挖，不然等下次回家再說
const NEAR: i32 = 40;
/// 至少缺這麼多才值得挖一趟，不然撿地面上的就好
pub const LOAD: i32 = 64;
/// 石鎬總共還能用這麼多次才下礦
pub const DIGS: u32 = 200;
/// 比這個低的池子是在地底聽到的，要從上面挖下去
const DEEP: i32 = 40;
impl Miner {
    pub fn new(way: usize) -> Self { Miner { next: 0, trip: None, way, rock: None, again: 0 } }
    /// 正在地底挖，先不要回家，也不要做別的
    pub fn busy(&self, now: u32) -> bool { self.trip.as_ref().is_some_and(|t| !t.late(now)) }
    /// p 有精英怪，離開那附近
    pub fn avoid(&mut self, p: BlockPos) { if let Some(t) = &mut self.trip { t.avoid(p); } }
    /// 不挖了，之後會傳送回家
    pub fn quit(&mut self, now: u32) {
        let had = self.trip.take().is_some();
        if self.rock.take().is_some() { self.again = now + SOON; } else if had { self.next = now + AGAIN; }
    }
    /// 現在能不能去：工具有了、還缺黑曜石，而且知道哪裡有池子，或離家夠近可以往下挖。正在挖也算
    pub fn ready(&self, bot: &Client, now: u32, me: BlockPos) -> azalea::Result<bool> {
        if self.busy(now) { return Ok(true); }
        let of = |k: ItemKind| act::count(bot, &vec![k].into());
        if now < self.next || of(ItemKind::DiamondPickaxe)? == 0 || of(ItemKind::Bucket)? + of(ItemKind::WaterBucket)? == 0 { return Ok(false); }
        // 已經蓋好門，或黑曜石夠了就不用再去
        if of(ItemKind::Obsidian)? + boxes::holds("obsidian") >= FRAME || build::planned("地獄傳送門") { return Ok(false); }
        // 人已經在地底深處，例如挖到一半斷線，就從這裡接著挖
        Ok(build::door().is_some_and(|home| me.y < 0 || apart(me, home) <= NEAR || pick(&load(), home, me).is_some()))
    }
    /// 缺很多石頭，為什麼現在不能去挖。可以去就是 None，離家多遠不管
    pub fn unfit(&self, bot: &Client, now: u32) -> azalea::Result<Option<String>> {
        // 真的發生過：只算最好的一把，沒有鐵鎬就永遠不到 200 次，帶了 4 把石鎬還是不去挖
        let picks = see::total(bot, &[ItemKind::StonePickaxe, ItemKind::IronPickaxe])? + crate::trek::spare(bot)? as u32 * 131;
        Ok(if self.trip.is_some() { Some("已經在挖了".into()) } else if picks < DIGS { Some(format!("鎬只能再用 {picks} 次")) } else if now < self.again { Some("剛挖過，等一下".into()) } else { None })
    }
    pub fn close(me: BlockPos) -> bool { build::door().is_some_and(|h| apart(h, me) <= NEAR) }
    /// 蓋東西缺 n 個 what，離家近、鎬也夠的話就去地底挖一趟。回傳去不去
    pub fn quarry(&mut self, bot: &Client, what: ItemKind, n: i32, now: u32) -> azalea::Result<bool> {
        let me = see::block_at(bot.position()?);
        if n < LOAD && what != ItemKind::RawGold || self.unfit(bot, now)?.is_some() || !Self::close(me) { return Ok(false); }
        self.rock = Some((what, act::count(bot, &vec![what].into())? + n));
        Ok(true)
    }
    /// 正在挖蓋東西的石頭嗎
    pub fn digs(&self) -> bool { self.rock.is_some() }
    /// 回傳有沒有做
    pub async fn step(&mut self, bot: &Client, fence: &Fence, now: u32) -> Try<bool> {
        let of = |k: ItemKind| act::count(bot, &vec![k].into());
        let begin = crate::TICKS.load(Relaxed);
        let want = self.rock.map_or(FRAME - boxes::holds("obsidian"), |r| r.1);
        // 一次只挖一小段，中間讓外面看怪物、吃東西、丟垃圾
        if let Some(trip) = &mut self.trip {
            let did = if trip.late(now) { Err("挖太久了".into()) } else {
                tokio::time::timeout(Duration::from_secs(450), trip.step(bot, fence, want)).await.unwrap_or_else(|_| Err("這一段做太久".into()))
            };
            bot.set_crouching(false);
            if matches!(did, Ok(true)) { return Ok(true); }
            let what = trip.rock().unwrap_or(ItemKind::Obsidian);
            println!("        地底這趟結束：{}，身上有 {} 個 {}", did.map_or_else(|e| e.to_string(), |_| "挖夠了".into()), of(what)?, what.to_str());
            let end = now + (crate::TICKS.load(Relaxed) - begin);
            self.trip = None;
            if self.rock.take().is_some() { self.again = end + SOON; } else { self.next = end + AGAIN; }
            return Ok(true);
        }
        let me = see::block_at(bot.position()?);
        if let Some((what, _)) = self.rock {
            println!("        從家旁邊往地底挖 {}，挖到身上有 {want} 個", what.to_str());
            act::halt(bot, me).await?;
            let did = tokio::time::timeout(Duration::from_secs(120), down(bot, fence)).await.unwrap_or_else(|_| Err("2 分鐘內沒挖下去".into()));
            let took = now + (crate::TICKS.load(Relaxed) - begin);
            match did {
                Ok(()) => (self.trip, self.way) = (Some(Trip::quarry(took, see::block_at(bot.position()?), self.way, what)), (self.way + 1) % 4),
                Err(e) => { println!("        沒挖成：{e}"); (self.rock, self.again) = (None, took + AGAIN); }
            }
            return Ok(true);
        }
        let Some(home) = build::door().filter(|_| self.ready(bot, now, me).unwrap_or(false)) else { return Ok(false) };
        let (pool, below) = (pick(&load(), home, me), me.y < 0);
        match pool { Some(p) => println!("        去岩漿池 {} {} {} 做黑曜石", p.x, p.y, p.z), None => println!("        不知道哪裡有岩漿，從家旁邊往地底挖") }
        act::halt(bot, me).await?;
        let work = async {
            if below { return Ok(true); }
            crate::farm::fill(bot, fence).await?;
            let deep = pool.is_none_or(|p| p.y < DEEP);
            if let Some(pool) = pool { for _ in 0..200 {
                if apart(see::block_at(bot.position()?), pool) <= if deep { 8 } else { 16 } { break; }
                calm(bot)?;
                crate::ranch::toward(bot, fence, if deep { BlockPos::new(pool.x, home.y, pool.z) } else { pool.up(1) }, 8, 6).await?;
            } }
            if !deep { return obsidian(bot, fence, pool.ok_or("沒有池子")?, want).await.map(|_| false); }
            down(bot, fence).await.map(|_| true)
        };
        let did = tokio::time::timeout(Duration::from_secs(600), work).await.unwrap_or_else(|_| Err("10 分鐘內沒做完".into()));
        bot.set_crouching(false);
        let took = crate::TICKS.load(Relaxed) - begin;
        if let Ok(true) = did {
            (self.trip, self.way) = (Some(Trip::new(now + took, see::block_at(bot.position()?), self.way, pool)), (self.way + 1) % 4);
            return Ok(true);
        }
        self.next = now + took + wait(did.as_ref().err().map(|e| e.to_string()).as_deref());
        println!("        做黑曜石：{}", did.map_or_else(|e| format!("沒做成，{e}"), |_| "做好了".into()));
        Ok(true)
    }
}
/// 站在 me，附近哪裡可以往下挖。在自己的領地附近的話，就挖在領地裡，也不挖在要蓋東西的地方。
/// 真的發生過：帝國蓋大以後，大門 24 格內沒有空地了，挖石頭和狩獵都下不去，所以找不到就再找遠一點。
/// 城牆圍起來以後，直線最近的在北城牆外面，走不過去，石頭一塊也沒挖，所以挑走過去最近的
fn spot(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, me: BlockPos, land: Option<&build::Land>, fence: &Fence, doors: &[Vec<BlockPos>]) -> Option<BlockPos> {
    let mine = land.filter(|l| l.holds(me));
    [24, 48].into_iter().find_map(|wide| {
        let built = others(at, me, wide, fence);
        let near = |inside: bool| {
            let all = dig::holes(at, me, wide, |p| !fence.out(p) && !see::close(p, &built) && if inside { mine.is_none_or(|l| l.free(p)) } else { land.is_none_or(|l| !l.taken(p)) }, 24);
            if all.is_empty() { return None; }
            doors.iter().find_map(|d| go::tour(at, fence, d, me, me, |p| all.contains(&p))).map(|path| path.last().map_or(me, |m| m.to))
        };
        near(true).or_else(|| near(false))
    })
}
/// 在附近找個地方，挖進地底，把洞口封好
pub async fn down(bot: &Client, fence: &Fence) -> Try {
    let me = see::block_at(bot.position()?);
    let (land, chunks) = (build::land(), bot.world()?.read().chunks.clone());
    let top = spot(|p| chunks.get_block_state(p), me, land.as_ref(), fence, &go::ways()).ok_or("附近走得到的地方都不能往下挖")?;
    println!("        從 {} {} {} 往下挖", top.x, top.y, top.z);
    for _ in 0..30 { if see::block_at(bot.position()?) == top { break; } calm(bot)?; if !go::hop_wide(bot, fence, top, 8, 0).await? { go::hop(bot, fence, top, 8).await?; } }
    act::halt(bot, top).await?;
    dig::enter(bot).await
}
/// 附近別人蓋的東西，自己的火把和領地裡的不算：領地裡別人蓋不了。
/// 真的發生過：開始加蓋二樓，舊屋頂和舊田不在新的設計圖裡，被當成別人的，家門口找不到地方往下挖
pub fn others(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos, wide: i32, fence: &Fence) -> Vec<BlockPos> {
    let mut built = see::theirs(see::buildings(at, me, wide, &fence.farms), fence);
    if !built.is_empty() && let Some(l) = build::land() { built.retain(|&p| !l.mine.contains(&p) && !l.holds(p)); }
    built
}

/// 做完或沒做成以後，隔多久再去。只是被怪物打斷的很快就再試
fn wait(why: Option<&str>) -> u32 { if why.is_some_and(|w| w.starts_with(act::DISTURBED)) { SOON } else { AGAIN } }

/// 門洞左下角在 gate 的話，門洞是哪 6 格、外框是哪 10 塊。四個角不算
fn frame(gate: BlockPos) -> (Vec<BlockPos>, Vec<BlockPos>) {
    let corner = |x: i32, y: i32| (x == -1 || x == 2) && (y == -1 || y == 3);
    let (hole, ring): (Vec<_>, Vec<_>) = (-1..=3).flat_map(|y| (-1..=2).map(move |x| (x, y))).filter(|&(x, y)| !corner(x, y)).partition(|&(x, y)| (0..2).contains(&x) && (0..3).contains(&y));
    let at = |all: Vec<(i32, i32)>| all.into_iter().map(|(x, y)| gate + BlockPos::new(x, y, 0)).collect();
    (at(hole), at(ring))
}
/// 站在門框前面用打火石點著。門洞裡只要有一片落葉，火就不會變成門，還會燒到旁邊的樹和柵欄，
/// 所以外框要完整、門洞要清空了才點
pub async fn kindle(bot: &Client) -> Try {
    let gate = build::portal().ok_or("還沒蓋門")?;
    let front = gate.south(2);
    build::cross(bot, front).await?;
    if see::block_at(bot.position()?) != front { go::travel(bot, front, true).await?; }
    let kind = |p| act::block(bot, p).map(BlockKind::from);
    if kind(gate)? == BlockKind::NetherPortal { return Ok(()); }
    let (hole, ring) = frame(gate);
    let lack = ring.iter().filter(|&&p| !kind(p).is_ok_and(|k| k == BlockKind::Obsidian)).count();
    if lack > 0 { return Err(format!("門框還差 {lack} 塊黑曜石").into()); }
    for &p in &hole { if !act::block(bot, p)?.is_air() { act::break_block(bot, p).await?; } }
    if !hole.iter().all(|&p| act::block(bot, p).is_ok_and(|s| s.is_air())) { return Err("門洞沒清空，先不點火".into()); }
    bot.hold(ItemKind::FlintAndSteel)?;
    let on = gate.down(1);
    act::face(bot, act::aim(bot, on, true)?.ok_or("看不到門框底")?).await?;
    bot.block_interact(on);
    for _ in 0..40 { bot.wait_ticks(1).await; if BlockKind::from(act::block(bot, gate)?) == BlockKind::NetherPortal { return Ok(()); } }
    Err("沒點著".into())
}

/// 給畫面看的：進地獄還差什麼。名字、有幾個、要幾個
pub fn progress(bot: &Client) -> azalea::Result<Vec<(&'static str, i32, i32)>> {
    let of = |k: ItemKind| act::count(bot, &vec![k].into());
    // 離家太遠、那邊還沒載入的話，當成還在。真的發生過：一出遠門，畫面就說傳送門不見了
    let framed = match build::portal() { Some(p) => { let world = bot.world()?; let s = world.read().get_block_state(p.down(1)); s.is_none_or(|s| BlockKind::from(s) == BlockKind::Obsidian) } None => false };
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
pub struct Bank { pub stand: BlockPos, pub water: BlockPos }
/// 一個岸邊至少要挖得到幾格才值得
pub const LEAST: i32 = 4;
/// p 旁邊一格內有岩漿，斜的和高低也算。不站在這種地方
pub fn beside(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos) -> bool { (-1..=1).any(|a| (-1..=1).any(|b| (-1..=2).any(|y| at(p + BlockPos::new(a, y, b)).is_some_and(lava)))) }
/// 池子四周的岸邊，和從那裡各挖得到幾格。dig 是石頭也算，挖開就是岸邊
pub fn banks(at: impl Fn(BlockPos) -> Option<BlockState>, pool: BlockPos, dig: bool) -> Vec<(i32, Bank)> {
    let is = |p: BlockPos, f: fn(BlockState) -> bool| at(p).is_some_and(f);
    let clear = |p: BlockPos| is(p.down(1), firm) && if dig { go::clear(&at, &[p.up(1), p], |_| false).is_some() } else { is(p, open) && is(p.up(1), open) };
    (-SAME..=SAME).flat_map(|a| (-SAME..=SAME).map(move |b| pool + BlockPos::new(a, 0, b))).filter(|&l| is(l, rich) && is(l.up(1), open))
        .flat_map(|l| DIRS.map(|(a, b)| (l + BlockPos::new(a, 1, b), l + BlockPos::new(a * 2, 1, b * 2), (-a, -b))))
        .filter(|&(w, s, _)| clear(w) && clear(s) && !beside(&at, s)).map(|(w, s, way)| (yields(&at, w, way), Bank { stand: s, water: w })).collect()
}
/// 站在 w 面向 way，伸手挖得到、又不會被旁邊的石頭擋住視線的岩漿有幾格
fn yields(at: impl Fn(BlockPos) -> Option<BlockState>, w: BlockPos, (a, b): (i32, i32)) -> i32 {
    let is = |p: BlockPos, f: fn(BlockState) -> bool| at(p).is_some_and(f);
    let side = |k: i32| w + BlockPos::new(b * k, 0, a * k);
    let wide = [-1, 1].map(|k| is(side(k), open) && is(side(k).up(1), open));
    (0..=3).flat_map(|m: i32| (-3..=3).map(move |k: i32| (m, k))).filter(|&(m, k)| (1..=10).contains(&(m * m + k * k)) && (k.abs() <= m || wide[(k > 0) as usize]))
        .map(|(m, k)| side(k) + BlockPos::new(a * m, 0, b * m)).filter(|&p| is(p.down(1), rich) && is(p, open)).count() as i32
}
/// 不用挖石頭的岸邊裡，挖得到最多岩漿的
fn bank(at: impl Fn(BlockPos) -> Option<BlockState>, pool: BlockPos) -> Option<Bank> {
    banks(at, pool, false).into_iter().filter(|a| a.0 >= LEAST).max_by_key(|(n, b)| (*n, -(b.stand.x - pool.x).abs() - (b.stand.z - pool.z).abs(), b.stand.x, b.stand.z)).map(|a| a.1)
}
/// 站在 from 挖得到的，低一格，近的先
fn reach(at: impl Fn(BlockPos) -> Option<BlockState>, from: BlockPos, f: fn(BlockState) -> bool) -> Vec<BlockPos> {
    let mut all: Vec<(i32, BlockPos)> = (-3..=3).flat_map(|a: i32| (-3..=3).map(move |b: i32| (a * a + b * b, from + BlockPos::new(a, -1, b)))).filter(|&(d, p)| (1..=10).contains(&d) && at(p).is_some_and(f)).collect();
    all.sort_by_key(|a| (a.0, a.1.x, a.1.z));
    all.into_iter().map(|a| a.1).collect()
}
/// p 四周 r 格內有沒有會碰到人的岩漿。低一格又被石頭蓋住的不算
fn hot(bot: &Client, p: BlockPos, r: i32) -> azalea::Result<bool> {
    let world = bot.world()?;
    let world = world.read();
    let at = |a, y, b| world.get_block_state(p + BlockPos::new(a, y, b));
    Ok((-r..=r).any(|a| (-r..=r).any(|b| (-1..=1).any(|y| at(a, y, b).is_none_or(lava) && !(y == -1 && at(a, 0, b).is_some_and(firm))))))
}

/// 在這個露天的池子做黑曜石，挖到身上有 want 個。一個岸邊不夠就換一個
pub async fn obsidian(bot: &Client, fence: &Fence, pool: BlockPos, want: i32) -> Try {
    for _ in 0..4 {
        let had = act::count(bot, &vec![ItemKind::Obsidian].into())?;
        if had >= want { return Ok(()); }
        let spot = { let world = bot.world()?; let world = world.read(); bank(|p| world.get_block_state(p), pool) }.ok_or("沒有安全的岸邊")?;
        for _ in 0..30 { if see::block_at(bot.position()?) == spot.stand { break; } calm(bot)?; go::hop(bot, fence, spot.stand, 3).await?; }
        harvest(bot, fence, spot, want).await?;
        if act::count(bot, &vec![ItemKind::Obsidian].into())? == had { break; }
    }
    if act::count(bot, &vec![ItemKind::Obsidian].into())? >= want { Ok(()) } else { Err("還不夠，下次再挖".into()) }
}
/// 站在岸邊把水倒進去，挖這裡挖得到的黑曜石，挖到身上有 want 個。要有一桶水和鑽石鎬，水桶一定會拿回來
pub async fn harvest(bot: &Client, fence: &Fence, spot: Bank, want: i32) -> Try {
    let of = |k: ItemKind| act::count(bot, &vec![k].into());
    if of(ItemKind::WaterBucket)? == 0 { return Err("沒有水".into()); }
    if of(ItemKind::DiamondPickaxe)? == 0 { return Err("沒有鑽石鎬".into()); }
    if act::full(bot)? && of(ItemKind::Obsidian)? == 0 { return Err("背包滿了，挖到也撿不起來".into()); }
    println!("        站在 {} {} {}，水倒在 {} {} {}", spot.stand.x, spot.stand.y, spot.stand.z, spot.water.x, spot.water.y, spot.water.z);
    act::halt(bot, spot.stand).await?;
    // 在石頭裡的話，先把面向池子的那兩格挖開
    let mut rock = false;
    for p in [spot.water.up(1), spot.water] { if !open(act::block(bot, p)?) { rock = true; act::break_block(bot, p).await?; } }
    let did = async { pour(bot, spot.water).await?; mine(bot, fence, spot, want).await }.await;
    bot.set_crouching(false);
    bot.walk(azalea::WalkDirection::None);
    // 水桶一定要拿回來
    if of(ItemKind::WaterBucket)? == 0 {
        if see::block_at(bot.position()?) != spot.stand { go::hop(bot, fence, spot.stand, 8).await.ok(); }
        if let Err(e) = scoop(bot, spot.water).await { println!("        {e}"); }
    }
    // 有怪物過來的話，把挖開的口補起來，躲在石頭裡等牠走
    if rock && did.is_err() { for p in [spot.water, spot.water.up(1)] { act::stuff(bot, p).await?; } }
    did
}
async fn mine(bot: &Client, fence: &Fence, spot: Bank, want: i32) -> Try {
    let have = || act::count(bot, &vec![ItemKind::Obsidian].into());
    bot.wait_ticks(60).await; // 等水流出去，岩漿變成黑曜石
    if hot(bot, spot.water, 2)? { return Err("水沒把旁邊的岩漿蓋住，不靠近".into()); }
    go::hop(bot, fence, spot.water, 2).await?;
    let feet = footing(bot, spot)?;
    let (begin, had) = (Instant::now(), have()?);
    let (mut dug, mut slips) = (had, 0);
    rest(bot, feet, 40).await?;
    while have()? < want && dug < want && begin.elapsed() < Duration::from_secs(300) {
        calm(bot)?;
        if burning(bot) || bot.health()? <= act::HURT { return Err(WOUNDED.into()); }
        let me = see::block_at(bot.position()?);
        if hot(bot, spot.water, 2)? || hot(bot, BlockPos::new(me.x, spot.water.y, me.z), 1)? { return Err("旁邊又有岩漿，不挖了".into()); }
        // 頭在水裡挖得慢五倍，也會淹死
        if { let (eye, world) = (bot.eye_position()?, bot.world()?); let world = world.read(); crate::swim::under(|p| world.get_block_state(p), eye) } { break; }
        let next = { let world = bot.world()?; let world = world.read(); order(|p| world.get_block_state(p), spot.water, me) }.into_iter().find(|&p| act::aim(bot, p, false).is_ok_and(|a| a.is_some()));
        let Some(p) = next else { break };
        let did = tokio::select! { d = act::break_block(bot, p) => d, e = stay(bot, feet) => e };
        match did {
            Ok(()) => dug += 1,
            // 被水推開，準心離開那一塊就會停，不是伺服器不讓挖：站穩再挖一次
            Err(e) if slips < SLIPS && [act::DENIED, act::UNSEEN].contains(&&*e.to_string()) => slips += 1,
            Err(e) => { bot.walk(WalkDirection::None); return Err(e); }
        }
        rest(bot, feet, 10).await?;
    }
    bot.walk(WalkDirection::None);
    let did = gather(bot, spot.water, want).await;
    act::press(bot, (None, false));
    println!("        挖了 {} 塊，身上有 {} 個黑曜石", dug - had, have()?);
    did
}
/// 一個岸邊最多被水推開幾次
const SLIPS: u32 = 8;
/// 站在池子裡的哪一格挖：離岸邊兩格最好，挖下來的掉在旁邊，自己就撿起來了。再過去一格內還有岩漿的話就站近一點
fn footing(bot: &Client, spot: Bank) -> azalea::Result<BlockPos> {
    let (way, mut to) = (spot.water - spot.stand, spot.water);
    for _ in 0..2 {
        let p = to + way;
        let free = firm(act::block(bot, p.down(1))?) && [p, p.up(1)].iter().all(|&q| act::block(bot, q).is_ok_and(|s| s.is_collision_shape_empty()));
        if !free || hot(bot, p, 1)? { break; }
        to = p;
    }
    Ok(to)
}
/// 要挖的黑曜石照順序排：離水源近的先，水才流得進挖開的坑；人站在 feet，腳下那塊最後。
/// 水沒蓋到的不挖，底下可能還有岩漿，掉下去會燒掉
fn order(at: impl Fn(BlockPos) -> Option<BlockState>, water: BlockPos, feet: BlockPos) -> Vec<BlockPos> {
    let is = |p: BlockPos, f: fn(BlockState) -> bool| at(p).is_some_and(f);
    let mut all: Vec<BlockPos> = [water, BlockPos::new(feet.x, water.y, feet.z)].into_iter().flat_map(|c| reach(&at, c, glassy)).collect();
    all.retain(|&p| is(p.up(1), go::wet) || DIRS.iter().any(|&(x, z)| is(p + BlockPos::new(x, 0, z), go::wet)));
    all.sort_by_key(|p| ((p.x, p.z) == (feet.x, feet.z), (p.x - water.x).pow(2) + (p.z - water.z).pow(2), p.x, p.z));
    all.dedup();
    all
}
/// 在水裡站住，不會自己結束。水流會一直把人往外推。
/// 真的發生過（2026-12-27）：以為蹲著就不會動，結果被沖走兩格，挖到一半就斷了
async fn stay(bot: &Client, to: BlockPos) -> Try {
    loop {
        bot.walk(keys(bot.position()?, bot.physics()?.velocity, to.center_bottom(), bot.direction()?.y_rot()));
        bot.wait_ticks(1).await;
    }
}
/// 站穩 n tick，順便等東西飄過來
async fn rest(bot: &Client, to: BlockPos, n: usize) -> Try { tokio::select! { e = stay(bot, to) => e, _ = bot.wait_ticks(n) => Ok(()) } }
/// 人在 at、速度 v、面向 yaw 度，想站在 to：要按哪些方向鍵。不轉頭，才不會打斷挖掘；差不多到了就不按
fn keys(at: Vec3, v: Vec3, to: Vec3, yaw: f32) -> WalkDirection {
    use WalkDirection::*;
    let d = to - at - v * 3.;
    if d.horizontal_distance() < 0.1 { return None; }
    let turn = ((-d.x).atan2(d.z).to_degrees() - yaw as f64).rem_euclid(360.);
    [Forward, ForwardRight, Right, BackwardRight, Backward, BackwardLeft, Left, ForwardLeft][(turn / 45.).round() as usize % 8]
}
/// 把掉下去的黑曜石撿起來。它們沉在挖開的坑裡，站在岸邊搆不到，要走進去。
/// 坑裡都是水，岩漿一碰到水就變成石頭，所以不會燙到；旁邊還露出岩漿的就不去撿
async fn gather(bot: &Client, water: BlockPos, want: i32) -> Try {
    let have = || act::count(bot, &vec![ItemKind::Obsidian].into());
    let begin = Instant::now();
    let mut lost: Vec<BlockPos> = vec![]; // 試過撿不到的
    while have()? < want && begin.elapsed() < Duration::from_secs(60) {
        bot.wait_ticks(1).await;
        calm(bot)?;
        let (me, had) = (bot.position()?, have()?);
        let drops: Vec<Vec3> = see::near::<With<Item>>(bot)?.into_iter().filter(|e| e.get_component::<ItemItem>().is_some_and(|i| i.0.kind() == ItemKind::Obsidian)).filter_map(|e| e.position().ok()).collect();
        // 走直線過去，經過的每一格旁邊都不能有岩漿。要走進坑裡的話，坑底和坑邊也不能有：水還沒流進去的時候會露出來
        let is = |p: BlockPos, f: fn(BlockState) -> bool| act::block(bot, p).is_ok_and(f);
        let safe = |to: Vec3| (0..=8).all(|n| {
            let p = see::block_at(me + (to - me) * (n as f64 / 8.));
            let (p, pit) = (BlockPos::new(p.x, water.y, p.z), BlockPos::new(p.x, water.y - 1, p.z));
            hot(bot, p, 1).is_ok_and(|h| !h) && (is(pit, firm) || ![pit, pit.down(1), pit.north(1), pit.south(1), pit.east(1), pit.west(1)].into_iter().any(|q| is(q, lava)))
        });
        let Some(to) = drops.into_iter().find(|&p| apart(see::block_at(p), water) <= 8 && !lost.contains(&see::block_at(p)) && safe(p)) else { break };
        for _ in 0..80 {
            if have()? > had { break; }
            if burning(bot) || bot.health()? <= act::HURT { return Err(WOUNDED.into()); }
            let at = bot.position()?;
            let far = (to - at).horizontal_distance();
            // 東西比較高，或頂到牆了就往上浮，不然就讓自己沉下去
            act::press(bot, ((far > 0.2).then(|| direction_looking_at(at, to).y_rot()), to.y > at.y + 0.6 || bot.physics()?.horizontal_collision));
            bot.wait_ticks(1).await;
        }
        act::press(bot, (None, false));
        if have()? == had { lost.push(see::block_at(to)); }
    }
    Ok(())
}
pub const WOUNDED: &str = "受傷了，先停";
/// 16 格內有沒有看得到的怪物。隔著石頭、在腳下洞裡的不算
pub fn quiet(bot: &Client) -> azalea::Result<bool> { Ok(crate::magic::seen(bot)?.first().is_none_or(|f| f.0 > 16.)) }
fn calm(bot: &Client) -> Try { if see::look(bot, &Fence::default())?.foes.is_empty() || quiet(bot)? { Ok(()) } else { Err(act::DISTURBED.into()) } }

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
    /// 水從 w 流出去的樣子，照遊戲的規則：一格矮一級，底下是空的就往下掉，不再往旁邊流
    fn flow(world: &ChunkStorage, w: BlockPos) {
        let water = |n: u8| BlockState::from(azalea::block::blocks::Water { level: azalea::block::properties::WaterLevel::from(n as azalea::block::BlockStateIntegerRepr) });
        let empty = |p: BlockPos| world.get_block_state(p).is_some_and(|s| s.is_collision_shape_empty());
        for x in 0..16 { for z in 0..16 { for y in w.y - 2..=w.y { let p = BlockPos::new(x, y, z); if world.get_block_state(p).is_some_and(go::wet) { world.set_block_state(p, Air.into()); } } } }
        let (mut todo, mut seen) = (std::collections::VecDeque::from([(w, 0u8)]), std::collections::HashMap::from([(w, 0u8)]));
        while let Some((p, n)) = todo.pop_front() {
            if seen[&p] != n { continue; }
            world.set_block_state(p, water(n));
            if empty(p.down(1)) { if seen.insert(p.down(1), 8) != Some(8) { todo.push_back((p.down(1), 8)); } if n != 0 { continue; } }
            let next = n % 8 + 1;
            if next > 7 { continue; }
            for (x, z) in DIRS { let q = p + BlockPos::new(x, 0, z); if empty(q) && seen.get(&q).is_none_or(|&m| m != 8 && m > next) { seen.insert(q, next); todo.push_back((q, next)); } }
        }
    }
    /// 真的發生過：蹲著也被水沖走兩格，挖到一半斷掉。要站到離岸邊兩格的地方，
    /// 轉頭看哪一邊、旁邊挖空了，都不會被沖走
    #[test]
    fn stands_firm_in_the_current() {
        use azalea::{entity::LookDirection, physics::client_movement::ClientMovementState, pathfinder::simulation::{SimulatedPlayerBundle, Simulation}};
        for (dx, dz) in DIRS {
            // 岸邊是 -1，池子從 0 開始，5 格寬，四周都是石頭
            let cell = |m: i32, k: i32| (dx * m + dz * k, dz * m + dx * k);
            let mut put = vec![];
            for m in -7..=7 { for k in -7i32..=7 {
                let ((x, z), pool) = (cell(m, k), m >= 0 && k.abs() <= 2);
                for y in [-3, -2, -1] { put.push((x, y, z, if pool { Obsidian } else { Deepslate })); }
                if !pool && (k != 0 || m < -3) { for y in [0, 1] { put.push((x, y, z, Deepslate)); } }
            } }
            let world = flat(&put);
            let pos = |m: i32, k: i32, y: i32| { let (x, z) = cell(m, k); BlockPos::new(8 + x, 70 + y, 8 + z) };
            let (w, feet) = (pos(-1, 0, 0), pos(1, 0, 0));
            let run = |sim: &mut Simulation, ticks: i32, yaw: f32, push: bool| -> f64 {
                let mut far = 0f64;
                for _ in 0..ticks {
                    let key = if push { keys(sim.position(), sim.physics().velocity, feet.center_bottom(), yaw) } else { WalkDirection::None };
                    let mut me = sim.app.world_mut().entity_mut(sim.entity);
                    me.insert(LookDirection::new(yaw, 40.));
                    me.get_mut::<ClientMovementState>().unwrap().move_direction = key;
                    sim.tick();
                    far = far.max((sim.position() - feet.center_bottom()).horizontal_distance());
                }
                far
            };
            flow(&world.1, w);
            // 什麼都不按就會被沖走，這樣才知道水真的在推
            let mut sim = Simulation::new(world.1.clone(), SimulatedPlayerBundle::new(pos(0, 0, 0).center_bottom()));
            assert!(run(&mut sim, 200, 0., false) > 2.5, "停在 {:?}", sim.position());
            let mut sim = Simulation::new(world.1.clone(), SimulatedPlayerBundle::new(w.center_bottom()));
            run(&mut sim, 60, 0., true);
            for n in 0..12 { let far = run(&mut sim, 20, n as f32 * 30., true); assert!(far < 0.35, "往 {dx} {dz}，面向 {} 度，被沖走 {far:.2} 格", n * 30); }
            // 一塊一塊挖空，水跟著流進去
            for (m, k) in [(0, 0), (0, 1), (0, -1), (1, 1), (1, -1), (2, 0), (2, 1), (2, -1)] {
                world.1.set_block_state(pos(m, k, -1), Air.into());
                flow(&world.1, w);
                let far = run(&mut sim, 40, (m * 70 + k * 40) as f32, true);
                assert!(far < 0.35 && sim.position().y > 69.9, "往 {dx} {dz}，挖掉 {m} {k} 以後在 {:?}", sim.position());
            }
        }
    }
    /// 離水源近的先挖，腳下那塊最後，水沒蓋到的不挖
    #[test]
    fn digs_next_to_the_water_first() {
        let mut put: Vec<(i32, i32, i32, BlockKind)> = (0..5).flat_map(|x| (-1..=1).map(move |z| (x, -1, z, Obsidian))).collect();
        put.extend((-1..3).flat_map(|x| (-1..=1).map(move |z| (x, 0, z, Water))));
        let world = flat(&put);
        let (w, feet) = (BlockPos::new(7, 70, 8), BlockPos::new(9, 70, 8));
        let all = order(|p| world.1.get_block_state(p), w, feet);
        let far = |p: &BlockPos| (p.x - w.x).pow(2) + (p.z - w.z).pow(2);
        let (last, rest) = all.split_last().unwrap();
        assert_eq!((*last, all.len()), (feet.down(1), 9), "{all:?}");
        assert!(rest.is_sorted_by_key(far) && all.iter().all(|p| p.x <= 10), "{all:?}");
    }
    /// 照設計圖蓋好門框，站在南邊兩格，看得到門洞底下那塊的上面，打火石才點得到。
    /// 門洞裡的落葉和樹葉也要看得到，才清得掉：真的那塊地上就有一片
    #[test]
    fn can_light_the_frame() {
        use crate::estate::{self, Part, Taste};
        for east in [true, false] {
            let plan = estate::design(&Taste::new(2, east), &[Part::Portal]);
            let &(x, _, z) = plan.keys().find(|k| k.1 == -1).unwrap();
            let world = flat(&[]);
            let gate = BlockPos::new(8, 70, 6);
            for ((a, y, c), s) in &plan { world.1.set_block_state(gate + BlockPos::new(a - x, *y, c - z), estate::state(s).unwrap()); }
            let front = gate.south(2);
            let (hole, ring) = frame(gate);
            assert!(hole.len() == 6 && hole.iter().all(|&p| world.1.get_block_state(p).is_some_and(|s| s.is_air())), "門洞是空的");
            assert!(ring.len() == FRAME as usize && ring.iter().all(|&p| world.1.get_block_state(p) == Some(BlockKind::Obsidian.into())), "外框是黑曜石");
            assert!([front, front.up(1)].iter().all(|&p| world.1.get_block_state(p).is_some_and(|s| s.is_air())));
            let eye = front.center_bottom() + Vec3::new(0., 1.62, 0.);
            assert!(act::sight(&world.1, eye, 4.5, gate.down(1), true).is_some());
            for &p in &hole { world.1.set_block_state(p, if p.y == gate.y { BlockKind::LeafLitter } else { BlockKind::OakLeaves }.into()); }
            for &p in &hole { assert!(act::sight(&world.1, eye, 4.5, p, false).is_some(), "清不到 {p:?}"); world.1.set_block_state(p, BlockState::AIR); }
        }
    }
    /// 上次澆過水、還沒挖完的池子，也算有得挖
    #[test]
    fn counts_obsidian_left_from_last_time() {
        let all: Vec<_> = pool().into_iter().map(|(x, y, z, _)| (x, y, z, Obsidian)).collect();
        let world = flat(&all);
        assert!(bank(|p| world.1.get_block_state(p), BlockPos::new(8, 69, 8)).is_some());
    }
    /// 太小的、太遠的不去，其他的先去最近的
    #[test]
    fn picks_the_nearest_big_pool() {
        let (home, me) = (BlockPos::new(0, 64, 0), BlockPos::new(10, 64, 0));
        let all = [(BlockPos::new(12, 63, 0), 4), (BlockPos::new(600, 63, 0), 50), (BlockPos::new(-150, 63, 0), 30), (BlockPos::new(90, 63, 0), 12)];
        assert_eq!(pick(&all, home, me), Some(BlockPos::new(90, 63, 0)));
        assert_eq!(pick(&all[..2], home, me), None);
    }
    /// 站在 p 會看到的區塊
    fn sees(seen: &mut Chunks, p: BlockPos) { for a in -WIDE..=WIDE { for b in -WIDE..=WIDE { seen.insert(((p.x >> 4) + a, (p.z >> 4) + b)); } } }
    /// 順利就一直往同一邊，卡住、有精英怪才換
    #[test]
    fn keeps_going_one_way() {
        let home = BlockPos::new(0, 64, 0);
        let (mut c, mut seen) = (Course::new(45.), Chunks::new());
        for n in 0..12 { let p = BlockPos::new(n * 14, 64, n * 14); sees(&mut seen, p); assert_eq!(c.next(p, home, &seen), 45.); }
        // 以前換一邊以後，下一段又再換，永遠走不出去
        let (mut c, mut seen) = (Course::new(0.), Chunks::new());
        sees(&mut seen, home);
        for _ in 0..5 { assert_eq!(c.next(home, home, &seen), 0.); }
        let way = c.next(home, home, &seen);
        assert!((30. ..=330.).contains(&way), "被擋住了要換一邊：{way}");
        for _ in 0..4 { assert_eq!(c.next(home, home, &seen), way, "換了要走一陣子"); }
        let third = c.next(home, home, &seen);
        assert!(!c.blocked(home, third) && c.blocked(home, 0.) && c.blocked(home, way), "兩邊都不通：{third}");
        // 真的發生過：剛從精英怪那裡逃回來，又往同一個方向走，被打死了
        let mut c = Course::new(90.);
        assert_eq!(c.next(home, home, &seen), 90.);
        c.avoid(BlockPos::new(0, 64, 60));
        for _ in 0..12 { let way = c.next(home, home, &seen); assert!(!c.risky(home, way), "{way}"); c.turn(); }
    }
    /// 都看過了就到處走走，但不往精英怪那邊；太遠就回頭
    #[test]
    fn wanders_when_all_is_seen() {
        let home = BlockPos::new(0, 64, 0);
        let mut seen = Chunks::new();
        for x in -40..40 { for z in -40..40 { seen.insert((x, z)); } }
        let mut c = Course::new(0.);
        c.avoid(BlockPos::new(40, 64, 0));
        let mut all = HashSet::new();
        for n in 0..60 { let p = BlockPos::new(-n * 2, 64, 0); let way = c.next(p, home, &seen); assert!(!c.risky(p, way), "{way}"); all.insert(way as i32); }
        assert!(all.len() > 4, "只走 {all:?}");
        assert_eq!(c.next(BlockPos::new(0, 64, EDGE + 5), home, &seen), -90.);
    }
    /// 每 5 分鐘回家一趟再出門，一小時內把離家 500 格的地方看過大半，不走到更遠。以前只會重看家附近
    #[test]
    fn sees_new_places_every_trip() {
        let home = BlockPos::new(0, 64, 0);
        let (mut c, mut seen) = (Course::new(200.), Chunks::new());
        let mut had = 0;
        for trip in 0..12 {
            let mut p = home;
            c.turn();
            for _ in 0..40 {
                sees(&mut seen, p);
                let w = c.next(p, home, &seen).to_radians();
                p += BlockPos::new((w.cos() * 17.).round() as i32, 0, (w.sin() * 17.).round() as i32);
                assert!(apart(p, home) <= EDGE + 40, "走太遠 {p:?}");
            }
            if trip < 4 { assert!(seen.len() > had + 250, "第 {trip} 趟只多看了 {} 個", seen.len() - had); }
            had = seen.len();
        }
        assert!(seen.len() > 3000, "只看了 {} 個", seen.len());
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
    /// 牆外面直線比較近，可是走不過去：挑牆裡面走得到的。牆有缺口就可以出去
    #[test]
    fn digs_where_she_can_walk() {
        let world = |gap: bool| move |p: BlockPos| Some(if p.y < 60 { Stone } else if p.y < 64 { Dirt }
            else if p.y < 71 && p.z == -10 && !(gap && p.x == 3) { StoneBricks }
            else if p.y == 64 && p.z == -9 && p.x == 3 { Air }
            else if p.y == 64 && p.z > -10 && p.x.abs() <= 20 && p.z <= 20 && (p.x + p.z).rem_euclid(5) == 0 && p.x.abs() > 2 { OakPlanks } else { Air }.into());
        let me = BlockPos::new(0, 64, 0);
        let near = dig::hole(world(false), me, 24, |_| true).unwrap();
        assert!(near.z < -10, "直線最近的在牆外 {near:?}");
        let inside = spot(world(false), me, None, &Fence::default(), &[vec![]]).expect("牆裡面也有地方");
        assert!(inside.z > -10, "{inside:?}");
        assert!(spot(world(true), me, None, &Fence::default(), &[vec![]]).unwrap().z < -10, "有缺口就走得出去");
    }
    /// NOW 是從伺服器抓下來的方塊，ME 是人站的地方：家門口找不找得到地方往下挖
    #[test]
    fn digs_down_from_home() {
        let (Ok(file), Ok(me)) = (std::env::var("NOW"), std::env::var("ME")) else { return };
        let raw = std::fs::read(file).unwrap();
        let cut = raw.iter().position(|b| *b == b'\n').unwrap();
        let v: serde_json::Value = serde_json::from_slice(&raw[..cut]).unwrap();
        let (w, h) = (v["w"].as_i64().unwrap() as i32, v["h"].as_i64().unwrap() as i32);
        let a: Vec<i32> = v["at"].as_array().unwrap().iter().map(|n| n.as_i64().unwrap() as i32).collect();
        let kinds: Vec<Option<BlockState>> = v["names"].as_array().unwrap().iter().map(|s| crate::estate::state(s.as_str().unwrap().trim_end())).collect();
        let at = |p: BlockPos| {
            let (x, y, z) = (p.x - a[0], p.y - a[1], p.z - a[2]);
            if x < 0 || z < 0 || y < 0 || x >= w || z >= w { return None; }
            if y >= h { return Some(BlockState::AIR); }
            let i = cut + 1 + ((y * w + z) * w + x) as usize * 2;
            kinds[u16::from_le_bytes([raw[i], raw[i + 1]]) as usize]
        };
        let n: Vec<i32> = me.split_whitespace().map(|n| n.parse().unwrap()).collect();
        let me = BlockPos::new(n[0], n[1], n[2]);
        let land = build::land().unwrap();
        let fence = Fence { farms: crate::farm::load(), ..Default::default() };
        let built = others(at, me, 24, &fence);
        println!("領地裡 {}，別人的 {} 塊：{:?}", land.holds(me), built.len(), built.iter().take(12).map(|&p| (p.x, p.y, p.z, at(p).map(|s| BlockKind::from(s)))).collect::<Vec<_>>());
        for wide in [24, 40] {
            println!("{wide} 格內：都不管 {:?}，不管別人的 {:?}，不管要蓋的 {:?}，照規則 {:?}", dig::hole(at, me, wide, |_| true), dig::hole(at, me, wide, |p| !land.taken(p)), dig::hole(at, me, wide, |p| !see::close(p, &built)), dig::hole(at, me, wide, |p| !see::close(p, &built) && !land.taken(p)));
        }
        let begin = std::time::Instant::now();
        let top = spot(at, me, Some(&land), &fence, &go::ways()).expect("找不到地方往下挖");
        println!("挖在 {top:?}，找了 {} 毫秒", begin.elapsed().as_millis());
        // 以前挑直線最近的，走不走得到都不管
        let old = [24, 48].into_iter().find_map(|wide| { let built = others(at, me, wide, &fence); [true, false].into_iter().find_map(|inside| dig::hole(at, me, wide, |p| !fence.out(p) && !see::close(p, &built) && if inside { !land.holds(me) || land.free(p) } else { !land.taken(p) })) });
        for (who, p) in [("以前", old), ("現在", Some(top))] { if let Some(p) = p { println!("{who} {p:?}：{:?} 步", go::ways().iter().find_map(|d| go::tour(at, &fence, d, me, p, |q| q == p)).map(|a| a.len())); } }
        assert!(!built.iter().any(|&p| land.holds(p)) && !land.taken(top));
    }
}
