//! 自己設計帝國：從一間房子開始，莊園 → 城鎮 → 城堡 → 帝國。不是一次蓋完，每完成一個任務就挑一樣來加或改。
//! 這裡只決定「長什麼樣子」和「接下來想加什麼」，不碰伺服器。設計是程式寫的規則加上喜好，不是 AI 練出來的。
//! 座標：x 往東、z 往南，y 0 是腳站的那格，-1 是地面。整塊地是 LAND×LAND，(0, 0) 是西北角。
//! 莊園是中間 SIZE×SIZE 的一塊，寫莊園的函式用自己的座標，最後再移到 CORE
use azalea::block::BlockState;
use azalea::registry::builtin::BlockKind;
use std::collections::BTreeMap;

pub const SIZE: i32 = 40;
pub const LAND: i32 = 96;
/// 莊園的西北角在整塊地的哪裡
pub const CORE: (i32, i32) = (29, 26);
/// 正中間那條線，大道、城門、宮殿都對著它
const AXIS: i32 = 48;
pub type At = (i32, i32, i32);
/// 每個位置該是什麼方塊。寫法跟即時畫面一樣，例如「oak_log axis=y」。air 是要清空
pub type Build = BTreeMap<At, String>;

/// 可以加的東西
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part { House, Field, Path, Pen, Lamps, Porch, Upper, Chimney, Enchant, Garden, Fence, Field2,
    Avenue, Plaza, Huts, Market, Smithy, Granary, Farms,
    WallNorth, WallEast, WallSouth, WallWest, Towers, Gate, Yard,
    Palace, Spires, Mage, Park, Statue, Flags,
    /// 這兩個放在最後面，前面的喜好才不會變
    Portal, Shelves }
use Part::*;
pub const PARTS: [Part; 34] = [House, Field, Path, Pen, Lamps, Porch, Upper, Chimney, Enchant, Garden, Fence, Field2,
    Avenue, Plaza, Huts, Market, Smithy, Granary, Farms, WallNorth, WallEast, WallSouth, WallWest, Towers, Gate, Yard,
    Palace, Spires, Mage, Park, Statue, Flags, Portal, Shelves];
/// 莊園裡的每一樣
pub fn manor() -> Vec<Part> { PARTS.into_iter().filter(|p| p.era() == 0).collect() }
/// 四個時代。一個時代的東西都有了，才進到下一個
pub const ERAS: [&str; 4] = ["莊園", "城鎮", "城堡", "帝國"];
impl Part {
    pub fn named(name: &str) -> Option<Part> { PARTS.into_iter().find(|p| p.name() == name) }
    pub fn name(self) -> &'static str {
        match self {
            House => "房子", Field => "大田", Path => "石頭路", Pen => "養動物的柵欄", Lamps => "路燈", Porch => "門廊", Upper => "二樓",
            Chimney => "煙囪", Enchant => "附魔區", Garden => "花園", Fence => "外圍籬笆", Field2 => "第二塊大田",
            Avenue => "大道", Plaza => "噴水池廣場", Huts => "五間小屋", Market => "市場", Smithy => "鐵匠鋪", Granary => "大倉庫", Farms => "三塊大農場",
            WallNorth => "北城牆", WallEast => "東城牆", WallSouth => "南城牆", WallWest => "西城牆", Towers => "四座角樓", Gate => "城門", Yard => "練武場",
            Palace => "宮殿", Spires => "宮殿尖塔", Mage => "法師塔", Park => "皇家花園", Statue => "雕像", Flags => "國旗", Portal => "地獄傳送門", Shelves => "更多箱子",
        }
    }
    pub fn era(self) -> usize { match self as usize { _ if self == Portal || self == Shelves => 0, 0..=11 => 0, 12..=18 => 1, 19..=25 => 2, _ => 3 } }
    /// 要先有哪個
    fn needs(self) -> &'static [Part] {
        match self { House => &[], Lamps => &[Path], Enchant => &[Pen, Chimney], Field2 => &[Field], Porch => &[Upper], Spires | Flags => &[Palace], Statue => &[Plaza], _ => &[House] }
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

impl Taste {
    /// 城裡的東西靠哪邊。x 是大農場那邊的寫法，農場跟莊園的田放在不同邊
    fn at(&self, x: i32, w: i32) -> i32 { if self.east { x } else { LAND - x - w } }
    /// 國旗的顏色，跟喜歡的花一樣
    fn color(&self) -> &'static str { match self.flower { "poppy" => "red_wool", "dandelion" => "yellow_wool", "cornflower" => "blue_wool", _ => "pink_wool" } }
}

/// 牠現在過得怎樣，用來決定先要什麼
#[derive(Clone, Copy, Debug, Default)]
pub struct Life { pub food: i32, pub gems: i32, pub died: bool }

/// 剛完成一個任務，接下來想加什麼，和為什麼。全部都有了就是 None
pub fn wish(t: &Taste, done: &[Part], life: Life) -> Option<(Part, &'static str)> { wish_from(t, done, life, |_| true) }
/// 只從 ok 的裡面挑
pub fn wish_from(t: &Taste, done: &[Part], life: Life, ok: impl Fn(Part) -> bool) -> Option<(Part, &'static str)> {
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
            Avenue => (30, "要有一條大路，才像個城"),
            Farms if life.food < 8 => (50, "想要吃不完的麵包"),
            Farms => (12, "想要一望無際的麥田"),
            Plaza => (15, "想在噴水池旁邊發呆"),
            Huts => (12, "蓋幾間小屋，朋友來了有地方住"),
            Market => (8, "以後要在這裡賣石頭"),
            Smithy => (12, "打鐵要有專門的地方"),
            Granary => (12, "箱子都塞滿了"),
            WallNorth | WallEast | WallSouth | WallWest => (if life.died { 30 } else { 15 }, "精英怪別想進來"),
            Towers => (15, "站高一點，怪物來了先看到"),
            Gate => (15, "帝國要有氣派的大門"),
            Yard => (8, "練好功夫，不怕精英怪"),
            Palace => (40, "我要當國王"),
            Mage => (20, "法師怎麼可以沒有法師塔"),
            Spires => (10, "塔要尖尖的才好看"),
            Park => (8, "散步的地方，要有樹"),
            Statue => (5, "立一個我自己"),
            Flags => (5, "插上我的旗子"),
            Portal => (35, "黑曜石夠了，想去看看地獄長什麼樣子"),
            Shelves => (28, "箱子快滿了，往上再疊兩層"),
        };
        (more + t.fond[p as usize] as i32, why)
    };
    let era = PARTS.iter().filter(|p| !done.contains(p)).map(|p| p.era()).min()?;
    PARTS.into_iter().filter(|p| !done.contains(p) && p.era() == era && p.needs().iter().all(|n| done.contains(n)) && ok(*p)).max_by_key(|&p| score(p).0).map(|p| (p, score(p).1))
}

