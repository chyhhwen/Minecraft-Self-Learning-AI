//! 自己設計莊園：房子、大田、養動物的地方、附魔區。不是一次蓋完，每完成一個任務就挑一樣來加或改。
//! 這裡只決定「長什麼樣子」和「接下來想加什麼」，不碰伺服器。設計是程式寫的規則加上喜好，不是 AI 練出來的。
//! 座標：x 往東、z 往南，y 0 是腳站的那格，-1 是地面。整塊地是 SIZE×SIZE，(0, 0) 是西北角。
use azalea::block::BlockState;
use azalea::registry::builtin::BlockKind;
use std::collections::BTreeMap;

pub const SIZE: i32 = 40;
type At = (i32, i32, i32);
/// 每個位置該是什麼方塊。寫法跟即時畫面一樣，例如「oak_log axis=y」。air 是要清空
pub type Build = BTreeMap<At, String>;

/// 可以加的東西
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part { House, Field, Path, Pen, Lamps, Porch, Upper, Chimney, Enchant, Garden, Fence, Field2 }
use Part::*;
pub const PARTS: [Part; 12] = [House, Field, Path, Pen, Lamps, Porch, Upper, Chimney, Enchant, Garden, Fence, Field2];
impl Part {
    pub fn name(self) -> &'static str {
        match self {
            House => "房子", Field => "大田", Path => "石頭路", Pen => "養動物的柵欄", Lamps => "路燈", Porch => "門廊", Upper => "二樓",
            Chimney => "煙囪", Enchant => "附魔區", Garden => "花園", Fence => "外圍籬笆", Field2 => "第二塊大田",
        }
    }
    /// 要先有哪個
    fn needs(self) -> Option<Part> {
        match self { House => None, Lamps => Some(Path), Enchant => Some(Pen), Field2 => Some(Field), _ => Some(House) }
    }
}

/// 牠的喜好，照種子決定，之後不會變。改造是加東西，不是換一個人
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Taste {
    /// 房子的寬和深，都是單數，門才會在正中間
    wide: i32, deep: i32,
    /// 牆、柱子和屋頂用什麼做。都是家附近拿得到的
    wall: &'static str, post: &'static str, roof: &'static str,
    /// 幾格一根柱子
    gap: i32,
    /// 田在東邊還是西邊，動物就在另一邊
    pub east: bool,
    flower: &'static str,
    /// 每樣東西有多想要
    fond: [u8; PARTS.len()],
}
impl Taste {
    pub fn new(seed: u32, east: bool) -> Self {
        let mut n = seed.wrapping_mul(0x9E37_79B9) ^ 0x5bd1_e995;
        let mut roll = |k: usize| { n ^= n << 13; n ^= n >> 17; n ^= n << 5; n as usize % k };
        // 牆和柱子顏色要不一樣才好看
        let (wall, post) = [("oak_planks", "birch_log"), ("birch_planks", "oak_log"), ("oak_planks", "oak_log")][roll(3)];
        Taste {
            wide: [11, 13][roll(2)], deep: [7, 9][roll(2)], wall, post,
            roof: ["cobblestone_stairs", "oak_stairs", "birch_stairs"].into_iter().filter(|r| r.split('_').next() != wall.split('_').next()).nth(roll(2)).unwrap(),
            gap: 0, east, flower: ["poppy", "dandelion", "oxeye_daisy", "cornflower"][roll(4)], fond: std::array::from_fn(|_| roll(20) as u8),
        }.fit()
    }
    fn fit(mut self) -> Self { self.gap = if (self.wide - 1) % 4 == 0 { 4 } else { 5 }; self }
    fn west(&self) -> i32 { (SIZE - self.wide) / 2 }
    fn mid(&self) -> i32 { self.west() + self.wide / 2 }
    /// 靠近田的那一半，或另一半，從哪裡開始
    fn side(&self, field: bool, w: i32) -> i32 { if field == self.east { SIZE - 2 - w } else { 2 } }
}

/// 牠現在過得怎樣，用來決定先要什麼
#[derive(Clone, Copy, Debug, Default)]
pub struct Life { pub food: i32, pub gems: i32, pub died: bool }

