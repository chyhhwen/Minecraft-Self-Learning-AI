//! 重播的底圖：她走到哪裡，就把附近從上面看下來的方塊和高度記在 docs/map/。
//! 分三層：o 是地面，u 是地底，n 是地獄；後兩層記的是她那一層的地板。每 64×64 格一個檔，一天最多一份，所以看得到領地一天一天變大。
//! docs/ 是公開的：領地外面別人蓋的東西留白，也不記其他玩家
use crate::{claim, hell, see};
use azalea::{BlockPos, physics::collision::BlockWithShape, prelude::*, registry::builtin::BlockKind, world::ChunkStorage};
use serde_json::{Value, json};
use std::{collections::HashMap, fs, path::PathBuf, sync::Mutex, time::{Instant, SystemTime}};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/map");
/// 一個檔幾格寬
const SIDE: i32 = 64;
const AREA: usize = (SIDE * SIDE) as usize;
/// 地面看幾格內、地底看幾格內、地獄看幾格內。地獄每趟都很短，所以一次看遠一點
const WIDE: i32 = 40;
const NEAR: i32 = 24;
const FAR: i32 = 64;
/// 地獄的岩漿海有多高，往下至少看到這裡
const SEA: i32 = 31;
/// 走了幾格或過了幾秒再看一次，每幾秒存檔一次
const STRIDE: i32 = 12;
const REST: u64 = 60;
/// 記憶體裡最多留幾塊
const KEEP: usize = 48;

/// 一格：最上面是什麼、多高。空的名字是不知道
type Cell = (String, i32);
type Key = (char, i32, i32);
/// 一塊地圖。changed 是跟檔案不一樣了
struct Tile { cells: Vec<Cell>, changed: bool }
#[derive(Default)]
struct Book { tiles: HashMap<Key, Tile>, seen: Option<(char, BlockPos, Instant)>, saved: Option<Instant> }
static BOOK: Mutex<Option<Book>> = Mutex::new(None);

/// 第幾天，台灣時間
fn today() -> u64 { SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| (d.as_secs() + 8 * 3600) / 86400) }
fn title((layer, x, z): Key, day: u64) -> String { format!("{layer}_{x}_{z}_{day}") }
/// 檔名拆回哪一塊、哪一天
fn parse(name: &str) -> Option<(Key, u64)> {
    let w: Vec<&str> = name.split('_').collect();
    let [layer, x, z, day] = w[..] else { return None };
    Some(((layer.chars().next().filter(|_| layer.len() == 1)?, x.parse().ok()?, z.parse().ok()?), day.parse().ok()?))
}
/// 連著一樣的寫成「值, 幾個」
fn squeeze(all: impl Iterator<Item = i32>) -> Vec<i32> {
    let mut out: Vec<i32> = vec![];
    for v in all { if let [.., old, n] = &mut out[..] && *old == v { *n += 1; } else { out.extend([v, 1]); } }
    out
}
fn spread(v: &Value) -> Option<Vec<i32>> {
    let all: Vec<i32> = v.as_array()?.iter().map(|n| n.as_i64().map(|n| n as i32)).collect::<Option<_>>()?;
    Some(all.chunks_exact(2).flat_map(|p| std::iter::repeat_n(p[0], p[1].clamp(0, AREA as i32) as usize)).collect())
}
fn write(name: &str, cells: &[Cell]) -> String {
    let mut names = vec![""];
    let top: Vec<i32> = cells.iter().map(|c| names.iter().position(|n| *n == c.0).unwrap_or_else(|| { names.push(&c.0); names.len() - 1 }) as i32).collect();
    format!("TILE({})\n", json!([name, names, squeeze(top.into_iter()), squeeze(cells.iter().map(|c| c.1))]))
}
fn read(s: &str) -> Option<Vec<Cell>> {
    let v: Value = serde_json::from_str(s.trim_end().strip_prefix("TILE(")?.strip_suffix(')')?).ok()?;
    let (names, top, high) = (v.get(1)?.as_array()?, spread(v.get(2)?)?, spread(v.get(3)?)?);
    let cells: Vec<Cell> = top.iter().zip(high).map(|(&n, h)| Some((names.get(n as usize)?.as_str()?.to_string(), h))).collect::<Option<_>>()?;
    (cells.len() == AREA).then_some(cells)
}
/// 存過的每一份
fn files() -> Vec<(Key, u64)> { fs::read_dir(DIR).map_or(vec![], |d| d.flatten().filter_map(|f| parse(f.file_name().to_str()?.strip_suffix(".js")?)).collect()) }