/// 四座角樓的中間，照繞城牆的順序
pub const CORNERS: [(i32, i32); 4] = [(6, 6), (89, 6), (89, 89), (6, 89)];
/// 外觀換到哪一步：0 原本的深色石牆，1 城牆、角樓和以後的城堡用淺色石磚，2 整個中世紀小鎮，房子和紅屋頂也換。
/// 使用者 2027-01-01 看過預覽圖，同意先換 1。改成 2 要先問，紅磚要買
pub const LOOK: u8 = 1;
/// 有這些東西的時候，整塊地該長什麼樣子。改造就是跟現在的樣子比，差哪裡就補哪裡
pub fn design(t: &Taste, done: &[Part]) -> Build { plan(t, done, LOOK) }
/// look 是外觀換到哪一步，見 LOOK
pub fn plan(t: &Taste, done: &[Part], look: u8) -> Build {
    let (light, town) = (look >= 1, look >= 2);
    let has = |p| done.contains(&p);
    let mut b = Build::new();
    if has(Path) { path(t, &mut b, has(Porch), has(Field), has(Pen)); }
    if has(House) { house(t, &mut b, has(Upper), has(Chimney)); }
    if has(Shelves) { for p in shelves(t).into_iter().skip(6) { set(&mut b, p, CASE); } }
    if has(Porch) { porch(t, &mut b); }
    if has(Enchant) { library(t, &mut b); }
    if has(Field) { field(&mut b, t.side(true, 11), 24, t.post); }
    if has(Field2) { field(&mut b, t.side(true, 11), 9, t.post); }
    if has(Pen) { pen(t, &mut b); }
    if has(Garden) { garden(t, &mut b); }
    if has(Lamps) { lamps(t, &mut b); }
    if has(Fence) { outside(t, &mut b); }
    if has(Portal) { portal(t, &mut b); }
    let mut b: Build = b.into_iter().map(|((x, y, z), s)| ((x + CORE.0, y, z + CORE.1), s)).collect();
    let b = &mut b;
    if has(Avenue) { avenue(b); }
    if has(Plaza) { plaza(b, has(Statue)); }
    if has(Huts) && town { for &h in &HOMES { home(t, b, h); } }
    if has(Huts) && !town { for (n, (x, z)) in [(11, 69), (21, 69), (31, 69), (21, 79), (31, 79)].into_iter().enumerate() { hut(t, b, (t.at(x, 7), z), (7, 7), n); } }
    if has(Granary) { shop(t, b, (t.at(11, 11), 55), (11, 9), town.then_some(RED)); for n in 0..4 { for h in 0..2 { set(b, (t.at(11, 11) + 2 + n * 2, h, 56), CASE); } } }
    if has(Farms) { for z in [13, 27, 41] { field(b, t.at(11, 11), z, t.post); } }
    if has(Smithy) { smithy(t, b, town); }
    if has(Market) { market(t, b); }
    if has(Yard) { yard(t, b); }
    for (p, side) in [(WallNorth, 0), (WallEast, 1), (WallSouth, 2), (WallWest, 3)] { if has(p) { stone(b, light, 99, SLATE, |b| wall(b, side)); } }
    // 紅的和灰的塔對角放，從哪邊看都有兩種
    if has(Towers) { for (x, z) in CORNERS { stone(b, light, 13, if !town || (x < AXIS) == (z < AXIS) { SLATE } else { RED }, |b| tower(b, (x, z), 4, 13, "cobblestone", if z < AXIS { (0, 1) } else { ((AXIS - x).signum(), 0) })); } }
    if has(Gate) { stone(b, light, 99, SLATE, gate); }
    if has(Palace) { stone(b, light, 14, SLATE, |b| palace(t, b)); }
    // 尖塔站在宮殿外面。嵌在四個角的話，要拆進蓋好的宮殿裡，裡面隔著樓板搆不到
    if has(Spires) { for x in [26, 70] { for z in [10, 20] { stone(b, light, 19, SLATE, |b| tower(b, (x, z), 3, 19, "deepslate_bricks", (0, 1))); } } }
    if has(Mage) { stone(b, light, 25, SLATE, |b| mage(t, b)); }
    if has(Park) { park(t, b); }
    if has(Flags) { flags(t, b, done); }
    std::mem::take(b)
}

