//! 北邊外城：照使用者看過的草圖，分成一小步一小步蓋。一步都在同一區，走路才不會太遠。
//! 座標跟 estate.rs 一樣：(0, 0) 是內城的西北角，外城在 z 0 以北。這裡只決定長什麼樣子，怎麼蓋在 build.rs。
//! 還沒放進來的：教堂、港口邊的兩座塔、港口、石橋、風車、城外的田和農舍
use crate::estate::{At, Build, RED, SLATE, Taste, door, home, log, set, slab, stone, tower};
use crate::stock::{self, Pile};
use std::{collections::BTreeMap, sync::{Arc, Mutex}};

/// 外牆的轉角，從內城的西北邊繞到東北邊。(88, -59) 到 (88, -29) 是港口，那段牆以後再蓋
const RING: [(i32, i32); 11] = [(15, 2), (15, -7), (27, -29), (31, -47), (33, -68), (32, -88), (52, -88), (88, -88), (88, -59), (88, -29), (88, 2)];
/// 大街從北城門一路彎到內城
const MAIN: [(i32, i32); 5] = [(42, -96), (42, -62), (46, -54), (50, -44), (50, -3)];
/// 其他的路，和各有多寬
const LANES: [(&[(i32, i32)], f32); 5] = [(&[(42, -70), (85, -70)], 1.3), (&[(18, -17), (66, -17)], 1.6), (&[(22, 1), (22, -17)], 1.3), (&[(18, -1), (86, -1)], 1.3), (&[(66, -32), (66, -17)], 1.3)];
/// 市集的正中間，是一座小噴水池
const SQUARE: (i32, i32) = (60, -70);
/// 北城門的中間和牆的那條線
const GATE: (i32, i32) = (42, -88);
/// 港口的水面：從哪一排開始，每一排從哪裡到東邊都是水。這塊先留著，不填
const HARBOUR: (i32, [i32; 28]) = (-58, [92, 90, 89, 88, 88, 87, 75, 73, 72, 71, 69, 67, 64, 58, 58, 58, 58, 59, 59, 60, 61, 63, 64, 65, 66, 73, 87, 95]);
/// 塔：中間、半徑、多高、屋頂、門開在哪一格和從哪邊進去
type Spot = ((i32, i32), i32, i32, &'static str, (i32, i32), &'static str);
const TOWERS: [Spot; 9] = [
    ((15, -7), 5, 13, RED, (5, 0), "west"), ((27, -29), 5, 15, SLATE, (5, 0), "west"), ((31, -47), 5, 13, RED, (5, 0), "west"),
    ((33, -68), 5, 15, SLATE, (5, 0), "west"), ((88, -88), 5, 13, RED, (-4, 3), "east"), ((88, -59), 5, 15, SLATE, (-5, 0), "east"), ((88, -29), 5, 13, RED, (-5, 0), "east"),
    // 北城門兩邊的。西邊那座的南面接著牆，門開在東南邊
    ((32, -88), 5, 15, SLATE, (3, 4), "north"), ((52, -88), 5, 15, SLATE, (0, 5), "north"),
];
/// 房子：西北角、寬和深、幾層樓、屋脊是不是東西向、屋頂、牆。
/// 屋頂斜的那一面要離隔壁三格，中間站得了人才鋪得到。草圖上靠太近的有幾棟挪了兩格或改窄
type Lot = ((i32, i32), (i32, i32), i32, bool, &'static str, &'static str);
const LOTS: [Lot; 24] = [
    ((24, -15), (7, 9), 3, false, RED, WHITE), ((32, -15), (7, 7), 2, true, RED, SANDY), ((40, -15), (7, 7), 2, true, SLATE, WHITE), ((53, -15), (7, 9), 2, false, RED, SANDY),
    ((63, -15), (5, 7), 2, false, RED, WHITE), ((32, -7), (7, 5), 2, false, RED, SANDY), ((42, -7), (5, 5), 2, false, RED, WHITE), ((63, -7), (5, 5), 1, false, SLATE, SANDY),
    ((53, -27), (9, 9), 2, false, RED, SANDY), ((35, -32), (9, 9), 2, false, RED, WHITE), ((53, -35), (7, 7), 2, false, RED, WHITE), ((35, -40), (5, 7), 2, false, RED, WHITE),
    ((43, -40), (5, 7), 3, false, RED, WHITE), ((39, -50), (7, 9), 2, false, RED, WHITE), ((36, -60), (5, 7), 2, false, RED, WHITE), ((53, -61), (7, 9), 2, false, RED, WHITE),
    ((63, -61), (5, 7), 2, false, RED, WHITE), ((69, -60), (7, 5), 2, true, RED, SANDY), ((45, -68), (7, 7), 3, true, RED, WHITE), ((71, -68), (7, 7), 2, false, RED, WHITE),
    ((79, -68), (5, 5), 1, true, RED, WHITE), ((45, -80), (5, 9), 2, false, RED, SANDY), ((63, -84), (9, 7), 2, true, RED, WHITE), ((75, -84), (7, 9), 2, false, RED, WHITE),
];
const WHITE: &str = "calcite";
const SANDY: &str = "sandstone";