fn open(at: &impl Fn(BlockPos) -> Option<azalea::block::BlockState>, p: BlockPos) -> Option<bool> {
    let s = at(p)?;
    let k = BlockKind::from(s);
    let k = k.to_str().trim_start_matches("minecraft:");
    Some(s.is_air() || matches!(k, "barrier" | "light" | "structure_void" | "short_grass" | "tall_grass" | "fern" | "large_fern" | "short_dry_grass" | "tall_dry_grass"
        | "fire" | "soul_fire" | "crimson_roots" | "warped_roots" | "nether_sprouts" | "crimson_fungus" | "warped_fungus" | "weeping_vines" | "weeping_vines_plant" | "twisting_vines" | "twisting_vines_plant") || k.ends_with("torch"))
}
/// 從 from 往下看，最上面是哪一格。inside 是在洞裡：先往下找到空的地方，再找地板
fn top(at: &impl Fn(BlockPos) -> Option<azalea::block::BlockState>, from: BlockPos, deep: i32, inside: bool) -> Option<BlockPos> {
    let mut hollow = !inside;
    for n in 0..deep {
        let p = from.down(n);
        if open(at, p)? { hollow = true; } else if hollow { return Some(p); }
    }
    None
}
/// 頭上蓋了好幾格就是在地底。只有屋頂或樹葉不算
fn below(at: &impl Fn(BlockPos) -> Option<azalea::block::BlockState>, me: BlockPos) -> bool { me.y < 60 && (2..40).filter(|&n| at(me.up(n)).is_some_and(|s| s.is_collision_shape_full())).count() >= 5 }

/// 看一次附近，回傳哪一層和每一格。claims 是自己的領地
fn look(chunks: &ChunkStorage, me: BlockPos, nether: bool, claims: &[claim::Area]) -> (char, Vec<(i32, i32, Cell)>) {
    let at = |p: BlockPos| chunks.get_block_state(p);
    let inside = nether || below(&at, me);
    let (layer, wide) = if nether { ('n', FAR) } else if inside { ('u', NEAR) } else { ('o', WIDE) };
    let mut out = vec![];
    for x in me.x - wide..=me.x + wide { for z in me.z - wide..=me.z + wide {
        let (from, deep) = if inside { (me.y + 5, if nether { (me.y + 6 - SEA).max(26) } else { 26 }) } else { (me.y + 56, 140) };
        let Some(p) = top(&at, BlockPos::new(x, from, z), deep, inside) else { continue };
        let Some(s) = at(p) else { continue };
        let k = BlockKind::from(s);
        let name = k.to_str().trim_start_matches("minecraft:");
        let mine = claims.iter().any(|a| (a[0]..=a[3]).contains(&x) && (a[2]..=a[5]).contains(&z));
        let theirs = !mine && see::made(s) && !(nether && name.contains("nether_brick"));
        out.push((x, z, if theirs { (String::new(), 0) } else { (name.to_string(), p.y) }));
    } }
    (layer, out)
}
impl Book {
    fn put(&mut self, layer: char, all: Vec<(i32, i32, Cell)>) {
        let mut old: Option<Vec<(Key, u64)>> = None;
        for (x, z, cell) in all {
            let key = (layer, x.div_euclid(SIDE), z.div_euclid(SIDE));
            let tile = self.tiles.entry(key).or_insert_with(|| {
                // 接著上次存的繼續畫
                let last = old.get_or_insert_with(files).iter().filter(|f| f.0 == key).max_by_key(|f| f.1).copied();
                let cells = last.and_then(|(k, d)| read(&fs::read_to_string(format!("{DIR}/{}.js", title(k, d))).ok()?));
                Tile { cells: cells.unwrap_or_else(|| vec![(String::new(), 0); AREA]), changed: false }
            });
            let c = &mut tile.cells[(z.rem_euclid(SIDE) * SIDE + x.rem_euclid(SIDE)) as usize];
            if *c != cell { *c = cell; tile.changed = true; }
        }
    }
    fn save(&mut self) -> std::io::Result<()> {
        if self.tiles.values().any(|t| t.changed) {
            fs::create_dir_all(DIR)?;
            let day = today();
            for (k, t) in self.tiles.iter_mut().filter(|t| t.1.changed) { let name = title(*k, day); swap(PathBuf::from(DIR).join(format!("{name}.js")), &write(&name, &t.cells))?; t.changed = false; }
            let mut all: Vec<String> = files().into_iter().map(|(k, d)| title(k, d)).collect();
            all.sort();
            swap(PathBuf::from(DIR).join("index.js"), &format!("MAPS({})\n", json!(all)))?;
        }
        if self.tiles.len() > KEEP { self.tiles.clear(); }
        Ok(())
    }
}
/// 先寫在旁邊再換過去，網頁才不會讀到一半
fn swap(to: PathBuf, s: &str) -> std::io::Result<()> { let new = to.with_extension("new"); fs::write(&new, s)?; fs::rename(new, to) }