/// 剛完成一個任務，接下來想加什麼，和為什麼。全部都有了就是 None
pub fn wish(t: &Taste, done: &[Part], life: Life) -> Option<(Part, &'static str)> {
    let score = |p: Part| {
        let (more, why) = match p {
            House => (200, "先有個像樣的家，才談得上別的"),
            Field if life.food < 8 => (70, "吃的不夠，田要先弄大"),
            Pen if life.food < 8 => (45, "養幾隻動物，以後就不用到處找肉"),
            Lamps | Fence if life.died => (50, "上次被怪物打死，家裡要亮一點、圍起來"),
            Enchant if life.gems >= 2 => (40, "鑽石有了，想要更厲害的裝備"),
            Field => (30, "想要一大片金黃色的小麥"),
            Pen => (25, "想聽到牛叫和羊叫"),
            Path => (20, "每次出門都踩一腳草，想鋪條路"),
            Upper => (15, "東西越來越多，想要一個二樓"),
            Porch => (15, "想坐在門口看夕陽，雖然太陽都不下山"),
            Chimney => (10, "有煙囪才像有人住"),
            Lamps => (12, "晚上回家要看得到路"),
            Garden => (10, "種點花，心情會變好"),
            Fence => (8, "圍起來才知道這塊是我的"),
            Enchant => (5, "聽說附魔很厲害，先把地方準備好"),
            Field2 => (if life.food < 8 { 40 } else { 0 }, "一塊田還不夠，再來一塊"),
        };
        (more + t.fond[p as usize] as i32, why)
    };
    PARTS.into_iter().filter(|p| !done.contains(p) && p.needs().is_none_or(|n| done.contains(&n))).max_by_key(|&p| score(p).0).map(|p| (p, score(p).1))
}

/// 有這些東西的時候，整塊地該長什麼樣子。改造就是跟現在的樣子比，差哪裡就補哪裡
pub fn design(t: &Taste, done: &[Part]) -> Build {
    let has = |p| done.contains(&p);
    let mut b = Build::new();
    if has(Path) { path(t, &mut b, has(Porch), has(Field), has(Pen)); }
    if has(House) { house(t, &mut b, has(Upper), has(Chimney)); }
    if has(Porch) { porch(t, &mut b); }
    if has(Enchant) { library(t, &mut b); }
    if has(Field) { field(&mut b, t.side(true, 11), 24, t.post); }
    if has(Field2) { field(&mut b, t.side(true, 11), 9, t.post); }
    if has(Pen) { pen(t, &mut b); }
    if has(Garden) { garden(t, &mut b); }
    if has(Lamps) { lamps(t, &mut b); }
    if has(Fence) { outside(t, &mut b); }
    b
}

fn set(b: &mut Build, at: At, what: &str) { b.insert(at, what.to_string()); }
fn log(kind: &str, axis: char) -> String { format!("{kind} axis={axis}") }
fn stairs(kind: &str, facing: &str) -> String { format!("{kind} facing={facing},half=bottom,shape=straight,waterlogged=false") }
fn slab(kind: &str) -> String { format!("{kind} type=bottom,waterlogged=false") }
fn door(b: &mut Build, (x, y, z): At, facing: &str) {
    for (n, half) in ["lower", "upper"].into_iter().enumerate() { b.insert((x, y + n as i32, z), format!("oak_door facing={facing},half={half},hinge=left,open=false,powered=false")); }
}
/// 籬笆或玻璃片：看旁邊有沒有接得上的
fn joined(b: &Build, kind: &str, (x, y, z): At, full: bool) -> String {
    let hit = |a, c| b.get(&(x + a, y, z + c)).is_some_and(|s| { let k = s.split(' ').next().unwrap(); k == kind || k.ends_with("_gate") || full && (k.ends_with("_log") || k.ends_with("_planks") || k == "glass_pane") });
    format!("{kind} east={},north={},south={},waterlogged=false,west={}", hit(1, 0), hit(0, -1), hit(0, 1), hit(-1, 0))
}
/// 全部放好以後，籬笆和玻璃片才知道接哪邊
fn connect(b: &mut Build, cells: Vec<At>, kind: &str, full: bool) {
    for &c in &cells { set(b, c, kind); }
    for &c in &cells { let s = joined(b, kind, c, full); b.insert(c, s); }
}
/// 長方形的邊
fn rim(x: i32, z: i32, w: i32, d: i32) -> impl Iterator<Item = (i32, i32)> { (x..x + w).flat_map(move |a| (z..z + d).map(move |c| (a, c))).filter(move |&(a, c)| a == x || c == z || a == x + w - 1 || c == z + d - 1) }