/// 一步做什麼
#[derive(Clone, Copy, Debug, PartialEq)]
enum Job { /** 內城北牆開一個小門，不然要繞到城外 */ Opening, /** 從哪一排到哪一排整平 */ Level(i32, i32), Road(i32, i32), /** 第幾段外牆 */ Wall(usize), Tower(usize), /** 北城門中間的拱門 */ Arch, Market, House(usize) }
use Job::*;
/// 照這個順序，從離家近的往北蓋。要紅磚或白牆的先看材料夠不夠，不夠就先做後面的，見 next
const STEPS: [(&str, Job); 54] = [
    ("往北的小門", Opening),
    ("外城整地一", Level(-16, 2)), ("外城的路一", Road(-16, 2)), ("外城整地二", Level(-32, -16)), ("外城的路二", Road(-32, -16)),
    ("外牆一", Wall(0)), ("外牆二", Wall(1)), ("外牆九", Wall(9)), ("外塔一", Tower(0)), ("外塔二", Tower(1)),
    ("外城房子一", House(0)), ("外城房子二", House(1)), ("外城房子三", House(2)), ("外城房子四", House(3)), ("外城房子五", House(4)), ("外城房子六", House(5)), ("外城房子七", House(6)), ("外城房子八", House(7)), ("外城房子九", House(8)), ("外城房子十", House(9)),
    ("外城整地三", Level(-48, -32)), ("外城的路三", Road(-48, -32)), ("外城整地四", Level(-64, -48)), ("外城的路四", Road(-64, -48)),
    ("外牆三", Wall(2)), ("外塔三", Tower(2)),
    ("外城房子十一", House(10)), ("外城房子十二", House(11)), ("外城房子十三", House(12)), ("外城房子十四", House(13)), ("外城房子十五", House(14)), ("外城房子十六", House(15)), ("外城房子十七", House(16)), ("外城房子十八", House(17)),
    ("外城整地五", Level(-80, -64)), ("外城的路五", Road(-80, -64)), ("市集", Market), ("外城整地六", Level(-96, -80)), ("外城的路六", Road(-96, -80)),
    ("外牆四", Wall(3)), ("外塔四", Tower(3)), ("外牆五", Wall(4)), ("北城門西塔", Tower(7)), ("北城門", Arch), ("北城門東塔", Tower(8)), ("外牆七", Wall(6)), ("外塔五", Tower(4)), ("外牆八", Wall(7)),
    ("外城房子十九", House(18)), ("外城房子二十", House(19)), ("外城房子二一", House(20)), ("外城房子二二", House(21)), ("外城房子二三", House(22)), ("外城房子二四", House(23)),
];
/// 一共幾步
pub const ALL: usize = STEPS.len();
pub fn name(n: usize) -> &'static str { STEPS[n].0 }
pub fn named(s: &str) -> Option<usize> { STEPS.iter().position(|a| a.0 == s) }
/// 外城最外面的兩個角，挖土和種田都要離開這裡面
pub const CORNERS: [At; 2] = [(8, 0, -96), (95, 0, 0)];
/// 這裡可以整地嗎：在領地裡，也不是港口的水面
pub fn ground((x, z): (i32, i32)) -> bool { (-32..96).contains(&x) && (-96..96).contains(&z) && !harbour(x, z) }