/// 每幾秒叫一次：走遠了或過了一陣子才真的看
pub async fn update(bot: &Client) -> azalea::Result<()> {
    let (me, nether) = (see::block_at(bot.position()?), hell::inside(bot)?);
    if crate::end::inside(bot)? { return Ok(()); }
    let chunks = bot.world()?.read().chunks.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let mut book = BOOK.lock().unwrap();
        let book = book.get_or_insert_default();
        let dim = if nether { 'n' } else { 'o' };
        if book.seen.is_none_or(|(d, p, t)| d != dim || (p.x - me.x).abs().max((p.z - me.z).abs()).max((p.y - me.y).abs()) >= STRIDE || t.elapsed().as_secs() >= REST) {
            let (layer, all) = look(&chunks, me, nether, &claim::load());
            book.put(layer, all);
            book.seen = Some((dim, me, Instant::now()));
        }
        if book.saved.is_none_or(|t| t.elapsed().as_secs() >= REST) { if let Err(e) = book.save() { println!("        地圖記不下來：{e}"); } book.saved = Some(Instant::now()); }
    }).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 存了再讀回來要一樣；檔名也是
    #[test]
    fn keeps_every_cell() {
        assert_eq!(squeeze([5, 5, 5, 0, 5].into_iter()), [5, 3, 0, 1, 5, 1]);
        let mut cells = vec![(String::new(), 0); AREA];
        for (n, c) in cells.iter_mut().enumerate().skip(100) { *c = (["grass_block", "water", "oak_planks"][n / 7 % 3].to_string(), 60 + n as i32 / 900); }
        let s = write("o_-5_-1_20819", &cells);
        assert_eq!(read(&s), Some(cells));
        assert_eq!(parse("o_-5_-1_20819"), Some((('o', -5, -1), 20819)));
        assert_eq!((parse("index"), read("TILE([\"a\",[\"\"],[0,3],[0,3]])")), (None, None));
    }
    /// 屋頂看得到，洞裡看的是地板，火把和雜草不算
    #[test]
    fn looks_down() {
        use BlockKind::*;
        let at = |p: BlockPos| Some(match p.y { 70 => OakPlanks, 65 if p.x == 1 => Torch, 65 if p.x == 2 => ShortGrass, 64 => GrassBlock, 40..64 => Stone, 30 => Netherrack, _ => Air }.into());
        let from = |y: i32, x: i32| BlockPos::new(x, y, 0);
        assert_eq!(top(&at, from(100, 0), 140, false).map(|p| p.y), Some(70));
        for x in 0..3 { assert_eq!(top(&at, from(69, x), 140, false).map(|p| p.y), Some(64)); }
        assert_eq!(top(&at, from(41, 0), 26, true).map(|p| p.y), Some(30), "先穿過石頭，再找地板");
        assert_eq!(top(&at, from(60, 0), 10, true), None, "整條都是石頭");
        assert!(below(&at, from(35, 0)) && !below(&at, from(65, 0)));
    }
    /// 地獄：看得到 64 格遠，站得再高也看得到下面的岩漿海；火和菌絲不算地板，別人蓋的留白
    #[test]
    fn looks_around_the_nether() {
        use azalea::{core::position::ChunkPos, world::{Chunk, PartialChunkStorage}};
        use BlockKind::*;
        let (mut near, mut chunks) = (PartialChunkStorage::new(8), ChunkStorage::default());
        for x in -5..=5 { for z in -5..=5 { near.set(&ChunkPos::new(x, z), Some(Chunk::default()), &mut chunks); } }
        let me = BlockPos::new(0, 90, 0);
        for x in -70..=70 { for z in -70..=70 {
            chunks.set_block_state(BlockPos::new(x, 31, z), Lava.into());
            if x.abs() < 20 { chunks.set_block_state(BlockPos::new(x, 89, z), Netherrack.into()); }
        } }
        for (x, k) in [(3, Fire), (4, CrimsonRoots), (5, OakPlanks), (6, NetherBricks)] { chunks.set_block_state(BlockPos::new(x, 90, 0), k.into()); }
        let (layer, all) = look(&chunks, me, true, &[]);
        let cell = |x: i32, z: i32| all.iter().find(|c| (c.0, c.1) == (x, z)).map(|c| (c.2.0.as_str(), c.2.1));
        assert_eq!(layer, 'n');
        for x in [3, 4] { assert_eq!(cell(x, 0), Some(("netherrack", 89)), "{x}"); }
        assert_eq!((cell(5, 0), cell(6, 0)), (Some(("", 0)), Some(("nether_bricks", 90))));
        assert_eq!((cell(64, -64), cell(65, 0)), (Some(("lava", 31)), None));
    }
}