/// 房子最北邊的 z
const NORTH: i32 = 6;
/// 一層有幾格高，不算天花板
const TALL: i32 = 4;

/// 一間 w×d 的屋子的牆：柱子、石頭牆腳、木板、窗戶，頂上一圈橫的原木
fn walls(t: &Taste, b: &mut Build, (x, y, z): At, w: i32, d: i32, foot: bool) {
    let mut panes = vec![];
    for (a, c) in rim(x, z, w, d) {
        let (long, n, most) = if c == z || c == z + d - 1 { (true, a - x, w - 1) } else { (false, c - z, d - 1) };
        let corner = (a == x || a == x + w - 1) && (c == z || c == z + d - 1);
        let post = corner || long && n % t.gap == 0 || !long && (n == most / 2 && d > 7);
        for h in 0..TALL {
            if post { b.insert((a, y + h, c), log(t.post, 'y')); }
            else if h == 0 && foot { set(b, (a, y, c), "cobblestone"); }
            else if h == 1 || h == 2 { panes.push((a, y + h, c)); }
            else { set(b, (a, y + h, c), t.wall); }
        }
        b.insert((a, y + TALL, c), if corner { log(t.post, 'y') } else { log(t.post, if long { 'x' } else { 'z' }) });
    }
    // 柱子旁邊留一格木板，窗戶才不會太大片
    let (glass, plank): (Vec<At>, Vec<At>) = panes.into_iter().partition(|&(a, _, c)| if c == z || c == z + d - 1 { let n = (a - x) % t.gap; n >= 1 && n < t.gap && (t.gap == 4 && n == 2 || t.gap == 5 && (n == 2 || n == 3)) } else { let n = c - z; n == d / 4 + 1 || n == d - 2 - d / 4 });
    for p in plank { set(b, p, t.wall); }
    connect(b, glass, "glass_pane", true);
}