fn dist((x, z): (i32, i32), a: (i32, i32), b: (i32, i32)) -> f32 {
    let (px, pz, dx, dz) = ((x - a.0) as f32, (z - a.1) as f32, (b.0 - a.0) as f32, (b.1 - a.1) as f32);
    let t = ((px * dx + pz * dz) / (dx * dx + dz * dz)).clamp(0., 1.);
    (px - dx * t).hypot(pz - dz * t)
}
fn along(p: (i32, i32), line: &[(i32, i32)]) -> f32 { line.windows(2).map(|w| dist(p, w[0], w[1])).fold(f32::MAX, f32::min) }
/// 圍在外牆裡面嗎
pub fn inside(x: i32, z: i32) -> bool {
    let mut c = false;
    for i in 0..RING.len() {
        let ((a, b), (d, e)) = (RING[i], RING[(i + RING.len() - 1) % RING.len()]);
        if (b > z) != (e > z) && ((x - a) as f32) < (d - a) as f32 * (z - b) as f32 / (e - b) as f32 { c = !c; }
    }
    c
}
pub fn harbour(x: i32, z: i32) -> bool { usize::try_from(z - HARBOUR.0).ok().and_then(|n| HARBOUR.1.get(n)).is_some_and(|&from| x >= from) }
fn street(x: i32, z: i32) -> bool {
    let p = (x, z);
    along(p, &MAIN) <= 2.3 || ((x - SQUARE.0) as f32).hypot((z - SQUARE.1) as f32) < 8.5 || LANES.iter().any(|(l, w)| along(p, l) < *w)
}
/// 她以前的石頭小屋，箱子裡還有東西。搬走以前四周不整地也不鋪路，之後教堂蓋在這裡
fn cabin(x: i32, z: i32) -> bool { (x - 69).abs() <= 4 && (z + 3).abs() <= 4 }
/// 要整平到跟內城一樣高的地方：牆裡面全部，和牆外面走得過去的一條
fn flat(x: i32, z: i32) -> bool { !harbour(x, z) && !cabin(x, z) && !(z > 2) && (inside(x, z) || along((x, z), &RING) < 4.5) }
/// 北城門的這一格在哪座塔裡，塔和拱門才不會搶同一格
fn towered(x: i32, z: i32) -> bool { TOWERS.iter().any(|&((a, c), r, ..)| ((x - a) as f32).hypot((z - c) as f32) <= r as f32 + 0.3) }
/// 城門站的地方，牆到這裡為止
fn gated(x: i32, z: i32) -> bool { (x - GATE.0).abs() <= 8 && (GATE.1 - 4..GATE.1 + 4).contains(&z) }
fn mix(x: i32, y: i32, z: i32) -> &'static str { match (x * 31 + y * 17 + z * 13).rem_euclid(23) { 3 => "andesite", 9 | 14 => "cobblestone", _ => "stone_bricks" } }
fn paving(x: i32, z: i32) -> &'static str { if (x * 7 + z * 5).rem_euclid(9) % 2 == 1 { "cobblestone" } else { "andesite" } }