pub fn set(b: &mut Build, at: At, what: &str) { b.insert(at, what.to_string()); }
pub fn log(kind: &str, axis: char) -> String { format!("{kind} axis={axis}") }
fn stairs(kind: &str, facing: &str) -> String { format!("{kind} facing={facing},half=bottom,shape=straight,waterlogged=false") }
pub fn slab(kind: &str) -> String { format!("{kind} type=bottom,waterlogged=false") }
pub fn door(b: &mut Build, (x, y, z): At, facing: &str) {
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
pub fn rim(x: i32, z: i32, w: i32, d: i32) -> impl Iterator<Item = (i32, i32)> { (x..x + w).flat_map(move |a| (z..z + d).map(move |c| (a, c))).filter(move |&(a, c)| a == x || c == z || a == x + w - 1 || c == z + d - 1) }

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

/// 屋裡六個分類箱的位置，從西到東
pub fn boxes(t: &Taste) -> Vec<At> { (3..9).map(|n| (t.west() + n, 0, NORTH + 1)).collect() }

/// 疊幾層，全部用箱子。木桶是實心的，壓在箱子上面，底下那個就打不開，所以最高那格也空著
pub const LAYERS: i32 = 3;
/// 連上面幾層一起，從下往上，一層六個。
/// 後面再接分類箱和梯子中間空著的那幾排，寬的房子有兩排
pub fn shelves(t: &Taste) -> Vec<At> {
    let more = (9..t.wide - 2).map(|n| (t.west() + n, 0, NORTH + 1));
    (0..LAYERS).flat_map(|h| boxes(t).into_iter().map(move |(x, _, z)| (x, h, z))).chain((0..LAYERS).flat_map(move |h| more.clone().map(move |(x, _, z)| (x, h, z)))).collect()
}
/// 分類箱。並排會合成一個大箱子，所以要蹲著放
pub const CASE: &str = "chest facing=south,type=single,waterlogged=false";

/// 房子的大門，和 p 是不是在屋裡（二樓也算）
pub fn entry(t: &Taste) -> At { (t.mid() + CORE.0, 0, NORTH + t.deep - 1 + CORE.1) }
pub fn indoors(t: &Taste, (x, y, z): At) -> bool { let (x, z) = (x - CORE.0 - t.west(), z - CORE.1 - NORTH); y >= 0 && y < TALL * 2 + 1 && x > 0 && x < t.wide - 1 && z > 0 && z < t.deep - 1 }

fn house(t: &Taste, b: &mut Build, upper: bool, chimney: bool) {
    let (x, z, w, d) = (t.west(), NORTH, t.wide, t.deep);
    for a in x..x + w { for c in z..z + d {
        set(b, (a, -1, c), if a == x || a == x + w - 1 || c == z || c == z + d - 1 { "cobblestone" } else { t.wall });
        for h in 0..=TALL { set(b, (a, h, c), "air"); }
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
        // 放在梯子口旁邊，站在梯子上就插得到
        b.insert((x + w - 4, TALL + 1, z + 1), "torch ".into());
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
    for (n, what) in ["crafting_table ", "furnace facing=south,lit=false"].into_iter().enumerate() { set(b, (x + 1 + n as i32, 0, z + 1), what); }
    for p in boxes(t) { set(b, p, CASE); }
    for a in [x + 1, x + w - 2] { b.insert((a, 0, z + d - 2), "torch ".into()); }
    if chimney {
        // 在西邊的外牆，比屋脊高兩格
        for h in 0..top + half + 2 { for c in [z + d / 2, z + d / 2 + 1] { set(b, (x - 1, h, c), if h % 5 == 3 { "andesite" } else { "cobblestone" }); } }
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
        set(b, (a, -1, c), if (a + c) % 2 == 0 { "polished_deepslate" } else { "deepslate_bricks" });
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
    // 門進來左邊放釀造台，站在門口就用得到
    b.insert((mx - 2, 0, z + w - 2), "brewing_stand ".into());
    let rail = rim(x, z, w, w).map(|(a, c)| (a, TALL + 1, c)).collect();
    connect(b, rail, "oak_fence", false);
    for (a, c) in [(x, z), (x + w - 1, z), (x, z + w - 1), (x + w - 1, z + w - 1)] { b.insert((a, TALL + 2, c), "torch ".into()); }
}
/// 11×11 的田：外圈原木，中間一格水，剛好澆得到裡面 9×9 全部。
/// 水以外的 80 格全部種滿，走道和腳下的也是。種法在 farm.rs
fn field(b: &mut Build, x: i32, z: i32, post: &str) {
    for (a, c) in rim(x, z, 11, 11) { b.insert((a, -1, c), log(post, if c == z || c == z + 10 { 'x' } else { 'z' })); }
    for a in x + 1..x + 10 { for c in z + 1..z + 10 {
        if (a, c) == (x + 5, z + 5) { b.insert((a, -1, c), "water level=0".into()); continue; }
        b.insert((a, -1, c), "farmland moisture=7".into());
        b.insert((a, 0, c), "wheat age=7".into());
    } }
}
/// 養動物的地方：一圈籬笆，中間隔開，牛和羊分兩邊，都有門
/// 柱子要兩格高。真的發生過：只有一格，雞從轉角的柱子上面翻出去
fn pen(t: &Taste, b: &mut Build) {
    let (w, d) = (13, 9);
    let (x, z) = (t.side(false, w), 26);
    let mid = x + w / 2;
    let gates = [(mid - 3, z), (mid + 3, z)];
    // 門要站在柵欄外面放，不然放完人就關在裡面
    for (a, c) in gates { b.insert((a, 0, c), "oak_fence_gate facing=south,in_wall=false,open=false,powered=false".into()); }
    let cells = rim(x, z, w, d).chain((z + 1..z + d - 1).map(|c| (mid, c))).filter(|c| !gates.contains(c)).map(|(a, c)| (a, 0, c)).collect();
    connect(b, cells, "oak_fence", false);
    for a in [x, mid, x + w - 1] { for c in [z, z + d - 1] { for h in 0..2 { b.insert((a, h, c), log(t.post, 'y')); } b.insert((a, 2, c), "torch ".into()); } }
    // 乾草放在柵欄外面，放裡面動物會踩著跳出去
    for a in [x + 1, x + w - 2] { b.insert((a, 0, z + d), "hay_block axis=y".into()); }
}
/// 傳送門的框：黑曜石 10 個，上面兩個角用鵝卵石墊著才放得上去。中間不寫，點著以後才不會被當成多出來的東西拆掉
fn portal(t: &Taste, b: &mut Build) {
    let (x, z) = (if t.east { 22 } else { SIZE - 26 }, 36);
    for a in 1..3 { for y in [-1, 3] { set(b, (x + a, y, z), "obsidian"); } }
    for a in [0, 3] { for y in 0..3 { set(b, (x + a, y, z), "obsidian"); } set(b, (x + a, 3, z), "cobblestone"); }
}
/// 從門口往南的路，再分到田和動物那邊
fn path(t: &Taste, b: &mut Build, porch: bool, field: bool, pen: bool) {
    let from = NORTH + t.deep + if porch { 3 } else { 0 };
    let stone = |a: i32, c: i32| if (a * 7 + c * 5) % 4 == 0 { "andesite" } else { "cobblestone" };
    for c in from..SIZE - 1 { for a in t.mid() - 1..=t.mid() + 1 { set(b, (a, -1, c), stone(a, c)); } }
    // 到田的路走到田邊的正中間，從走道就能進去
    if field { let x = t.side(true, 11); for a in (x + 11).min(t.mid())..=(x - 1).max(t.mid()) { for c in [28, 29] { set(b, (a, -1, c), stone(a, c)); } } }
    if pen {
        let (to, z) = (t.side(false, 13) + 6, 22);
        for a in to.min(t.mid())..=to.max(t.mid()) { for c in [z, z + 1] { set(b, (a, -1, c), stone(a, c)); } }
        for a in [to - 3, to + 3] { for c in z..26 { set(b, (a, -1, c), stone(a, c)); } }
        for a in to - 3..=to + 3 { for c in [z, z + 1] { set(b, (a, -1, c), stone(a, c)); } }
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
    for &g in &gates { b.insert(g, "oak_fence_gate facing=south,in_wall=false,open=false,powered=false".into()); }
    let cells = rim(0, 0, SIZE, SIZE).map(|(a, c)| (a, 0, c)).filter(|c| !gates.contains(c)).collect();
    connect(b, cells, "oak_fence", false);
    for (a, c) in rim(0, 0, SIZE, SIZE) { if a % 13 == 0 && c % 13 == 0 { b.insert((a, 0, c), log(t.post, 'y')); b.insert((a, 1, c), "torch ".into()); } }
}

/// 跟著真的地形圍的籬笆。ground 是那一格的地面和水面各有多高（最上面那塊的 y），還沒載入就是 None。
/// 旁邊的地比較高的話就疊高，不然怪物從高的那邊一步就跨過來。四邊都有門，開在裡外一樣高的平地，南邊的門對著路
pub fn rails(t: &Taste, ground: impl Fn(i32, i32) -> Option<(i32, i32)>) -> Option<Build> {
    let (w, n) = (CORE, SIZE - 1);
    let ground = |a: i32, c: i32| ground(a + w.0, c + w.1);
    let around = |a: i32, c: i32| (-1..=1).flat_map(move |i| (-1..=1).map(move |j| (a + i, c + j)));
    let flat = |a: i32, c: i32| { let me = ground(a, c)?; Some(me.0 == me.1 && around(a, c).map(|(i, j)| ground(i, j)).collect::<Option<Vec<_>>>()?.iter().all(|&g| g == me)) };
    let mut gates: Vec<(i32, i32)> = vec![];
    let road: Vec<_> = (t.mid() - 1..=t.mid() + 1).map(|a| (a, n)).collect();
    for side in 0..4 {
        if side == 0 && road.iter().map(|&(a, c)| flat(a, c)).collect::<Option<Vec<_>>>()?.iter().all(|&f| f) { gates.extend(&road); continue; }
        // 離中間近的先。兩頭的角落附近不開
        let mut all: Vec<i32> = (3..=n - 3).collect();
        all.sort_by_key(|&k| (k - if side < 2 { t.mid() } else { SIZE / 2 }).abs());
        for k in all { let p = [(k, n), (k, 0), (0, k), (n, k)][side]; if flat(p.0, p.1)? { gates.push(p); break; } }
    }
    let mut b = Build::new();
    let mut cells = vec![];
    for (a, c) in rim(0, 0, SIZE, SIZE) {
        let low = ground(a, c)?.0 + 1;
        if gates.contains(&(a, c)) { b.insert((a, low, c), format!("oak_fence_gate facing={},in_wall=false,open=false,powered=false", outward(a, c))); continue; }
        let top = around(a, c).map(|(i, j)| ground(i, j).map(|g| g.0.max(g.1) + 1)).collect::<Option<Vec<_>>>()?.into_iter().max()?.clamp(low, low + 4);
        let post = a % 13 == 0 && c % 13 == 0;
        // 原木只有一格高，跳得過去，要比柵欄多疊一格
        let top = if post { top + 1 } else { top };
        for y in low..=top { if post { b.insert((a, y, c), log(t.post, 'y')); } else { cells.push((a, y, c)); } }
        if post { b.insert((a, top + 1, c), "torch ".into()); }
    }
    connect(&mut b, cells, "oak_fence", false);
    Some(b.into_iter().map(|((x, y, z), s)| ((x + w.0, y, z + w.1), s)).collect())
}
/// 籬笆門朝外：站在莊園裡面放，並排的才會開向同一邊
fn outward(a: i32, c: i32) -> &'static str { if c == 0 { "north" } else if c == SIZE - 1 { "south" } else if a == 0 { "west" } else { "east" } }
/// 圍在籬笆裡面嗎
pub fn enclosed((x, _, z): At) -> bool { (1..SIZE - 1).contains(&(x - CORE.0)) && (1..SIZE - 1).contains(&(z - CORE.1)) }

/// 斜屋頂：屋脊東西向，前後左右多出一格，兩邊的三角形用 side 補滿
fn gable(b: &mut Build, (x, top, z): At, w: i32, d: i32, roof: &str, side: &str) {
    // 牆頂和屋頂中間要再補一圈，不然會空一條縫，上面的也沒有東西可以靠
    for a in x..x + w { for c in z..z + d { set(b, (a, top, c), "air"); } }
    for (a, c) in rim(x, z, w, d) { set(b, (a, top, c), side); }
    for n in 0..=d / 2 + 1 { for a in x - 1..=x + w {
        let (north, south, y) = (z - 1 + n, z + d - n, top + n);
        if north == south { b.insert((a, y, north), slab(&roof.replace("_stairs", "_slab"))); continue; }
        b.insert((a, y, north), stairs(roof, "south"));
        b.insert((a, y, south), stairs(roof, "north"));
        if n > 0 && a >= x && a < x + w { for c in north + 1..south { set(b, (a, y, c), if a == x || a == x + w - 1 { side } else { "air" }); } }
    } }
}
/// 一間小屋，n 不一樣長得就不一樣
fn hut(t: &Taste, b: &mut Build, (x, z): (i32, i32), (w, d): (i32, i32), n: usize) {
    let (wall, post) = [(t.wall, t.post), ("cobblestone", "oak_log"), ("oak_planks", "oak_log")][n % 3];
    let roof = ["cobblestone_stairs", "oak_stairs", "cobbled_deepslate_stairs"][(n + 1) % 3];
    let mut panes = vec![];
    for a in x..x + w { for c in z..z + d {
        set(b, (a, -1, c), t.wall);
        let (ex, ez) = (a == x || a == x + w - 1, c == z || c == z + d - 1);
        for h in 0..3 {
            if ex && ez { b.insert((a, h, c), log(post, 'y')); }
            else if (ex && (c == z + 2 || c == z + d - 3) || ez && (a == x + 1 || a == x + w - 2)) && h == 1 { panes.push((a, h, c)); }
            else { set(b, (a, h, c), if !ex && !ez { "air" } else if h == 0 { "cobblestone" } else { wall }); }
        }
    } }
    connect(b, panes, "glass_pane", true);
    door(b, (x + w / 2, 0, z + d - 1), "north");
    gable(b, (x, 3, z), w, d, roof, wall);
    for (a, c) in [(x + 1, z + 1), (x + w - 2, z + 1)] { b.insert((a, 0, c), "torch ".into()); }
}
/// 屋頂兩種：紅磚和深板岩
pub const RED: &str = "brick";
pub const SLATE: &str = "cobbled_deepslate";
/// 蓋 make 說的東西，light 就把石頭換成淺色的。top 以上的深板岩是屋頂，換成 roof
pub fn stone(b: &mut Build, light: bool, top: i32, roof: &str, make: impl FnOnce(&mut Build)) {
    if !light { return make(b); }
    let mut new = Build::new();
    make(&mut new);
    for ((x, y, z), w) in new {
        let (kind, rest) = w.split_once(' ').map_or((w.as_str(), None), |(k, r)| (k, Some(r)));
        let kind = match kind {
            "cobbled_deepslate" | "cobbled_deepslate_stairs" | "cobbled_deepslate_slab" if y > top => if roof == RED { kind.replace("cobbled_deepslate_", "brick_").replace("cobbled_deepslate", "bricks") } else { kind.into() },
            // 夾幾塊舊的，才不會太平
            "cobblestone" | "deepslate_bricks" | "cobbled_deepslate" => match (x * 31 + y * 17 + z * 13).rem_euclid(23) { 3 => "andesite", 9 | 14 => "cobblestone", _ => "stone_bricks" }.into(),
            "polished_deepslate" => "polished_andesite".into(),
            "chiseled_deepslate" => "stone_bricks".into(),
            k => k.to_string(),
        };
        b.insert((x, y, z), match rest { Some(r) => format!("{kind} {r}"), None => kind });
    }
}
/// 一間木樑屋：西北角、寬和深、幾層樓、屋脊是不是東西向、屋頂
pub type Home = ((i32, i32), (i32, i32), i32, bool, &'static str);
/// 原本五間小屋的位置，加上城裡還空著的四塊。山牆輪流朝不同邊，才不會像排隊
const HOMES: [Home; 9] = [
    ((11, 69), (7, 7), 2, false, RED), ((21, 69), (7, 7), 2, true, RED), ((31, 69), (7, 7), 2, false, SLATE),
    ((21, 79), (7, 7), 2, true, RED), ((31, 79), (7, 7), 2, false, RED),
    ((13, 78), (5, 9), 2, false, RED), ((58, 82), (13, 7), 2, true, RED), ((76, 7), (7, 7), 2, false, RED), ((13, 7), (7, 5), 1, true, RED),
];
/// 木樑屋：石頭牆腳，白牆露出橡木的柱子和橫樑，陡屋頂，角落一根煙囪
pub fn home(t: &Taste, b: &mut Build, ((x, z), (w, d), floors, flat, roof): Home) {
    let x = t.at(x, w);
    let (top, mut panes) = (floors * 4, vec![]);
    for a in x..x + w { for c in z..z + d {
        set(b, (a, -1, c), "cobblestone");
        let (ex, ez) = (a == x || a == x + w - 1, c == z || c == z + d - 1);
        let (n, last) = if ez { (a - x, w - 1) } else { (c - z, d - 1) };
        // 柱子：四個角，中間每三格一根，離角太近的不放
        let post = ex && ez || n % 3 == 0 && n < last - 1;
        for h in 0..top {
            let beam = h % 4 == 3;
            if !ex && !ez { set(b, (a, h, c), if beam && h < top - 1 { "oak_planks" } else { "air" }); }
            else if beam && !(ex && ez) { b.insert((a, h, c), log("oak_log", if ez { 'x' } else { 'z' })); }
            else if post || beam { b.insert((a, h, c), log("oak_log", 'y')); }
            // 窗戶開在靠中間的那一格，不貼著牆角
            else if h % 4 == 1 && (n % 3 == if n * 2 < last { 2 } else { 1 } || last == 4) { panes.push((a, h, c)); }
            else { set(b, (a, h, c), if h == 0 { "stone_bricks" } else { "calcite" }); }
        }
    } }
    connect(b, panes, "glass_pane", true);
    pitch(b, (x, top, z), (w, d), flat, roof);
    let mid = x + w / 2;
    for h in 1..3 { set(b, (mid, h, z + d - 1), "calcite"); }
    door(b, (mid, 0, z + d - 1), "north");
    // 煙囪從屋裡的角落一路穿過屋頂，比屋脊高一格
    let high = top + if flat { d } else { w } / 2 + 3;
    for h in 0..high { set(b, (x + 1, h, z + 1), if h % 5 == 3 { "andesite" } else { "cobblestone" }); }
    if floors > 1 { b.insert((x + w - 2, 3, z + 1), "ladder facing=south,waterlogged=false".into()); for h in 0..3 { b.insert((x + w - 2, h, z + 1), "ladder facing=south,waterlogged=false".into()); } }
    b.insert((x + w - 2, 0, z + d - 2), "torch ".into());
}
/// 斜屋頂，屋脊可以南北向。山牆是白的，中間一根柱子
fn pitch(b: &mut Build, (x, top, z): At, (w, d): (i32, i32), flat: bool, roof: &str) {
    // 照屋脊東西向算，南北向的再把 x 和 z 對調
    let (long, wide) = if flat { (w, d) } else { (d, w) };
    let at = |a: i32, h: i32, c: i32| if flat { (x + a, top + h, z + c) } else { (x + c, top + h, z + a) };
    let (low, high) = if flat { ("south", "north") } else { ("east", "west") };
    let (step, flag) = (format!("{roof}_stairs"), format!("{roof}_slab"));
    for n in 0..=wide / 2 + 1 { for a in -1..=long {
        let (near, far) = (n - 1, wide - n);
        if near == far { b.insert(at(a, n, near), slab(&flag)); continue; }
        b.insert(at(a, n, near), stairs(&step, low));
        b.insert(at(a, n, far), stairs(&step, high));
        if a < 0 || a >= long { continue; }
        for c in near + 1..far {
            let end = a == 0 || a == long - 1;
            if !end { if n > 0 || c > 0 && c < wide - 1 { set(b, at(a, n, c), "air"); } else { set(b, at(a, n, c), "calcite"); } }
            else if c == wide / 2 && n <= wide / 2 { b.insert(at(a, n, c), log("oak_log", 'y')); }
            else { set(b, at(a, n, c), "calcite"); }
        }
    } }
}
/// 大倉庫和鐵匠鋪：roof 有指定就蓋成木樑屋，沒有就是原本的小屋
fn shop(t: &Taste, b: &mut Build, (x, z): (i32, i32), size: (i32, i32), roof: Option<&'static str>) {
    match roof { None => hut(t, b, (x, z), size, 1), Some(roof) => home(t, b, ((t.at(x, size.0), z), size, 1, size.0 < 10, roof)) }
}
fn paving(a: i32, c: i32) -> &'static str { match (a * 7 + c * 5).rem_euclid(9) { 0 | 2 | 4 | 7 => "cobbled_deepslate", _ => "cobblestone" } }
/// 從莊園門口直通城門的大道，兩邊鑲邊、種樹，再一條橫的通到兩邊
fn avenue(b: &mut Build) {
    for c in CORE.1 + SIZE..LAND { for a in AXIS - 3..=AXIS + 3 { set(b, (a, -1, c), if (a - AXIS).abs() == 3 { "polished_deepslate" } else { paving(a, c) }); } }
    for a in 8..LAND - 8 { for c in 66..68 { set(b, (a, -1, c), paving(a, c)); } }
    for x in [25, 70] { for c in 24..66 { for a in x..x + 2 { set(b, (a, -1, c), paving(a, c)); } } }

}
/// 廣場中間的噴水池。有雕像就站在正中間
fn plaza(b: &mut Build, statue: bool) {
    let z = 75;
    for a in AXIS - 7..=AXIS + 7 { for c in z - 7..=z + 7i32 {
        let far = (((a - AXIS).pow(2) + (c - z).pow(2)) as f32).sqrt();
        set(b, (a, -1, c), if far < 5. { "deepslate_bricks" } else if (a + c) % 2 == 0 { "polished_deepslate" } else { "deepslate_bricks" });
        if (3.5..4.5).contains(&far) { set(b, (a, 0, c), "deepslate_bricks"); } else if far < 3.5 { b.insert((a, 0, c), "water level=0".into()); }
    } }
    for h in 0..3 { set(b, (AXIS, h, z), "chiseled_deepslate"); }
    for (a, c) in [(-6, -6), (6, -6), (-6, 6), (6, 6)] { for h in 0..3 { set(b, (AXIS + a, h, z + c), "deepslate_bricks"); } b.insert((AXIS + a, 3, z + c), "torch ".into()); }
    if statue {
        // 一個舉著法杖的人
        for (a, h, what) in [(-1, 3, "polished_deepslate"), (1, 3, "polished_deepslate"), (0, 3, "polished_deepslate"), (-1, 4, "polished_deepslate"), (1, 4, "polished_deepslate"), (-1, 5, "polished_deepslate"), (1, 5, "polished_deepslate"), (-1, 6, "deepslate_bricks"), (0, 6, "deepslate_bricks"), (1, 6, "deepslate_bricks"), (-1, 7, "deepslate_bricks"), (0, 7, "deepslate_bricks"), (1, 7, "deepslate_bricks"), (-2, 7, "polished_deepslate"), (2, 7, "polished_deepslate"), (0, 8, "chiseled_deepslate"), (0, 9, "chiseled_deepslate"), (3, 5, "cobblestone"), (3, 6, "cobblestone"), (3, 7, "cobblestone"), (3, 8, "cobblestone"), (3, 9, "gold_block")] { set(b, (AXIS + a, h, z), what); }
    }
}
/// 一排攤子，棚子紅白相間
fn market(t: &Taste, b: &mut Build) {
    for n in 0..4 {
        let (x, z) = (t.at(59 + n % 2 * 6, 5), 69 + n / 2 * 8);
        for a in x..x + 5 { for c in z..z + 4 {
            set(b, (a, -1, c), "cobblestone");
            set(b, (a, 3, c), if (a - x) % 2 == 0 { t.color() } else { "white_wool" });
            if c == z + 3 && a > x && a < x + 4 { b.insert((a, 0, c), slab("oak_slab").replace("bottom", "top")); }
        } }
        connect(b, [(x, z), (x + 4, z), (x, z + 3), (x + 4, z + 3)].iter().flat_map(|&(a, c)| (0..3).map(move |h| (a, h, c))).collect(), "oak_fence", false);
        for a in x + 1..x + 4 { set(b, (a, 0, z), [CASE, "hay_block axis=y", CASE][(a - x - 1) as usize]); }
    }
}
/// 鐵匠鋪：石頭小屋，裡面一排熔爐，外面有煙囪
fn smithy(t: &Taste, b: &mut Build, town: bool) {
    let (x, z) = (t.at(74, 9), 69);
    shop(t, b, (x, z), (9, 7), town.then_some(SLATE));
    for a in x + 2..x + 7 { set(b, (a, 0, z + 1), if a == x + 4 { "crafting_table" } else { "furnace facing=south,lit=false" }); }
    let side = if t.east { x + 9 } else { x - 1 };
    for h in 0..10 { for c in [z + 2, z + 3] { set(b, (side, h, c), "cobblestone"); } }
}
/// 練武場：石頭地、圍欄、草人
fn yard(t: &Taste, b: &mut Build) {
    let (x, z, w, d) = (t.at(72, 13), 79, 13, 8);
    for a in x..x + w { for c in z..z + d { set(b, (a, -1, c), "cobblestone"); } }
    let open = x + w / 2;
    connect(b, rim(x, z, w, d).filter(|&(a, c)| c != z || (a - open).abs() > 1).map(|(a, c)| (a, 0, c)).collect(), "oak_fence", false);
    for a in [x + 2, x + 6, x + 10] { for (h, what) in ["oak_fence east=false,north=false,south=false,waterlogged=false,west=false", "hay_block axis=y", "carved_pumpkin facing=north"].into_iter().enumerate() { set(b, (a, h as i32, z + 5), what); } }
}
/// 一面城牆：外面高、裡面是走道，走道底下用拱柱撐。兩頭留給角樓，南邊中間留給城門。
/// 不留的話，角樓比城門先蓋好，她會把自己關在裡面
fn wall(b: &mut Build, side: i32) {
    for n in (11..LAND - 11).filter(|n| side != 2 || (n - AXIS).abs() > 8) {
        let mut put = |deep: i32, h: i32, what: &str| {
            let (near, far) = (3 + deep, LAND - 4 - deep);
            set(b, match side { 0 => (n, h, near), 1 => (far, h, n), 2 => (n, h, far), _ => (near, h, n) }, what);
        };
        let pillar = (n - AXIS).rem_euclid(6) == 0;
        for h in -1..7 { put(0, h, if h < 1 { "cobbled_deepslate" } else if pillar { "deepslate_bricks" } else if h == 6 { "polished_deepslate" } else { "cobblestone" }); }
        if n % 2 == 0 { put(0, 7, "deepslate_bricks"); }
        for deep in 1..3 { put(deep, 5, "deepslate_bricks"); if pillar { for h in 0..5 { put(deep, h, "cobblestone"); } } }
        if n % 12 == 0 { put(1, 6, "torch "); }
    }
}
/// 圓塔：外牆、每六格一層樓、窗縫、城垛，上面一個尖頂
pub fn tower(b: &mut Build, (x, z): (i32, i32), r: i32, tall: i32, body: &str, out: (i32, i32)) {
    let far = |a: i32, c: i32| ((a * a + c * c) as f32).sqrt();
    let edge = r as f32 + 0.3;
    for a in -r..=r { for c in -r..=r {
        let f = far(a, c);
        if f > edge { continue; }
        let rind = f > edge - 1.;
        for h in -1..=tall {
            let slit = (a == 0 || c == 0) && (h % 6 == 2 || h % 6 == 3);
            set(b, (x + a, h, z + c), if rind { if h < 1 { "cobbled_deepslate" } else if slit { "air" } else if h % 6 == 5 || h == tall { "deepslate_bricks" } else { body } } else if h == -1 || h % 6 == 5 { "oak_planks" } else { "air" });
        }
    } }
    // 靠外面的一圈往外凸，再一層一層縮成尖頂
    for a in -r - 1..=r + 1 { for c in -r - 1..=r + 1 { let f = far(a, c); if f <= edge + 1. && f > edge { set(b, (x + a, tall, z + c), "deepslate_bricks"); } } }
    // 收到剩中間一格就停。再高的尖端從外面搆不到，裡面又被擋住，放不上去
    let last = (r + 1) * 2 - 2;
    for n in 0..=last {
        let now = edge + 1. - n as f32 * 0.5;
        for a in -r - 1..=r + 1 { for c in -r - 1..=r + 1 { let f = far(a, c); if f <= now && (f > now - 1.2 || n == last) { set(b, (x + a, tall + 1 + n, z + c), "cobbled_deepslate"); } } }
    }
    // 梯子貼著北邊的牆，從地上到頂樓
    let wall = -((-r..0).rev().find(|&c| far(0, c) > edge - 1.).unwrap_or(-r));
    for h in 0..tall { set(b, (x, h, z - wall), body); b.insert((x, h, z - wall + 1), "ladder facing=south,waterlogged=false".into()); }
    // 門開在 out 那邊。北邊的牆有梯子，不能開
    let (dx, dz) = out;
    door(b, (x + dx * wall, 0, z + dz * wall), if dz > 0 { "north" } else if dx > 0 { "west" } else { "east" });
}
/// 城門：兩座方塔夾著一個拱門，上面有城垛
fn gate(b: &mut Build) {
    let z = 86;
    for a in AXIS - 8..=AXIS + 8 { for c in z..z + 8 {
        let d = (a - AXIS).abs();
        let (tall, edge) = if d >= 4 { (12, d == 4 || d == 8 || c == z || c == z + 7) } else { (9, c == z || c == z + 7) };
        if d >= 4 { set(b, (a, -1, c), "cobbled_deepslate"); }
        for h in 0..=tall {
            // 拱門：中間高、兩邊低
            let hole = d <= 3 && h < 6 - (d == 3) as i32;
            let what = if hole { "air" } else if h == tall || d < 4 && h == 6 || h == 5 && d >= 4 { "deepslate_bricks" } else if !edge { "air" } else if h < 1 { "cobbled_deepslate" } else if d == 4 || d == 8 { "deepslate_bricks" } else if d == 6 && (h % 5 == 2 || h % 5 == 3) { "air" } else { "cobblestone" };
            set(b, (a, h, c), what);
        }
        if (d == 8 || d == 4 || d < 8 && (c == z || c == z + 7)) && (a + c) % 2 == 0 && edge { set(b, (a, tall + 1, c), "deepslate_bricks"); }
        if d == 6 && (c == z + 3) { b.insert((a, tall + 1, c), "torch ".into()); }
    } }
    for a in [AXIS - 6, AXIS + 6] { door(b, (a, 0, z), "south"); }
    // 吊起來的鐵柵欄，用橡木籬笆代替
    connect(b, (AXIS - 2..=AXIS + 2).map(|a| (a, 5, z + 6)).collect(), "oak_fence", true);
}
/// 宮殿：三層樓，中間高起一座鐘樓，門前有大階梯
fn palace(t: &Taste, b: &mut Build) {
    let (x, z, w, d, tall) = (32, 10, 33, 13, 15);
    let mut panes = vec![];
    for a in x..x + w { for c in z..z + d {
        let (ex, ez) = (a == x || a == x + w - 1, c == z || c == z + d - 1);
        let n = if ez { a - x } else { c - z };
        for h in -1..tall {
            let floor = h % 5 == 4 || h == -1;
            if !ex && !ez { set(b, (a, h, c), if floor { if (a + c) % 2 == 0 { "polished_deepslate" } else { "deepslate_bricks" } } else { "air" }); continue; }
            if n % 4 == 2 && (1..=3).contains(&(h % 5)) { panes.push((a, h, c)); }
            else { set(b, (a, h, c), if h < 1 { "cobbled_deepslate" } else if n % 4 == 0 || floor { "polished_deepslate" } else { "deepslate_bricks" }); }
        }
    } }
    connect(b, panes, "glass_pane", true);
    gable(b, (x, tall, z), w, d, "cobbled_deepslate_stairs", "deepslate_bricks");
    // 中間凸出來的門廳，柱子一路到三樓
    let south = z + d - 1;
    for a in AXIS - 3..=AXIS + 3 { set(b, (a, 10, south + 1), "polished_deepslate"); set(b, (a, 10, south + 2), "polished_deepslate"); for c in 1..=2 { b.insert((a, 11, south + c), slab("cobbled_deepslate_slab")); set(b, (a, -1, south + c), "polished_deepslate"); } }
    for a in [-3, -1, 1, 3] { for h in 0..10 { set(b, (AXIS + a, h, south + 2), "chiseled_deepslate"); } }
    for a in [0] { for h in 0..2 { set(b, (AXIS + a, h, south), "air"); } door(b, (AXIS + a, 0, south), "north"); }
    // 鐘樓從屋脊中間長出來，四個角的柱子一路到地上，不然空中沒有東西可以靠
    for (a, c) in [(-3, -3), (3, -3), (-3, 3), (3, 3)] { for h in 0..tall { set(b, (AXIS + a, h, z + 6 + c), "polished_deepslate"); } }
    for a in -3..=3i32 { for c in -3..=3i32 { let edge = a.abs() == 3 || c.abs() == 3; for h in tall..tall + 14 {
        let corner = a.abs() == 3 && c.abs() == 3;
        let open = edge && !corner && h >= tall + 10 && h < tall + 13 && a.abs().min(c.abs()) < 2;
        set(b, (AXIS + a, h, z + 6 + c), if corner { "polished_deepslate" } else if open || !edge && h < tall + 13 { "air" } else if h == tall + 13 || h == tall + 9 { "polished_deepslate" } else { "deepslate_bricks" });
    } } }
    // 尖頂不能比塔身寬，不然最上面從哪裡都搆不到。第二排往裡多鋪一格，下一層才有東西可以靠
    for n in 0..=6 { let r = 3 - n / 2i32; for a in -r..=r { for c in -r..=r { if n == 0 || a.abs().max(c.abs()) >= r - n % 2 { set(b, (AXIS + a, tall + 14 + n, z + 6 + c), "cobbled_deepslate"); } } } }
    set(b, (AXIS, tall + 21, z + 6), "gold_block");
    // 王座：紅地毯通到最裡面
    for c in z + 2..south { set(b, (AXIS, -1, c), t.color()); }
    b.insert((AXIS, 0, z + 2), stairs("oak_stairs", "north"));
    for a in [-2, 2] { set(b, (AXIS + a, 0, z + 2), "bookshelf"); b.insert((AXIS + a, 1, z + 2), "torch ".into()); }
    // 二樓以上從西邊的梯子上去
    for h in 0..tall - 1 { b.insert((x + 1, h, z + 1), "ladder facing=south,waterlogged=false".into()); }
}
/// 法師塔：全城最高的圓塔，頂樓比下面寬，一樓放書和附魔台
fn mage(t: &Taste, b: &mut Build) {
    let (x, z) = (t.at(81, 1), 22);
    tower(b, (x, z), 5, 25, "deepslate_bricks", (0, 1));
    for a in -6..=6i32 { for c in -6..=6i32 { let f = ((a * a + c * c) as f32).sqrt(); if f > 5.3 && f <= 6.3 { for h in 20..25 { let gap = (a.abs() < 2 || c.abs() < 2) && (h == 22 || h == 23); set(b, (x + a, h, z + c), if gap { "glass" } else if h == 20 { "polished_deepslate" } else { "cobbled_deepslate" }); } } } }
    // 書和附魔台放一樓，樓上只有爬梯子才到得了。正中間要空著，塔頂是從那裡墊上去蓋的
    for a in [-2, 2] { for c in -2..=0 { for h in 0..2 { set(b, (x + a, h, z + c), "bookshelf"); } } }
    set(b, (x, 0, z - 1), "enchanting_table");
    set(b, (x, 36, z), "gold_block");
}
/// 皇家花園：四塊花圃、十字小路、四棵樹
fn park(t: &Taste, b: &mut Build) {
    let (x, z, w, d) = (t.at(74, 15), 34, 15, 27);
    for (a, c) in rim(x, z, w, d) { if (a - x) != w / 2 && c - z != d / 2 { b.insert((a, 0, c), "oak_leaves distance=1,persistent=true,waterlogged=false".into()); } }
    for a in x..x + w { for c in z..z + d {
        let (i, j) = (a - x, c - z);
        if i == w / 2 || j == d / 2 { set(b, (a, -1, c), paving(a, c)); }
        else if i > 0 && j > 0 && i < w - 1 && j < d - 1 && (i + j) % 3 == 0 { b.insert((a, 0, c), format!("{} ", if (i + j) % 2 == 0 { t.flower } else { "oxeye_daisy" })); }
    } }
    for (i, j) in [(3, 6), (11, 6), (3, 20), (11, 20)] {
        let (a, c) = (x + i, z + j);
        for h in 3..6 { let r: i32 = if h == 5 { 1 } else { 2 }; for i in -r..=r { for j in -r..=r { if i.abs() + j.abs() < r * 2 { b.insert((a + i, h, c + j), "oak_leaves distance=1,persistent=true,waterlogged=false".into()); } } } }
        for h in 0..4 { b.insert((a, h, c), log("oak_log", 'y')); }
    }
}
/// 掛在宮殿和城門上的長條旗
fn flags(t: &Taste, b: &mut Build, done: &[Part]) {
    for a in [-10, -6, 6, 10] { for h in 6..12 { set(b, (AXIS + a, h, 23), if h == 8 || h == 9 { "white_wool" } else { t.color() }); } }
    if done.contains(&Gate) { for a in [-6, 6] { for h in 5..11 { set(b, (AXIS + a, h, 94), if h == 7 || h == 8 { "white_wool" } else { t.color() }); } } }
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
        for seed in 0..12 { for east in [true, false] {
            let t = Taste::new(seed, east);
            let done = all(&t, Life::default());
            assert_eq!(done.len(), PARTS.len());
            assert!(done.windows(2).all(|w| w[0].era() <= w[1].era()));
            for n in 1..=done.len() { for (at, s) in design(&t, &done[..n]) {
                assert!((0..LAND).contains(&at.0) && (0..LAND).contains(&at.2) && at.1 < 40, "{t:?} 的 {s} 蓋到外面 {at:?}");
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
            let big = [vec![House, Upper, Chimney, Porch], vec![Enchant], vec![Field], vec![Field2], vec![Pen], vec![Garden], vec![Portal], vec![Fence], vec![Avenue], vec![Huts], vec![Market], vec![Smithy], vec![Granary], vec![Farms], vec![WallNorth, WallEast, WallWest], vec![Towers], vec![Gate], vec![Yard], vec![Palace, Spires, Flags], vec![Mage], vec![Park]].map(|p| design(&t, &p));
            for i in 0..big.len() { for j in 0..i { if let Some(at) = big[i].keys().find(|k| big[j].contains_key(k)) { panic!("{t:?} 第 {i} 和第 {j} 區疊在 {at:?}"); } } }
        } }
    }
    /// 門框要 10 個黑曜石，中間 2 格寬 3 格高是空的
    #[test]
    fn portal_frame_is_right() {
        for east in [true, false] {
            let b = design(&Taste::new(2, east), &[Portal]);
            assert_eq!(cost(&b)["obsidian"], 10);
            let (x, z) = b.keys().map(|k| (k.0, k.2)).min().unwrap();
            for a in 1..3 { for y in 0..3 { assert!(!b.contains_key(&(x + a, y, z))); } assert_eq!(b[&(x + a, -1, z)], "obsidian"); assert_eq!(b[&(x + a, 3, z)], "obsidian"); }
        }
    }
    /// 籬笆跟著地形：斜坡上從高的那邊也跨不過去，水裡也有，四邊都有門而且門口是平的
    #[test]
    fn fence_follows_the_land() {
        let t = Taste::new(2, true);
        // 往東越來越高，東南角有湖，北邊有一格土堆
        let land = |x: i32, z: i32| { let (a, c) = (x - CORE.0, z - CORE.1); if a > 35 && (30..34).contains(&c) { return Some((-3, -2)); } let g = if (a, c) == (19, -1) { 1 } else { a / 11 - 2 }; Some((g, g)) };
        let b = rails(&t, land).unwrap();
        let gates: Vec<_> = b.iter().filter(|(_, s)| s.contains("_gate")).map(|a| *a.0).collect();
        assert_eq!(gates.len(), 6, "南邊三格，其他各一格");
        for &(x, y, z) in &gates { for (i, j) in [(0, 1), (0, -1), (1, 0), (-1, 0)] { assert_eq!(land(x + i, z + j), Some((y - 1, y - 1)), "門口要平"); } }
        for (a, c) in rim(CORE.0, CORE.1, SIZE, SIZE) {
            let (floor, _) = land(a, c).unwrap();
            assert!(b.contains_key(&(a, floor + 1, c)), "底下有縫 {a} {c}");
            let top = b.keys().filter(|k| (k.0, k.2) == (a, c)).map(|k| k.1).max().unwrap();
            for i in -1..=1 { for j in -1..=1 { let g = land(a + i, c + j).unwrap(); assert!(top > g.0.max(g.1), "跨得過去 {a} {c}"); } }
            let logs = b.iter().filter(|(k, s)| (k.0, k.2) == (a, c) && s.contains("_log")).count();
            assert!(logs != 1, "一格高的柱子跳得過去 {a} {c}");
        }
        for s in b.values() { assert!(state(s).is_some(), "沒有這種方塊：{s}"); }
        assert!(rails(&t, |x, z| if (x, z) == CORE { None } else { land(x, z) }).is_none(), "沒看清楚就先不蓋");
        assert!(enclosed((CORE.0 + 1, 0, CORE.1 + 1)) && !enclosed((CORE.0, 0, CORE.1 + 5)));
    }
    /// 換外觀的每一步，方塊都是真的，石牆的材料都做得出來；城牆的形狀跟原本一樣，只是換材料。順便印要燒幾塊
    #[test]
    fn lighter_castle_is_real() {
        let t = Taste::new(2, true);
        let kinds = |b: &Build| b.values().map(|w| w.split(' ').next().unwrap().to_string()).collect::<Vec<_>>();
        for look in 0..3 { for w in plan(&t, &PARTS, look).values() { assert!(state(w).is_some(), "沒有這種方塊：{w}"); } }
        let (old, new) = (plan(&t, &PARTS, 0), plan(&t, &PARTS, 1));
        assert!(old.keys().eq(new.keys()), "只換石牆的話，形狀要一樣");
        let wall: Vec<Part> = PARTS.into_iter().filter(|p| [WallNorth, WallEast, WallSouth, WallWest, Towers].contains(p)).collect();
        for (what, parts) in [("城牆和角樓", wall), ("整座", PARTS.to_vec())] {
            let b = plan(&t, &parts, 1);
            let n = kinds(&b).iter().filter(|k| *k == "stone_bricks").count();
            println!("{what}：石磚 {n} 塊，要 {} 個煤，5 個熔爐一起燒要 {:.1} 小時", n.div_ceil(8), n as f64 * 10. / 5. / 3600.);
            for k in kinds(&b).iter().filter(|k| k.contains("stone") || k.contains("slate")) { assert!(crate::stock::common(k) || k.contains("andesite"), "{k} 不會做"); }
            if what != "整座" { assert!(!kinds(&b).iter().any(|k| k == "deepslate_bricks" || k == "polished_deepslate"), "還有深色的牆"); }
        }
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
        for seed in [2, 5] {
            let t = Taste::new(seed, true);
            let done = all(&t, Life { food: 4, gems: 4, died: true });
            let steps: Vec<_> = (1..=done.len()).map(|n| { let b = design(&t, &done[..n]); serde_json::json!({ "part": done[n - 1].name(), "era": ERAS[done[n - 1].era()], "cost": cost(&b), "blocks": b.iter().map(|(p, s)| (p.0, p.1, p.2, s)).collect::<Vec<_>>() }) }).collect();
            println!("{seed} {t:?} {done:?}");
            std::fs::write(format!("{dir}/plan{seed}.json"), serde_json::to_string(&steps).unwrap()).unwrap();
        }
    }
}