fn house(t: &Taste, b: &mut Build, upper: bool, chimney: bool) {
    let (x, z, w, d) = (t.west(), NORTH, t.wide, t.deep);
    for a in x..x + w { for c in z..z + d {
        set(b, (a, -1, c), if a == x || a == x + w - 1 || c == z || c == z + d - 1 { "cobblestone" } else { t.wall });
        for h in 0..TALL { set(b, (a, h, c), "air"); }
    } }
    walls(t, b, (x, 0, z), w, d, true);
    door(b, (t.mid(), 0, z + d - 1), "north");
    set(b, (t.mid(), 2, z + d - 1), t.wall);
    let mut top = TALL;
    if upper {
        // 梯子在東北角，天花板留一個洞
        let hole = (x + w - 2, z + 1);
        for a in x + 1..x + w - 1 { for c in z + 1..z + d - 1 { if (a, c) != hole { set(b, (a, TALL, c), t.wall); } } }
        for h in 1..=TALL { for a in x + 1..x + w - 1 { for c in z + 1..z + d - 1 { set(b, (a, TALL + h, c), "air"); } } }
        walls(t, b, (x, TALL + 1, z), w, d, false);
        for h in 0..=TALL { b.insert((hole.0, h, hole.1), "ladder facing=south,waterlogged=false".into()); }
        top = TALL * 2 + 1;
        for a in [x + 2, x + w - 4] { b.insert((a, TALL + 1, z + d - 2), "torch ".into()); }
    }
    // 斜屋頂，前後各多出一格，兩邊的三角形用木板補滿
    let half = d / 2 + 1;
    for n in 0..=half { for a in x - 1..=x + w {
        let (north, south, y) = (z - 1 + n, z + d - n, top + n);
        if north == south { b.insert((a, y, north), slab(&t.roof.replace("_stairs", "_slab"))); }
        else {
            b.insert((a, y, north), stairs(t.roof, "south"));
            b.insert((a, y, south), stairs(t.roof, "north"));
            // 底下補一塊，看不到縫
            if (a == x || a == x + w - 1) && n > 0 { for c in north + 1..south { set(b, (a, y, c), t.wall); } }
            else if a > x && a < x + w - 1 && n > 0 { for c in north + 1..south { set(b, (a, y, c), "air"); } }
        }
    } }
    if d >= 9 { for a in [x, x + w - 1] { b.insert((a, top + 2, z + d / 2), "glass ".into()); } }
    // 家具靠北邊的牆
    for (n, what) in ["crafting_table ", "furnace facing=south,lit=false", "chest facing=south,type=single,waterlogged=false", "bookshelf "].into_iter().enumerate() { set(b, (x + 1 + n as i32, 0, z + 1), what); }
    for a in [x + 1, x + w - 2] { b.insert((a, 0, z + d - 2), "torch ".into()); }
    if chimney {
        // 在西邊的外牆，比屋脊高兩格
        for h in 0..top + half + 2 { for c in [z + d / 2, z + d / 2 + 1] { set(b, (x - 1, h, c), if h % 5 == 3 { "mossy_cobblestone" } else { "cobblestone" }); } }
        for c in [z + d / 2, z + d / 2 + 1] { b.insert((x - 1, top + half + 2, c), slab("cobblestone_slab")); }
    }
}
fn porch(t: &Taste, b: &mut Build) {
    let z = NORTH + t.deep;
    for a in t.mid() - 3..=t.mid() + 3 {
        for c in z..z + 3 { set(b, (a, -1, c), t.wall); }
        for c in z..z + 3 { if c > z { b.insert((a, 3, c), slab(&t.roof.replace("_stairs", "_slab"))); } }
    }
    for a in [t.mid() - 3, t.mid() + 3] { for h in 0..3 { b.insert((a, h, z + 2), log(t.post, 'y')); } }
    let rail: Vec<At> = (t.mid() - 2..=t.mid() + 2).filter(|a| (a - t.mid()).abs() > 1).map(|a| (a, 0, z + 2)).chain([t.mid() - 3, t.mid() + 3].map(|a| (a, 0, z + 1))).collect();
    connect(b, rail, "oak_fence", true);
}
/// 附魔區：跟房子接在一起的平頂小屋。附魔台在中間，隔一格放 15 個書櫃
fn library(t: &Taste, b: &mut Build) {
    let (w, x, z) = (9, if t.east { t.west() - 9 } else { t.west() + t.wide }, NORTH);
    let x = if t.east { x - 1 } else { x + 1 }; // 留一格給煙囪和屋簷
    for a in x..x + w { for c in z..z + w {
        set(b, (a, -1, c), if (a + c) % 2 == 0 { "polished_andesite" } else { "stone_bricks" });
        for h in 0..TALL { set(b, (a, h, c), "air"); }
        set(b, (a, TALL, c), t.wall);
    } }
    walls(t, b, (x, 0, z), w, w, true);
    let (mx, mz) = (x + w / 2, z + w / 2);
    door(b, (mx, 0, z + w - 1), "north");
    set(b, (mx, 2, z + w - 1), t.wall);
    set(b, (mx, 0, mz), "enchanting_table");
    // 5×5 的一圈，南邊中間留門，剛好 15 個
    for (a, c) in rim(mx - 2, mz - 2, 5, 5) { if (a, c) != (mx, mz + 2) { set(b, (a, 0, c), "bookshelf"); } }
    for (a, c) in [(x + 1, z + 1), (x + w - 2, z + 1), (x + 1, z + w - 2), (x + w - 2, z + w - 2)] { b.insert((a, 0, c), "torch ".into()); }
    let rail = rim(x, z, w, w).map(|(a, c)| (a, TALL + 1, c)).collect();
    connect(b, rail, "oak_fence", false);
    for (a, c) in [(x, z), (x + w - 1, z), (x, z + w - 1), (x + w - 1, z + w - 1)] { b.insert((a, TALL + 2, c), "torch ".into()); }
}
/// 11×11 的田：外圈原木，中間一格水，剛好澆得到裡面 9×9 全部，可以種 80 株
fn field(b: &mut Build, x: i32, z: i32, post: &str) {
    for (a, c) in rim(x, z, 11, 11) { b.insert((a, -1, c), log(post, if c == z || c == z + 10 { 'x' } else { 'z' })); }
    for a in x + 1..x + 10 { for c in z + 1..z + 10 {
        if (a, c) == (x + 5, z + 5) { b.insert((a, -1, c), "water level=0".into()); b.insert((a, 0, c), slab("oak_slab").replace("bottom", "top")); continue; }
        b.insert((a, -1, c), "farmland moisture=7".into());
        b.insert((a, 0, c), "wheat age=7".into());
    } }
}
/// 養動物的地方：一圈籬笆，中間隔開，牛和羊分兩邊，都有門
fn pen(t: &Taste, b: &mut Build) {
    let (w, d) = (13, 9);
    let (x, z) = (t.side(false, w), 26);
    let mid = x + w / 2;
    let gates = [(mid - 3, z), (mid + 3, z)];
    for (a, c) in gates { b.insert((a, 0, c), "oak_fence_gate facing=north,in_wall=false,open=false,powered=false".into()); }
    let cells = rim(x, z, w, d).chain((z + 1..z + d - 1).map(|c| (mid, c))).filter(|c| !gates.contains(c)).map(|(a, c)| (a, 0, c)).collect();
    connect(b, cells, "oak_fence", false);
    for a in [x, mid, x + w - 1] { for c in [z, z + d - 1] { b.insert((a, 0, c), log(t.post, 'y')); b.insert((a, 1, c), "torch ".into()); } }
    for a in [x + 1, x + w - 2] { b.insert((a, 0, z + d - 2), "hay_block axis=y".into()); }
}
/// 從門口往南的路，再分到田和動物那邊
fn path(t: &Taste, b: &mut Build, porch: bool, field: bool, pen: bool) {
    let from = NORTH + t.deep + if porch { 3 } else { 0 };
    let stone = |a: i32, c: i32| if (a * 7 + c * 5) % 4 == 0 { "mossy_cobblestone" } else { "cobblestone" };
    for c in from..SIZE - 1 { for a in t.mid() - 1..=t.mid() + 1 { set(b, (a, -1, c), stone(a, c)); } }
    for (there, far) in [(field, true), (pen, false)] {
        if !there { continue; }
        let (to, z) = (if far { t.side(true, 11) + 5 } else { t.side(false, 13) + 6 }, 22);
        for a in to.min(t.mid())..=to.max(t.mid()) { for c in [z, z + 1] { set(b, (a, -1, c), stone(a, c)); } }
        if !far { for a in [to - 3, to + 3] { for c in z..26 { set(b, (a, -1, c), stone(a, c)); } } }
        if !far { for a in to - 3..=to + 3 { for c in [z, z + 1] { set(b, (a, -1, c), stone(a, c)); } } }
    }
}
fn lamps(t: &Taste, b: &mut Build) {
    let from = NORTH + t.deep + 4;
    for c in (from..SIZE - 2).step_by(7) { for a in [t.mid() - 2, t.mid() + 2] {
        if b.contains_key(&(a, -1, c)) { continue; } // 路口不擋路
        for h in 0..2 { b.insert((a, h, c), "oak_fence east=false,north=false,south=false,waterlogged=false,west=false".into()); }
        b.insert((a, 2, c), "torch ".into());
    } }
}
/// 房子前面兩邊的花圃，花和樹叢間隔著種
fn garden(t: &Taste, b: &mut Build) {
    let z = NORTH + t.deep;
    for a in t.west()..t.west() + t.wide {
        if (a - t.mid()).abs() <= 4 { continue; }
        b.insert((a, 0, z), if a % 2 == 0 { "oak_leaves distance=1,persistent=true,waterlogged=false".into() } else { format!("{} ", t.flower) });
        b.insert((a, 0, z + 1), if a % 2 == 0 { format!("{} ", t.flower) } else { "short_grass ".into() });
    }
}
fn outside(t: &Taste, b: &mut Build) {
    let gates: Vec<At> = (t.mid() - 1..=t.mid() + 1).map(|a| (a, 0, SIZE - 1)).collect();
    for &g in &gates { b.insert(g, "oak_fence_gate facing=north,in_wall=false,open=false,powered=false".into()); }
    let cells = rim(0, 0, SIZE, SIZE).map(|(a, c)| (a, 0, c)).filter(|c| !gates.contains(c)).collect();
    connect(b, cells, "oak_fence", false);
    for (a, c) in rim(0, 0, SIZE, SIZE) { if a % 13 == 0 && c % 13 == 0 { b.insert((a, 0, c), log(t.post, 'y')); b.insert((a, 1, c), "torch ".into()); } }
}