/// 第 n 步要蓋的。整地的沒有東西，見 level。算一次就記著，每放一塊都會問
pub fn draw(n: usize) -> Arc<Build> {
    static KNOWN: Mutex<BTreeMap<usize, Arc<Build>>> = Mutex::new(BTreeMap::new());
    if let Some(b) = KNOWN.lock().unwrap().get(&n) { return b.clone(); }
    let mut b = sketch(&Taste::new(0, true), n);
    // 緊鄰的房子屋簷疊在一起，算前面那棟的
    if let House(h) = STEPS[n].1 { narrow(&mut b, h); }
    if matches!(STEPS[n].1, House(_)) { for k in 0..n { if matches!(STEPS[k].1, House(_)) { let old = draw(k); b.retain(|c, _| !old.contains_key(c)); } } }
    KNOWN.lock().unwrap().entry(n).or_insert(Arc::new(b)).clone()
}
fn sketch(t: &Taste, n: usize) -> Build {
    let mut b = Build::new();
    match STEPS[n].1 {
        Opening => for x in [22, 23] { for z in 1..7 { for y in 0..4 { set(&mut b, (x, y, z), "air"); } set(&mut b, (x, -1, z), "cobblestone"); } },
        Level(..) => {}
        Road(from, to) => for x in 8..96 { for z in from..to { if street(x, z) && !harbour(x, z) && !cabin(x, z) && !(z > 0) && !towered(x, z) && (inside(x, z) || z < -86 && along((x, z), &MAIN) < 2.3) && (gated(x, z) || along((x, z), &RING) > 1.9) { set(&mut b, (x, -1, z), paving(x, z)); } } },
        Wall(n) => wall(&mut b, n),
        Tower(n) => turret(&mut b, TOWERS[n]),
        Arch => arch(&mut b),
        Market => market(&mut b),
        House(n) => { let (at, size, floors, flat, roof, side) = LOTS[n]; home(t, &mut b, (at, size, floors, flat, roof)); behind_chimney(&mut b, LOTS[n]); if side != WHITE { for w in b.values_mut().filter(|w| *w == WHITE) { *w = side.into(); } } }
    }
    b
}
/// 第 n 步要整平哪幾格
pub fn level(n: usize) -> Vec<(i32, i32)> { let Level(from, to) = STEPS[n].1 else { return vec![] }; (8..96).flat_map(|x| (from..to).map(move |z| (x, z))).filter(|&(x, z)| flat(x, z)).collect() }

/// 一段外牆：外面高兩格，有城垛，裡面低的是走道。看不到的牆心用鵝卵石，石磚要先燒才做得出來
fn wall(b: &mut Build, n: usize) {
    let thick = |x: i32, z: i32| along((x, z), &RING) <= 1.9 && !towered(x, z) && !gated(x, z) && !(x >= 0 && z > 0);
    let near = |p: (i32, i32)| (0..RING.len() - 1).min_by(|&i, &j| dist(p, RING[i], RING[i + 1]).total_cmp(&dist(p, RING[j], RING[j + 1]))).unwrap();
    for x in 8..96 { for z in -96..1 {
        if !thick(x, z) || near((x, z)) != n { continue; }
        let front = !inside(x, z) && along((x, z), &RING) > 0.9;
        let core = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().all(|&(a, c)| thick(x + a, z + c));
        let top = if front { 8 } else { 6 };
        for y in -1..=top { set(b, (x, y, z), if y == top && !front { "stone_bricks" } else if core && y < 6 { "cobblestone" } else { mix(x, y, z) }); }
        if front && (x + z).rem_euclid(4) < 2 { set(b, (x, 9, z), mix(x, 9, z)); }
    } }
}
/// 山牆那一面離隔壁或外牆不到三格的話，不伸出屋簷，不然鋪不到
fn narrow(b: &mut Build, n: usize) {
    let ((x, z), (w, d), _, flat, ..) = LOTS[n];
    let (mut low, mut high) = (false, false);
    for (m, &((p, q), (e, f), ..)) in LOTS.iter().enumerate() {
        if m == n || if flat { q > z + d || q + f < z } else { p > x + w || p + e < x } { continue; }
        let (from, to, a, c) = if flat { (x, x + w, p, p + e) } else { (z, z + d, q, q + f) };
        low |= (0..3).contains(&(from - c));
        high |= (0..3).contains(&(a - to));
    }
    let tight = |ends: [(i32, i32); 2]| ends.iter().any(|&p| along(p, &RING) < 3.5);
    let (e, s) = (x + w, z + d);
    low |= tight(if flat { [(x - 1, z - 1), (x - 1, s)] } else { [(x - 1, z - 1), (e, z - 1)] });
    high |= tight(if flat { [(e, z - 1), (e, s)] } else { [(x - 1, s), (e, s)] });
    b.retain(|&(a, _, c), _| { let (at, from, to) = if flat { (a, x, x + w) } else { (c, z, z + d) }; !(low && at < from || high && at >= to) });
}
/// 煙囪後面那一階樓梯被擋住，轉不到那個方向，改成半磚
fn behind_chimney(b: &mut Build, ((x, z), (w, d), floors, flat, roof, _): Lot) {
    let (a, c) = if flat { (x + 1, z + 2) } else { (x + 2, z + 1) };
    if if flat { d } else { w } > 5 { b.insert((a, floors * 4 + 3, c), slab(&format!("{roof}_slab"))); }
}
/// 一座塔，蓋法跟內城的一樣：裡面有樓板和梯子，屋頂是空心的尖頂
fn turret(b: &mut Build, ((x, z), r, tall, roof, (dx, dz), facing): Spot) {
    stone(b, true, tall, roof, |b| {
        let (i, j) = if dz == r { (0, 1) } else { (dx.signum(), 0) };
        tower(b, (x, z), r, tall, "cobblestone", (i, j));
        // 轉角的塔兩邊都接著牆，門要開在斜的那一面。原本的門補成牆
        for h in 0..2 { set(b, (x + i * r, h, z + j * r), if h < 1 { "cobbled_deepslate" } else { "cobblestone" }); }
        door(b, (x + dx, 0, z + dz), facing);
        set(b, (x + 2, 0, z - 2), "torch ");
    });
}
/// 北城門：兩座塔中間的拱門，外面掛四面旗
fn arch(b: &mut Build) {
    let (mid, z) = (GATE.0, GATE.1);
    for x in mid - 8..=mid + 8 { for c in z - 4..z + 4 {
        if towered(x, c) { continue; }
        let d = (x - mid).abs();
        if d > 3 { set(b, (x, -1, c), "stone_bricks"); } // 中間的地板是大街
        for y in 0..12 { let hole = d <= 3 && y < 7 - (d == 3) as i32; set(b, (x, y, c), if hole { "air" } else if y == 11 || d <= 3 && y == 7 { "stone_bricks" } else { mix(x, y, c) }); }
        if (c == z - 4 || c == z + 3) && x % 2 == 0 { set(b, (x, 12, c), "stone_bricks"); }
    } }
}
/// 市集：噴水池和四個攤子
fn market(b: &mut Build) {
    let (x, z) = SQUARE;
    for a in -3..=3i32 { for c in -3..=3i32 {
        let far = (a as f32).hypot(c as f32);
        if far > 3.3 { continue; }
        if far > 2.3 { set(b, (x + a, 0, z + c), "stone_bricks"); } else { b.insert((x + a, 0, z + c), "water level=0".into()); }
    } }
    for y in 0..4 { set(b, (x, y, z), "polished_andesite"); }
    for (n, (i, j)) in [(-8, -6), (-8, 3), (5, -6), (5, 3)].into_iter().enumerate() { for a in 0..4 { for c in 0..4 {
        let (p, q) = (x + i + a, z + j + c);
        set(b, (p, 3, q), if a % 2 == 1 { "white_wool" } else if n % 2 == 1 { "red_wool" } else { "blue_wool" });
        if [0, 3].contains(&a) && [0, 3].contains(&c) { for y in 0..3 { set(b, (p, y, q), "oak_fence east=false,north=false,south=false,waterlogged=false,west=false"); } }
        else if c == 1 { if a % 2 == 1 { b.insert((p, 0, q), log("hay_block", 'y')); } else { set(b, (p, 0, q), "barrel facing=south,open=false"); } }
    } } }
}