/// 「oak_log axis=y」這種寫法是哪個方塊
pub fn state(what: &str) -> Option<BlockState> {
    let (kind, want) = what.split_once(' ').unwrap_or((what, ""));
    let kind: BlockKind = kind.parse().ok()?;
    if want.is_empty() { return Some(kind.into()); }
    (0..=BlockState::MAX_ID).filter_map(|i| BlockState::try_from(i).ok()).find(|&s| BlockKind::from(s) == kind && {
        let has = s.to_trait().property_map();
        let mut all: Vec<String> = has.iter().map(|(k, v)| format!("{k}={v}")).collect();
        all.sort();
        all.join(",") == want
    })
}
/// 蓋這些要準備什麼、各幾個。水、農地和種的東西不算
pub fn cost(b: &Build) -> BTreeMap<String, i32> {
    let mut n = BTreeMap::new();
    for s in b.values() {
        let k = s.split(' ').next().unwrap();
        if ["air", "water", "farmland", "wheat", "short_grass"].contains(&k) || s.contains("half=upper") { continue; }
        *n.entry(k.to_string()).or_insert(0) += 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(t: &Taste, life: Life) -> Vec<Part> {
        let mut done = vec![];
        while let Some((p, _)) = wish(t, &done, life) { done.push(p); }
        done
    }

    /// 不管喜好是什麼，每一步都在自己的地裡，而且都是真的有的方塊
    #[test]
    fn every_design_is_real_and_inside() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..60 { for east in [true, false] {
            let t = Taste::new(seed, east);
            let done = all(&t, Life::default());
            assert_eq!(done.len(), PARTS.len());
            for n in 1..=done.len() { for (at, s) in design(&t, &done[..n]) {
                assert!((0..SIZE).contains(&at.0) && (0..SIZE).contains(&at.2), "{t:?} 的 {s} 蓋到外面 {at:?}");
                seen.insert(s);
            } }
        } }
        for s in &seen { assert!(state(s).is_some(), "沒有這種方塊：{s}"); }
    }
    /// 各區不能疊在一起：蓋新的不能把舊的吃掉
    #[test]
    fn parts_do_not_overlap() {
        for seed in 0..60 { for east in [true, false] {
            let t = Taste::new(seed, east);
            let big = [vec![House, Upper, Chimney, Porch], vec![Enchant], vec![Field], vec![Field2], vec![Pen], vec![Garden], vec![Fence]].map(|p| design(&t, &p));
            for i in 0..big.len() { for j in 0..i { if let Some(at) = big[i].keys().find(|k| big[j].contains_key(k)) { panic!("{t:?} 第 {i} 和第 {j} 區疊在 {at:?}"); } } }
        } }
    }
    /// 附魔台旁邊剛好 15 個書櫃，中間是空的才有用
    #[test]
    fn enchanting_works() {
        for seed in 0..10 {
            let b = design(&Taste::new(seed, true), &[Enchant]);
            assert_eq!(cost(&b)["bookshelf"], 15);
            let (x, _, z) = *b.iter().find(|(_, s)| *s == "enchanting_table").unwrap().0;
            for a in -1..=1 { for c in -1..=1 { for h in 0..2 { if (a, c, h) != (0, 0, 0) { assert_eq!(b[&(x + a, h, z + c)], "air"); } } } }
        }
    }
    /// 餓的時候先要田，被打死過先要燈，有鑽石才急著要附魔區
    #[test]
    fn wants_what_it_needs() {
        for seed in 0..40 {
            let t = Taste::new(seed, true);
            assert_eq!(wish(&t, &[], Life::default()).unwrap().0, House);
            assert_eq!(wish(&t, &[House], Life::default()).unwrap().0, Field, "沒東西吃");
            assert!([Lamps, Fence].contains(&wish(&t, &[House, Path], Life { food: 20, died: true, ..Default::default() }).unwrap().0));
        }
        let orders: std::collections::BTreeSet<_> = (0..40).map(|s| all(&Taste::new(s, true), Life { food: 20, ..Default::default() })).collect();
        assert!(orders.len() > 10, "每個人的順序應該不一樣，只有 {} 種", orders.len());
    }
    /// 給我看圖用：SHOW=資料夾 cargo test draws，會寫出每一步的樣子
    #[test]
    fn draws() {
        let Ok(dir) = std::env::var("SHOW") else { return };
        for seed in 0..6 {
            let t = Taste::new(seed, true);
            let done = all(&t, Life { food: 4, gems: 4, died: true });
            let steps: Vec<_> = (1..=done.len()).map(|n| { let b = design(&t, &done[..n]); serde_json::json!({ "part": done[n - 1].name(), "cost": cost(&b), "blocks": b.iter().map(|(p, s)| (p.0, p.1, p.2, s)).collect::<Vec<_>>() }) }).collect();
            println!("{seed} {t:?} {done:?}");
            std::fs::write(format!("{dir}/plan{seed}.json"), serde_json::to_string(&steps).unwrap()).unwrap();
        }
    }
}