/// 這幾種要先備好才開始那一步。塔頂和白牆後來才補的話，樓板擋住了搆不到
const AHEAD: [&str; 5] = ["bricks", "brick_stairs", "brick_slab", WHITE, SANDY];
/// 第 n 步要先備好哪些、各幾個
fn ahead(n: usize) -> Pile {
    let mut need = Pile::new();
    for w in draw(n).values() { let k = w.split(' ').next().unwrap(); if AHEAD.contains(&k) { *need.entry(k.to_string()).or_default() += 1; } }
    need
}
/// 接下來可以開始哪一步：前面的整地都開始了，而且要先備好的材料都夠。done 是已經開始的
pub fn next(done: &[usize], have: &Pile) -> Option<usize> {
    let open = (0..ALL).find(|n| !done.contains(n) && matches!(STEPS[*n].1, Level(..))).unwrap_or(ALL);
    (0..=open.min(ALL - 1)).find(|n| !done.contains(n) && stock::plan(&ahead(*n), have).lack.is_empty())
}
/// 一次先備幾步的紅磚和白牆
const EARLY: usize = 3;
/// 還沒開始的那幾步要先備好的材料，還缺哪些原料。離現在最近的幾步先算
pub fn wish(done: &[usize], have: &Pile) -> Pile {
    let mut need = Pile::new();
    for a in (0..ALL).filter(|n| !done.contains(n)).map(ahead).filter(|a| !a.is_empty()).take(EARLY) { for (k, n) in a { *need.entry(k).or_default() += n; } }
    stock::plan(&need, have).lack
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::estate;
    use std::collections::{BTreeSet, HashMap};
    /// 給我看圖用：TSV=檔名 cargo test shows_the_town
    #[test]
    fn shows_the_town() {
        let Ok(file) = std::env::var("TSV") else { return };
        let mut all = Build::new();
        for n in 0..ALL { all.extend(draw(n).iter().map(|(c, w)| (*c, w.clone()))); }
        std::fs::write(file, all.iter().filter(|a| a.1 != "air").map(|((x, y, z), w)| format!("{x}\t{y}\t{z}\t{w}\n")).collect::<String>()).unwrap();
    }
    #[test]
    fn steps_do_not_fight() {
        let mut names = BTreeSet::new();
        let (mut owner, mut sum): (HashMap<At, (usize, String)>, BTreeMap<String, i32>) = Default::default();
        for n in 0..ALL {
            assert!(names.insert(name(n)) && named(name(n)) == Some(n), "{}", name(n));
            let b = draw(n);
            assert!(!b.is_empty() || !level(n).is_empty(), "{} 是空的", name(n));
            for (c, w) in b.iter() {
                // 在自己的領地裡，也蓋得到那麼高
                assert!((8..96).contains(&c.0) && (-96..7).contains(&c.2) && (-1..=36).contains(&c.1), "{} 超出去了 {c:?}", name(n));
                assert!(!harbour(c.0, c.2) || c.1 >= 0 || c.1 == -1, "{c:?}");
                if let Some((m, old)) = owner.insert(*c, (n, w.clone())) { assert!(old == *w, "{} 和 {} 搶 {c:?}：{old}、{w}", name(m), name(n)); }
                assert!(estate::state(w).is_some(), "不認得 {w}");
                if w != "air" { *sum.entry(w.split(' ').next().unwrap().into()).or_default() += 1; }
            }
        }
        println!("一共 {} 塊 {sum:?}", sum.values().sum::<i32>());
    }
    #[test]
    fn waits_for_bricks_but_goes_on() {
        let (none, done) = (Pile::new(), (0..11).collect::<Vec<_>>());
        // 紅屋頂的塔沒有磚頭就先跳過，做後面的
        assert_eq!(STEPS[next(&[], &none).unwrap()].1, Opening);
        let n = next(&done, &none).unwrap();
        assert!(ahead(n).is_empty(), "{}", name(n));
        let wish = wish(&done, &none);
        assert!(wish.get("brick").is_some_and(|&n| n > 0), "{wish:?}");
        // 前面還沒整地，不會先去蓋後面的
        let all: Pile = AHEAD.iter().map(|k| (k.to_string(), 100_000)).collect();
        let mut did = vec![];
        while let Some(n) = next(&did, &all) { assert!(!did.contains(&n)); did.push(n); }
        assert_eq!(did, (0..ALL).collect::<Vec<_>>());
    }
}
