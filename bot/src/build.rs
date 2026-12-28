//! 照設計圖蓋東西：算出站在哪裡、要墊多高、點哪一面，一塊一塊放。墊腳的鵝卵石用完就拆掉。
//! 種的東西和水不歸這裡管，田用 farm.rs 的方法種。
use crate::act::{self, Try};
use crate::claim::{self, Area};
use crate::estate::{self, Build, Life, PARTS, Part, Taste};
use crate::see::{self, Fence};
use azalea::block::BlockState;
use azalea::bot::direction_looking_at;
use azalea::interact::pick::pick_block;
use azalea::physics::collision::BlockWithShape;
use azalea::prelude::*;
use azalea::registry::builtin::{BlockKind, ItemKind};
use azalea::world::ChunkStorage;
use azalea::{BlockPos, Vec3};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Mutex;

/// 設計圖上的一格要是什麼。「oak_log axis=y」這種寫法
type Plan = BTreeMap<(i32, i32, i32), String>;
/// 整地最多往上挖幾格、往下填幾格
const HIGH: i32 = 12;
const DEEP: i32 = 6;
/// 設計圖，和只要算一次的：用到哪些材料、哪幾格的樹要砍到多低、哪幾格有東西。整個帝國有兩萬多格，每放一塊都重算的話會卡住
struct Draft { plan: Plan, ours: HashSet<String>, woods: Vec<((i32, i32), i32)>, spots: Vec<(i32, i32)>, /** 要整平的地方 */ level: Vec<(i32, i32)>, /** 每個大門：下半格在哪裡、外面是哪邊 */ doors: Vec<((i32, i32, i32), (i32, i32))> }
impl std::ops::Deref for Draft { type Target = Plan; fn deref(&self) -> &Plan { &self.plan } }
impl From<Plan> for Draft {
    fn from(plan: Plan) -> Draft {
        let round = |x: i32, z: i32, r: i32| (-r..=r).flat_map(move |a| (-r..=r).map(move |c| (x + a, z + c)));
        // 貼著高的建築的樹：會擋住視線，也沒有地方可以墊
        let near: HashSet<(i32, i32)> = plan.iter().filter(|((_, y, _), w)| *y >= 3 && *w != "air").map(|(&(x, _, z), _)| (x, z)).collect::<HashSet<_>>().into_iter().flat_map(|(x, z)| round(x, z, 3)).collect();
        // 長在田裡的樹也砍掉。樹葉會自己消失，只清會撞到頭的
        let field: HashSet<(i32, i32)> = plan.iter().filter(|(_, w)| ["wheat", "water"].contains(&kind(w))).flat_map(|(&(x, _, z), _)| round(x, z, 1)).filter(|c| !near.contains(c)).collect();
        // 田是自己種的，蓋到上面的時候可以收掉
        let ours = plan.values().map(|w| kind(w)).chain(["farmland", "wheat"]).collect::<HashSet<_>>().into_iter().map(|k| k.to_string()).collect();
        let spots: Vec<(i32, i32)> = plan.keys().map(|&(x, _, z)| (x, z)).collect::<HashSet<_>>().into_iter().collect();
        // 莊園外面的要整地：高出來的土坡挖掉，低的地方填平，連旁邊兩格，才走得過去、站得住。莊園裡是照原本的地形蓋的
        let home = |x: i32, z: i32| (0..estate::SIZE).contains(&(x - estate::CORE.0)) && (0..estate::SIZE).contains(&(z - estate::CORE.1));
        let level = spots.iter().filter(|c| !home(c.0, c.1)).flat_map(|&(x, z)| round(x, z, 2)).filter(|c| !home(c.0, c.1)).collect::<HashSet<_>>().into_iter().collect();
        // 門外是設計圖上沒有東西的那一邊。兩邊都是屋裡的門就不管
        let doors = plan.iter().filter(|(_, w)| kind(w).ends_with("_door") && prop(w, "half") == Some("lower")).filter_map(|(&(x, y, z), w)| {
            let ways = if matches!(prop(w, "facing"), Some("north" | "south")) { [(0, 1), (0, -1)] } else { [(1, 0), (-1, 0)] };
            let mut out = ways.into_iter().filter(|d| !plan.contains_key(&(x + d.0, y, z + d.1)));
            out.next().filter(|_| out.next().is_none()).map(|d| ((x, y, z), d))
        }).collect();
        Draft { ours, spots, level, doors, woods: near.into_iter().map(|c| (c, 14)).chain(field.into_iter().map(|c| (c, 2))).collect(), plan }
    }
}

fn kind(want: &str) -> &str { want.split(' ').next().unwrap_or(want) }
fn prop<'a>(want: &'a str, key: &str) -> Option<&'a str> { want.split_once(' ')?.1.split(',').find_map(|p| p.strip_prefix(key)?.strip_prefix('=')) }
/// 這種不用手放：門的上半會自己長出來，水和農作物用別的方法
fn skip(want: &str) -> bool { matches!(kind(want), "water" | "farmland" | "wheat") || kind(want).ends_with("_door") && prop(want, "half") == Some("upper") }
/// 門和柵欄門
fn gateway(want: &str) -> bool { kind(want).ends_with("_door") || kind(want).ends_with("_gate") }
/// 方向不對就很難看或不能用的，才檢查方向
fn strict(want: &str) -> bool { let k = kind(want); ["_log", "_stairs", "_slab", "_door", "ladder"].iter().any(|e| k.ends_with(e)) }
/// 現在的樣子對不對
pub fn fits(have: BlockState, want: &str) -> bool {
    let k = BlockKind::from(have).to_str();
    // 田的底土，草地和翻過的都行。籬笆那一格剛好有樹，樹幹一樣擋得住
    if kind(want) == "dirt" { return matches!(BlockKind::from(have), BlockKind::Dirt | BlockKind::GrassBlock | BlockKind::Farmland); }
    if kind(want) == "oak_fence" && k.ends_with("_log") { return true; }
    if k.trim_start_matches("minecraft:") != kind(want) { return false; }
    if !strict(want) { return true; }
    let has = have.to_trait().property_map();
    ["axis", "facing", "half", "type"].iter().all(|key| prop(want, key).is_none_or(|v| has.iter().any(|(a, b)| a == key && *b == v)))
}
/// 點下去會打開的東西，不能拿來當靠的牆
fn opens(s: BlockState) -> bool { let k = BlockKind::from(s).to_str(); ["crafting_table", "furnace", "chest", "barrel", "_door", "_gate", "enchanting_table"].iter().any(|e| k.ends_with(e)) }

/// 站在 eye 要在 at 放 want：點哪一塊的哪個位置，方向才會對
fn put(chunks: &ChunkStorage, eye: Vec3, reach: f64, at: BlockPos, want: &str) -> Option<(BlockPos, Vec3)> {
    let k = kind(want);
    let half = prop(want, "half").or(prop(want, "type"));
    for (x, y, z) in [(0, -1, 0), (1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, 1, 0)] {
        let wall = at + BlockPos::new(x, y, z);
        if chunks.get_block_state(wall).is_none_or(|s| s.is_air() || opens(s)) { continue; }
        let ok = match prop(want, "axis") { Some("x") => x != 0, Some("y") => y != 0, Some("z") => z != 0, _ => true }
            && match k {
                "torch" => y == -1,
                "ladder" => (x, z) == match prop(want, "facing") { Some("south") => (0, -1), Some("north") => (0, 1), Some("east") => (-1, 0), _ => (1, 0) },
                _ if k.ends_with("_door") => y == -1,
                _ => match half { Some("bottom") => y != 1, Some("top") => y != -1, _ => true },
            };
        if !ok { continue; }
        // 半格高的東西，點側面的時候要點對上下
        let tall = if y != 0 { 0. } else { match half { Some("bottom") => -0.25, Some("top") => 0.25, _ => 0. } };
        for (a, b) in [(0., 0.), (0.3, 0.), (-0.3, 0.), (0., 0.3), (0., -0.3)] {
            let side = if y != 0 { Vec3::new(a, 0., b) } else { Vec3::new(if x == 0 { a } else { 0. }, tall + if half.is_some() { b / 2. } else { b }, if z == 0 { a } else { 0. }) };
            let p = at.center() + Vec3::new(x as f64 * 0.51, y as f64 * 0.51, z as f64 * 0.51) + side;
            // 柵欄門看人是南北向還是東西向，站錯邊會轉 90 度
            if k.ends_with("_gate") && facing(p - eye).is_none_or(|f| ["north", "south"].contains(&f) != prop(want, "facing").is_some_and(|w| ["north", "south"].contains(&w))) { continue; }
            // 樓梯和門看人面向哪裡
            if (k.ends_with("_stairs") || k.ends_with("_door")) && prop(want, "facing") != facing(p - eye) { continue; }
            // 箱子、木桶、熔爐的正面會朝著人。木桶低頭放會朝上
            if ["chest", "barrel", "furnace"].contains(&k) && let Some(front) = prop(want, "facing") {
                let d = p - eye;
                let back = match front { "south" => "north", "north" => "south", "east" => "west", _ => "east" };
                if facing(d) != Some(back) || k == "barrel" && d.y.abs() * 1.1 > d.x.abs().max(d.z.abs()) { continue; }
            }
            let hit = pick_block(direction_looking_at(eye, p), eye, chunks, reach);
            if !hit.miss && hit.block_pos == wall && hit.block_pos.offset_with_direction(hit.direction) == at { return Some((wall, p)); }
        }
    }
    None
}
/// 往 d 看的時候面向哪邊。太斜的不算，免得伺服器算成另一邊
fn facing(d: Vec3) -> Option<&'static str> {
    let (x, z) = (d.x.abs(), d.z.abs());
    if x > z * 1.1 { Some(if d.x > 0. { "east" } else { "west" }) } else if z > x * 1.1 { Some(if d.z > 0. { "south" } else { "north" }) } else { None }
}

/// 要做的一件事
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Need { Clear, Put }
/// 站的地方：先走到 base，再墊 high 格
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Perch { base: BlockPos, high: i32 }
impl Perch {
    fn feet(&self) -> BlockPos { self.base.up(self.high) }
    fn eye(&self) -> Vec3 { self.feet().center_bottom().up(1.62) }
    /// 自己的身體和墊腳的柱子佔住的格子
    fn fills(&self, p: BlockPos) -> bool { (p.x, p.z) == (self.base.x, self.base.z) && (self.base.y..=self.feet().y + 1).contains(&p.y) }
    /// 看 p 的時候會不會被自己腳下的柱子擋住
    fn blind(&self, p: Vec3) -> bool {
        if self.high == 0 { return false; }
        let (eye, d) = (self.eye(), p - self.eye());
        let out = 0.5 / d.x.abs().max(d.z.abs()).max(1e-9);
        eye.y + d.y * out.min(1.) < self.feet().y as f64
    }
}

/// 屋頂的斜面和屋簷
fn roof(want: &str, y: i32) -> bool { y >= 3 && (kind(want).ends_with("_stairs") || kind(want).ends_with("_slab")) }
/// 樓上的地板。先鋪好的話，就沒辦法從底下墊上去做上面的了，所以最後才鋪，從最高的那層開始
fn inner(plan: &Draft, (x, y, z): (i32, i32, i32)) -> bool {
    let hollow = |y| plan.get(&(x, y, z)).is_some_and(|w| ["air", "torch"].contains(&kind(w)));
    y > 0 && plan.get(&(x, y, z)).is_some_and(|w| kind(w).ends_with("_planks") || ["polished_deepslate", "deepslate_bricks"].contains(&kind(w))) && hollow(y - 1) && hollow(y + 1)
}
/// 還差哪些：要清掉的和要放的，照順序。先拆，再從下往上放；屋頂從西往東一排一排封，才有地方站；
/// 門最後裝，不然自己進不去。只給同一個階段的，前面的沒做完不能先做後面的
#[cfg(test)]
fn todo(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, plan: &Draft, from: BlockPos) -> Vec<(BlockPos, Need)> { stage(queue(at, plan, from)) }
fn stage(all: Vec<(i32, BlockPos, Need)>) -> Vec<(BlockPos, Need)> {
    let Some(first) = all.first().map(|a| a.0) else { return vec![] };
    all.into_iter().take_while(|a| together(first, a.0)).map(|a| (a.1, a.2)).collect()
}
/// 排在 first 後面的這一件，是不是同一個階段的
fn together(first: i32, rank: i32) -> bool { if first < -1 { rank < -1 } else if first == -1 { rank == -1 } else { rank <= first + 1 } }
/// 別人放的，不拆：裝東西的箱子、設計圖上沒有的材料、拆不掉的方塊。屋裡空的地方多出來的擋路，要清掉
fn foreign(have: BlockState, want: &str, ours: &HashSet<String>) -> bool {
    let k = BlockKind::from(have).to_str().trim_start_matches("minecraft:");
    if have.is_air() || k == kind(want) { return false; }
    act::solid(have) || ["chest", "barrel", "shulker_box", "hopper"].iter().any(|w| k.ends_with(w)) || kind(want) != "air" && see::made(have) && !ours.contains(k)
}
/// 設計圖上的這一格還要做什麼，和排第幾
fn cell(at: impl Fn(BlockPos) -> Option<BlockState>, plan: &Draft, from: BlockPos, (x, y, z): (i32, i32, i32), want: &str) -> Option<(i32, BlockPos, Need)> {
    if skip(want) && kind(want) != "wheat" { return None; }
    let p = from + BlockPos::new(x, y, z);
    let have = at(p)?;
    // 要種東西的地方只要清空，種是 farm.rs 的事
    if kind(want) == "wheat" { return (see::solid(have).is_some() && !foreign(have, want, &plan.ours)).then_some((-1000 - y, p, Need::Clear)); }
    // 流過來的水不用管，源頭沒了就會乾。真的發生過：蓋在舊田上，屋裡都是水，每一格都算沒做完
    if want == "air" && (have.is_air() || crate::go::wet(have)) || fits(have, want) { return None; }
    if foreign(have, want, &plan.ours) { return None; }
    // 上面有牆或土坡壓著的，看不到也碰不到，原本的土留著就好。真的發生過：石頭路埋在坡下的 37 塊一直算沒蓋好，就不蓋下一樣了
    if y == -1 && !kind(want).starts_with("oak_fence") && at(p.up(1)).is_some_and(|s| s.is_collision_shape_full()) { return None; }
    let need = if have.is_air() || crate::go::wet(have) { Need::Put } else { Need::Clear };
    // 要清的從上往下，要放的從下往上。高的梯子要在鋪樓板以前裝，不然搆不到；一樓的最後裝，洞口才站得了人
    let rank = if want == "air" { -1000 - y } else if gateway(want) { 1000 } else if roof(want, y) { 500 + x } else if inner(plan, (x, y, z)) { 750 - y } else if kind(want) == "torch" { 850 + y } else if kind(want) == "ladder" { if y > 5 { 600 + y } else { 900 + y } } else { y };
    Some((rank, p, need))
}
/// 做完 p 以後重看那一格和底下那格就好，不用整張圖再看一次
fn refresh(all: &mut Vec<(i32, BlockPos, Need)>, at: impl Fn(BlockPos) -> Option<BlockState>, plan: &Draft, from: BlockPos, p: BlockPos) {
    // 底下那格不在圖上的話（要清的樹葉、土坡），下面不會重算，所以要留著
    let below = p.down(1) - from;
    let drawn = plan.contains_key(&(below.x, below.y, below.z));
    all.retain(|a| a.1 != p && !(drawn && a.1 == p.down(1)));
    for q in [p, p.down(1)] {
        let c = q - from;
        if let Some(new) = plan.get(&(c.x, c.y, c.z)).and_then(|w| cell(&at, plan, from, (c.x, c.y, c.z), w)) { let i = all.partition_point(|a| order(a) < order(&new)); all.insert(i, new); }
    }
}
fn order(a: &(i32, BlockPos, Need)) -> (i32, i32, i32, i32) { (a.0, a.1.y, a.1.x, a.1.z) }
fn queue(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, plan: &Draft, from: BlockPos) -> Vec<(i32, BlockPos, Need)> {
    let mut all: Vec<(i32, BlockPos, Need)> = plan.iter().filter_map(|(&c, want)| cell(at, plan, from, c, want)).collect();
    // 籬笆的位置在矮樹葉底下的話，旁邊的樹葉會擋住視線，先清掉。真的發生過：樹底下留了 5 格寬的洞，還以為蓋好了
    let leafy: HashSet<BlockPos> = all.iter().filter(|(_, p, _)| kind(wanted(plan, from, *p)).starts_with("oak_fence"))
        .flat_map(|&(_, p, _)| (-1..=1).flat_map(move |x| (-1..=1).flat_map(move |z| (0..=1).map(move |y| p + BlockPos::new(x, y, z)))))
        .filter(|&p| { let c = p - from; !plan.contains_key(&(c.x, c.y, c.z)) && at(p).is_some_and(|s| BlockKind::from(s).to_str().ends_with("_leaves")) }).collect();
    all.extend(leafy.into_iter().map(|p| (-1000 - (p.y - from.y), p, Need::Clear)));
    all.extend(trees(at, plan, from));
    all.extend(plan.doors.iter().flat_map(|&(door, out)| stoop(at, plan, from, door, out)).map(|p| (-1000 - (p.y - from.y), p, Need::Clear)));
    for &(x, z) in &plan.level {
        let spot = |y: i32| from + BlockPos::new(x, y, z);
        let free = |y: i32| !plan.contains_key(&(x, y, z));
        all.extend((0..HIGH).filter(|&y| free(y) && at(spot(y)).is_some_and(soil)).map(|y| (-1000 - y, spot(y), Need::Clear)));
        // 比地面低的從底下一層一層填上來。站在上面看不到邊緣的側面，懸空的補不了
        let hole = |y: i32| at(spot(y)).is_some_and(|s| s.is_air() || crate::go::wet(s));
        let Some(deep) = (1..=DEEP).find(|&k| !hole(-k)) else { continue };
        all.extend((1..deep).filter(|&k| free(-k)).map(|k| (-1, spot(-k), Need::Put)));
    }
    // 自己以前隨手放的工作台，壓在設計圖上的也收掉
    all.extend(plan.spots.iter().flat_map(|&(x, z)| (0..3).map(move |y| (x, y, z))).filter(|&(x, y, z)| at(from + BlockPos::new(x, y, z)).is_some_and(|s| BlockKind::from(s) == BlockKind::CraftingTable) && !plan.contains_key(&(x, y, z)))
        .map(|(x, y, z)| (-1500, from + BlockPos::new(x, y, z), Need::Clear)));
    all.sort_by_key(order);
    all
}

/// 門口被土坡或舊田埋住的話，要挖掉哪些才走得出去：門前面一格，再往旁邊或往前一階一階上去。
/// 真的發生過：附魔區的門外就是坡，蓋好了也進不去
fn stoop(at: impl Fn(BlockPos) -> Option<BlockState>, plan: &Draft, from: BlockPos, (x, y, z): (i32, i32, i32), out: (i32, i32)) -> Vec<BlockPos> {
    let earthy = |s: BlockState| soil(s) || matches!(BlockKind::from(s), BlockKind::Farmland | BlockKind::Wheat);
    let full = |c: (i32, i32, i32)| at(from + BlockPos::new(c.0, c.1, c.2)).is_some_and(|s| see::solid(s).is_some() && !crate::go::wet(s));
    let ours = |c: (i32, i32, i32)| at(from + BlockPos::new(c.0, c.1, c.2)).is_some_and(earthy) && (c == (x, y + 1, z) || !plan.contains_key(&c));
    // 一條路要挖哪些；路上有不能挖的就不行
    let side = |d: (i32, i32)| -> Option<Vec<(i32, i32, i32)>> {
        let mut all: Vec<(i32, i32, i32)> = vec![(x, y + 1, z)];
        for k in 0..5 { let c = (x + out.0 + d.0 * k, z + out.1 + d.1 * k); for h in k..k + if k == 0 { 2 } else { 3 } { all.push((c.0, y + h, c.1)); } }
        all.retain(|&c| full(c));
        all.iter().all(|&c| ours(c)).then_some(all)
    };
    let ways = [out, (out.1, out.0), (-out.1, -out.0)];
    // 有一邊本來就走得通就不用挖
    let dig: Vec<BlockPos> = ways.into_iter().filter_map(side).min_by_key(|a| a.len()).unwrap_or_default().into_iter().map(|(a, b, c)| from + BlockPos::new(a, b, c)).collect();
    // 上面長著小麥的話先割掉。真的發生過：小麥擋住視線，看不到底下的田土，門口一直挖不開
    let crops: Vec<BlockPos> = dig.iter().map(|p| p.up(1)).filter(|p| at(*p).is_some_and(|s| BlockKind::from(s) == BlockKind::Wheat)).collect();
    crops.into_iter().chain(dig).collect()
}
/// 蓋在水上的話，水的源頭在哪裡。本來就要有水的不算
fn springs(at: impl Fn(BlockPos) -> Option<BlockState>, plan: &Draft, from: BlockPos) -> Vec<BlockPos> {
    let source = |s: BlockState| BlockKind::from(s) == BlockKind::Water && s.to_trait().property_map().get("level").is_some_and(|l| *l == "0");
    let mut all: Vec<BlockPos> = plan.iter().filter(|((_, y, _), w)| *y >= 0 && !matches!(kind(w), "water" | "wheat" | "farmland")).map(|(&(x, y, z), _)| from + BlockPos::new(x, y, z)).filter(|&p| at(p).is_some_and(source)).collect();
    all.sort_by_key(|p| (-p.y, p.x, p.z));
    all
}
/// 從 eye 看得到這格水的哪一點，水桶撈得到。流動的水不會擋住
fn dips(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, eye: Vec3, w: BlockPos) -> Option<Vec3> {
    [0.5, 0.3, 0.7, 0.12, 0.88].into_iter().flat_map(|a| [0.5, 0.3, 0.7, 0.12, 0.88].into_iter().flat_map(move |c| [0.8, 0.5, 0.2].map(move |h| Vec3::new(w.x as f64 + a, w.y as f64 + h, w.z as f64 + c))))
        .find(|&q| eye.distance_to(q) < 4.2 && open(at, eye, q))
}
/// 從 a 到 b 一路只有空氣和水，四周也都留一點空隙。
/// 真的發生過：每 0.25 格才看一次，視線擦過牆角也算看得到，水桶一直點在牆上
fn open(at: impl Fn(BlockPos) -> Option<BlockState>, a: Vec3, b: Vec3) -> bool {
    let n = (a.distance_to(b) / 0.05).ceil() as i32;
    let free = |v: Vec3| at(BlockPos::from(v)).is_some_and(|s| s.is_air() || BlockKind::from(s) == BlockKind::Water);
    (0..=n).all(|i| {
        let k = i as f64 / n as f64;
        let p = Vec3::new(a.x + (b.x - a.x) * k, a.y + (b.y - a.y) * k, a.z + (b.z - a.z) * k);
        [(0., 0., 0.), (0.06, 0., 0.), (-0.06, 0., 0.), (0., 0.06, 0.), (0., -0.06, 0.), (0., 0., 0.06), (0., 0., -0.06)].iter().all(|&(x, y, z)| free(p + Vec3::new(x, y, z)))
    })
}
/// 用空水桶把蓋在底下的水撈走。回傳有沒有撈到
async fn drain(bot: &Client, fence: &Fence, w: BlockPos) -> Try<bool> {
    if act::count(bot, &ItemKind::Bucket.into())? == 0 { return Ok(false); }
    let me = see::block_at(bot.position()?);
    let path = {
        let world = bot.world()?;
        let world = world.read();
        let at = |p| world.get_block_state(p);
        crate::go::reach(at, fence, &posterns(), me, w, |p| (p - w).length_squared() < 30 && dips(at, p.center_bottom().up(1.62), w).is_some())
    };
    let Some(path) = path else { return Ok(false) };
    crate::go::tread(bot, &path, false).await?;
    act::halt(bot, see::block_at(bot.position()?)).await?;
    let point = { let world = bot.world()?; let world = world.read(); dips(|p| world.get_block_state(p), bot.eye_position()?, w) }.ok_or("看不到那格水")?;
    bot.hold(ItemKind::Bucket)?;
    act::face(bot, point).await?;
    act::use_held(bot)?;
    for _ in 0..20 { bot.wait_ticks(1).await; if !springs_at(bot, w)? { println!("        把底下的水撈走了，在 {} {} {}", w.x, w.y, w.z); bot.wait_ticks(100).await; return Ok(true); } }
    let (me, eye) = (bot.position()?, bot.eye_position()?);
    Err(format!("水沒撈起來：站在 {:.2} {:.2} {:.2}，眼睛 {:.2} {:.2} {:.2}，看著 {:.2} {:.2} {:.2}", me.x, me.y, me.z, eye.x, eye.y, eye.z, point.x, point.y, point.z).into())
}
fn springs_at(bot: &Client, w: BlockPos) -> azalea::Result<bool> { Ok(BlockKind::from(act::block(bot, w)?) == BlockKind::Water && act::block(bot, w)?.to_trait().property_map().get("level").is_some_and(|l| *l == "0")) }
/// 拿掉已經蓋了房子的田
pub fn unbury(farms: &mut Vec<crate::farm::Farm>) { if let Some(site) = Site::load() { let plan = site.draft(); farms.retain(|f| !buried(&plan, site.from, f)); } }
/// 這塊田被設計圖上的東西壓住了嗎
fn buried(plan: &Draft, from: BlockPos, f: &crate::farm::Farm) -> bool {
    f.plots().into_iter().flat_map(|p| [p, p.down(1)]).any(|p| { let c = p - from; plan.get(&(c.x, c.y, c.z)).is_some_and(|w| !matches!(kind(w), "wheat" | "farmland" | "water")) })
}
/// 走不到的地方。記成墊了 -1 格，next 就不會再選
fn lost(base: BlockPos) -> (Perch, BlockPos) { (Perch { base, high: -1 }, base) }

/// 天然的土和石頭，整地的時候可以挖掉
fn soil(s: BlockState) -> bool { matches!(BlockKind::from(s), BlockKind::Dirt | BlockKind::GrassBlock | BlockKind::CoarseDirt | BlockKind::Podzol | BlockKind::Sand | BlockKind::RedSand | BlockKind::Sandstone | BlockKind::Gravel | BlockKind::Clay | BlockKind::Stone | BlockKind::Andesite | BlockKind::Diorite | BlockKind::Granite | BlockKind::Tuff) }
/// 設計圖上那一格要是什麼。圖外面會列進來的是要砍的樹和要挖的土坡，所以是空的；地面以下是要填的洞，用土填
fn wanted(plan: &Plan, from: BlockPos, p: BlockPos) -> &str { let d = p - from; plan.get(&(d.x, d.y, d.z)).map_or(if d.y < 0 { "dirt" } else { "air" }, |w| w.as_str()) }
/// 貼著高的建築和長在田裡的樹。先砍樹幹再清葉子
fn trees(at: impl Fn(BlockPos) -> Option<BlockState>, plan: &Draft, from: BlockPos) -> Vec<(i32, BlockPos, Need)> {
    let all = plan.woods.iter().flat_map(|&((x, z), low)| (0..14).map(move |y| ((x, y, z), low)));
    all.filter_map(|((x, y, z), low)| {
        let p = from + BlockPos::new(x, y, z);
        let s = at(p)?;
        if s.is_air() { return None; }
        let k = BlockKind::from(s).to_str();
        if y >= low && !k.ends_with("_log") || plan.get(&(x, y, z)).is_some_and(|w| kind(w) != "wheat") { return None; }
        let rank = if k.ends_with("_log") { -3000 + y } else if k.ends_with("_leaves") { -2000 + y } else { return None };
        Some((rank, p, Need::Clear))
    }).collect()
}

/// 放方塊會直接蓋過去的：空氣、落葉、草。火把和花不行
fn covers(s: BlockState) -> bool { s.is_air() || ["leaf_litter", "short_grass", "fern", "tall_grass", "large_fern"].contains(&BlockKind::from(s).to_str().trim_start_matches("minecraft:")) }

/// 走得到哪些格子、各要走幾步。只走路，不挖不墊
fn flood(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos, near: impl Fn(BlockPos) -> bool) -> HashMap<BlockPos, i32> {
    let empty = |p| at(p).is_some_and(|s| see::solid(s).is_none());
    let floor = |p: BlockPos| at(p.down(1)).is_some_and(|s| s.is_collision_shape_full() || BlockKind::from(s).to_str().ends_with("_stairs"));
    let mut seen = HashMap::from([(me, 0)]);
    let mut todo = VecDeque::from([me]);
    while let Some(p) = todo.pop_front() {
        let n = seen[&p];
        for (x, z) in [(1, 0), (-1, 0), (0, 1), (0, -1)] { for y in [0, 1, -1] {
            let to = p + BlockPos::new(x, y, z);
            if seen.contains_key(&to) || !near(to) || !floor(to) || !empty(to) || !empty(to.up(1)) || y == 1 && !empty(p.up(2)) || y == -1 && !empty(to.up(2)) { continue; }
            seen.insert(to, n + 1);
            todo.push_back(to);
        } }
    }
    seen
}

/// 上面蓋著一層落葉或草的方塊，從哪裡看得到那層。動手的時候會先清掉那層，所以也算做得到。
/// 真的發生過：石頭路有三塊蓋著落葉，一直說站不到，每次回家都白跑一趟
fn veiled(chunks: &ChunkStorage, eye: Vec3, reach: f64, at: BlockPos) -> Option<Vec3> {
    chunks.get_block_state(at.up(1)).filter(|&s| !s.is_air() && covers(s)).and_then(|_| act::sight(chunks, eye, reach, at.up(1), false))
}
/// 天然的地。領地西邊是坡，地面比房子高三格，站在那裡不算在高處
fn earth(s: BlockState) -> bool { matches!(BlockKind::from(s), BlockKind::GrassBlock | BlockKind::Dirt | BlockKind::Stone) }
/// 先做哪件都一樣的，從近的開始，不要在兩頭跑來跑去
fn nearest(plan: &Draft, from: BlockPos, me: BlockPos, left: &mut [(BlockPos, Need)]) {
    if left.iter().all(|(p, _)| ["oak_fence", "oak_fence_gate", "dirt"].contains(&kind(wanted(plan, from, *p)))) { left.sort_by_key(|(p, _)| (*p - me).length_squared()); }
}
/// 這件事從這裡做得到的話，要看哪一點、點哪一塊
fn can(chunks: &ChunkStorage, perch: Perch, reach: f64, at: BlockPos, need: Need, want: &str) -> Option<(BlockPos, Vec3)> {
    if perch.fills(at) || at == perch.base.down(1) { return None; }
    if (at.center() - perch.eye()).length() > reach + 1. { return None; }
    match need {
        Need::Clear => act::sight(chunks, perch.eye(), reach, at, false).or_else(|| veiled(chunks, perch.eye(), reach, at)).map(|p| (at, p)),
        Need::Put => put(chunks, perch.eye(), reach, at, want),
    }.filter(|(_, p)| !perch.blind(*p))
}

/// 一次最多看幾件做不到的。高的建築一次有幾百件搆不到，全部看完要好幾秒，人會站著發呆
const LOOKS: usize = 24;
/// 旁邊有沒有東西可以貼。沒有的話，站哪裡都放不上去
fn held(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos, want: &str) -> bool {
    let wall = |x: i32, y: i32, z: i32| at(p + BlockPos::new(x, y, z)).is_some_and(|s| !s.is_air() && !opens(s));
    match (kind(want), prop(want, "axis")) {
        (k, _) if k == "torch" || k.ends_with("_door") => wall(0, -1, 0),
        (_, Some("x")) => wall(1, 0, 0) || wall(-1, 0, 0),
        (_, Some("y")) => wall(0, 1, 0) || wall(0, -1, 0),
        (_, Some("z")) => wall(0, 0, 1) || wall(0, 0, -1),
        _ => [(0, -1, 0), (1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, 1, 0)].iter().any(|&(x, y, z)| wall(x, y, z)),
    }
}
/// 下一次站哪裡最划算：先挑最前面做得到的那件事，再從站得到的地方選一次能做最多件的。
/// 都做不到的話，回傳看過哪幾件
fn next(chunks: &ChunkStorage, plan: &Draft, from: BlockPos, me: BlockPos, left: &[(BlockPos, Need)], reach: f64, bad: &HashSet<(Perch, BlockPos)>) -> Result<Perch, Vec<BlockPos>> {
    let at = |p| chunks.get_block_state(p);
    let want = |p: BlockPos| wanted(plan, from, p);
    let Some(&(first, _)) = left.first() else { return Err(vec![]) };
    let (lo, hi) = left.iter().fold((first, first), |(a, b), (p, _)| (BlockPos::new(a.x.min(p.x), a.y.min(p.y), a.z.min(p.z)), BlockPos::new(b.x.max(p.x), b.y.max(p.y), b.z.max(p.z))));
    let near = |pad: i32| move |p: BlockPos| (lo.x.min(me.x) - pad..=hi.x.max(me.x) + pad).contains(&p.x) && (lo.z.min(me.z) - pad..=hi.z.max(me.z) + pad).contains(&p.z) && (lo.y.min(me.y) - 6..=hi.y.max(me.y) + 6).contains(&p.y);
    let mut walk = flood(at, me, near(8));
    // 一件都走不近的話，可能要繞過整圈籬笆，範圍放大再看一次
    if !left.iter().any(|(t, _)| walk.keys().any(|p| (p.x - t.x).abs() <= 4 && (p.z - t.z).abs() <= 4)) { walk = flood(at, me, near(40)); }
    let mut columns: HashMap<(i32, i32), Vec<(BlockPos, i32)>> = HashMap::new();
    // 只從地面開始墊。站到樹上或屋頂上的話，會下不來
    for (&p, &n) in walk.iter().filter(|(p, _)| (p.y <= from.y + 2 || at(p.down(1)).is_some_and(earth)) && !bad.contains(&lost(**p))) { columns.entry((p.x, p.z)).or_default().push((p, n)); }
    let empty = |p| at(p).is_some_and(|s| see::solid(s).is_none());
    let (mut seen, mut tried) = (vec![], 0);
    for &(target, need) in left {
        seen.push(target);
        if need == Need::Put && !held(at, target, want(target)) { continue; }
        let mut all: Vec<(i32, Perch)> = vec![];
        for x in -4..=4 { for z in -4..=4 { for &(base, far) in columns.get(&(target.x + x, target.z + z)).into_iter().flatten() {
            for high in 0..=(target.y + 3 - base.y).clamp(0, 40) {
                // 墊上去的路要空著，頭上也要留一格才跳得起來
                if high > 0 && !(at(base.up(high - 1)).is_some_and(covers) && empty(base.up(high + 1)) && at(base.down(1)).is_some_and(|s| s.is_collision_shape_full())) { break; }
                let perch = Perch { base, high };
                if (target.y - perch.feet().y).abs() > 6 || bad.contains(&(perch, target)) { continue; }
                all.push((far + high * 10, perch));
            }
        } } }
        all.sort_by_key(|a| (a.0, a.1.base.x, a.1.base.z));
        let good: Vec<(i32, Perch)> = all.into_iter().filter(|(_, p)| can(chunks, *p, reach, target, need, want(target)).is_some()).take(12).collect();
        let gain = |p: Perch| left.iter().filter(|(t, n)| !bad.contains(&(p, *t)) && can(chunks, p, reach, *t, *n, want(*t)).is_some()).count() as f32;
        if let Some(best) = good.into_iter().map(|(c, p)| (gain(p) / (c as f32 + 15.), p)).max_by(|a, b| a.0.total_cmp(&b.0)) { return Ok(best.1); }
        tried += 1;
        if tried >= LOOKS { break; }
    }
    Err(seen)
}

/// 站在 perch 現在可以做的下一件。墊腳的方塊不算要清的，不然會一直墊高又挖掉
fn job(chunks: &ChunkStorage, plan: &Draft, from: BlockPos, all: &[(i32, BlockPos, Need)], perch: Perch, reach: f64, ok: impl Fn(BlockPos, Need, &str) -> bool) -> Option<(BlockPos, Need, BlockPos, Vec3)> {
    let want = |p: BlockPos| wanted(plan, from, p);
    let mut all = all.iter().filter(|&&(_, p, need)| !perch.fills(p) && ok(p, need, want(p))).peekable();
    let first = all.peek()?.0;
    all.take_while(|a| together(first, a.0)).find_map(|&(_, p, need)| can(chunks, perch, reach, p, need, want(p)).map(|(wall, point)| (p, need, wall, point)))
}

/// 差幾個什麼東西
fn short(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, plan: &Draft, from: BlockPos) -> BTreeMap<String, i32> {
    let mut n = BTreeMap::new();
    for (_, p, _) in queue(at, plan, from) {
        let k = kind(wanted(plan, from, p));
        if k != "air" && k != "wheat" { *n.entry(k.to_string()).or_insert(0) += 1; }
    }
    n
}

/// 量地的紀錄：x z 高度 方塊
const GROUND: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/ground.txt");
/// 每一格最上面的地，樹和草不算。跟以前量過的合在一起
pub fn survey(bot: &Client) -> Try<usize> {
    let me = see::block_at(bot.position()?);
    let mut all: BTreeMap<(i32, i32), String> = std::fs::read_to_string(GROUND).unwrap_or_default().lines().filter_map(|l| { let mut w = l.splitn(3, ' '); Some(((w.next()?.parse().ok()?, w.next()?.parse().ok()?), w.next()?.to_string())) }).collect();
    let world = bot.world()?;
    let world = world.read();
    let mut n = 0;
    for x in me.x - 160..=me.x + 160 { for z in me.z - 160..=me.z + 160 {
        if world.get_block_state(BlockPos::new(x, 60, z)).is_none() { continue; }
        let top = (40..130).rev().find_map(|y| world.get_block_state(BlockPos::new(x, y, z)).filter(|&s| {
            let k = BlockKind::from(s).to_str();
            !s.is_air() && (k.ends_with("water") || !s.is_collision_shape_empty() && !["_leaves", "_log", "bee_nest", "bamboo"].iter().any(|e| k.ends_with(e)))
        }).map(|s| (y, BlockKind::from(s).to_str().trim_start_matches("minecraft:").to_string())));
        if let Some((y, k)) = top { all.insert((x, z), format!("{y} {k}")); n += 1; }
    } }
    std::fs::write(GROUND, all.iter().map(|((x, z), s)| format!("{x} {z} {s}\n")).collect::<String>())?;
    Ok(n)
}

/// 裝好的門會擋路。什麼都做不了的時候先拆下來，最後會再裝回去
fn doors(at: impl Fn(BlockPos) -> Option<BlockState>, plan: &Plan, from: BlockPos) -> Vec<BlockPos> {
    plan.iter().filter(|(_, w)| gateway(w) && !skip(w)).map(|(&(x, y, z), w)| (from + BlockPos::new(x, y, z), w)).filter(|(p, w)| at(*p).is_some_and(|s| fits(s, w))).map(|a| a.0).collect()
}

/// 莊園在哪裡、牠的喜好種子、田在不在東邊、有了哪些
const SITE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/estate.txt");
struct Site { from: BlockPos, seed: u32, east: bool, done: Vec<Part> }
impl Site {
    fn load() -> Option<Site> {
        let s = std::fs::read_to_string(SITE).ok()?;
        let w: Vec<&str> = s.split_whitespace().collect();
        let n = |i: usize| w.get(i)?.parse::<i32>().ok();
        Some(Site { from: BlockPos::new(n(0)?, n(1)?, n(2)?), seed: n(3)? as u32, east: n(4)? == 1, done: w[5..].iter().filter_map(|p| Part::named(p)).collect() })
    }
    /// 整理好的設計圖
    fn draft(&self) -> Draft { self.plan().into() }
    fn save(&self) -> std::io::Result<()> { std::fs::write(SITE, format!("{} {} {} {} {} {}\n", self.from.x, self.from.y, self.from.z, self.seed, self.east as i32, self.done.iter().map(|p| p.name()).collect::<Vec<_>>().join(" "))) }
    /// 田的底土算泥土，翻土是 farm.rs 的事。籬笆照量好的地形圍，設計圖上那個是平的
    fn plan(&self) -> Plan {
        let rails = if self.done.contains(&Part::Fence) { rails() } else { Build::new() };
        let done: Vec<Part> = self.done.iter().copied().filter(|p| rails.is_empty() || *p != Part::Fence).collect();
        let mut b = estate::design(&Taste::new(self.seed, self.east), &done);
        // 加蓋二樓以後，舊屋頂超出新圖的那圈要拆掉。真的發生過：舊屋簷留在牆上，擋住往上墊的路，二樓西邊的牆一直蓋不了
        if done.contains(&Part::Upper) {
            let low: Vec<Part> = done.iter().copied().filter(|p| *p != Part::Upper).collect();
            for (at, w) in estate::design(&Taste::new(self.seed, self.east), &low) { if at.1 >= 3 && !skip(&w) && kind(&w) != "air" && !b.contains_key(&at) { b.insert(at, "air".into()); } }
        }
        for w in b.values_mut().filter(|w| kind(w) == "farmland") { *w = "dirt".into(); }
        b.extend(rails);
        b
    }
}
/// 外圍籬笆照地形算好的每一格，存起來才不會每次算得不一樣。一行是「x y z 方塊」
const RAILS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/rails.txt");
fn rails() -> Build {
    std::fs::read_to_string(RAILS).unwrap_or_default().lines().filter_map(|l| { let mut w = l.splitn(4, ' '); let mut n = || w.next()?.parse::<i32>().ok(); Some(((n()?, n()?, n()?), w.next()?.to_string())) }).collect()
}
/// 這一格的地面和水面最上面那塊有多高。樹、草、籬笆這些不算地
fn ground(at: impl Fn(BlockPos) -> Option<BlockState>, x: i32, z: i32, y: i32) -> Option<(i32, i32)> {
    let mut water = None;
    for y in (y - 12..=y + 12).rev() {
        let s = at(BlockPos::new(x, y, z))?;
        let k = BlockKind::from(s).to_str();
        if crate::go::wet(s) { water = water.or(Some(y)); continue; }
        if (s.is_collision_shape_full() || k.ends_with("farmland")) && !k.ends_with("_leaves") && !k.ends_with("_log") { return Some((y, water.unwrap_or(y))); }
    }
    None
}
/// 照現在的地形算出籬笆，記下來
fn fence_off(bot: &Client, site: &Site) -> Try<bool> {
    let all = {
        let world = bot.world()?;
        let world = world.read();
        estate::rails(&Taste::new(site.seed, site.east), |x, z| ground(|p| world.get_block_state(p), site.from.x + x, site.from.z + z, site.from.y).map(|(a, b)| (a - site.from.y, b - site.from.y)))
    };
    let Some(all) = all else { return Ok(false) };
    std::fs::write(RAILS, all.iter().map(|((x, y, z), w)| format!("{x} {y} {z} {w}\n")).collect::<String>())?;
    Ok(true)
}
/// 外圍籬笆的門，沒蓋籬笆就是空的
pub fn posterns() -> Vec<BlockPos> {
    let Some(site) = Site::load().filter(|s| s.done.contains(&Part::Fence)) else { return vec![] };
    rails().into_iter().filter(|(_, w)| kind(w) == "oak_fence_gate").map(|((x, y, z), _)| site.from + BlockPos::new(x, y, z)).collect()
}
/// 圍在外圍籬笆裡面嗎
pub fn enclosed(p: BlockPos) -> bool { Site::load().filter(|s| s.done.contains(&Part::Fence)).is_some_and(|s| { let d = p - s.from; estate::enclosed((d.x, d.y, d.z)) }) }
/// 門的裡面和外面那一格
fn sides(gate: BlockPos) -> (BlockPos, BlockPos) {
    let all = [gate.north(1), gate.south(1), gate.east(1), gate.west(1)];
    let inner = all.into_iter().find(|&p| enclosed(p)).unwrap_or(all[0]);
    (inner, gate + (gate - inner))
}
/// 門的裡外兩格都站得住才走得過。太遠看不到的先當成可以。
/// 真的發生過：西門外面的地低兩格，門外那格是懸空的，每次都在門前來回走一分鐘
fn usable(at: impl Fn(BlockPos) -> Option<BlockState>, (inner, outer): (BlockPos, BlockPos)) -> bool {
    [inner, outer].into_iter().all(|p| at(p.down(1)).is_none_or(|s| s.is_collision_shape_full()) && [p, p.up(1)].into_iter().all(|q| at(q).is_none_or(|s| s.is_collision_shape_empty())))
}
fn ways(bot: &Client) -> azalea::Result<Vec<BlockPos>> {
    let world = bot.world()?;
    let world = world.read();
    Ok(posterns().into_iter().filter(|&g| usable(|p| world.get_block_state(p), sides(g))).collect())
}
/// 走到 to，一次幾步
async fn reach(bot: &Client, fence: &Fence, to: BlockPos) -> Try {
    for _ in 0..30 {
        if see::block_at(bot.position()?) == to { return Ok(()); }
        crate::home::guard(bot).await?;
        crate::ranch::toward(bot, fence, to, 8, 0).await?;
    }
    Err("走不到門口".into())
}
/// 外圍籬笆還開著的門，從裡面關好
pub async fn shut(bot: &Client, fence: &Fence) -> Try {
    for gate in posterns() {
        if act::block(bot, gate)?.property::<azalea::block::properties::Open>() != Some(true) { continue; }
        reach(bot, fence, sides(gate).0).await?;
        crate::home::swing(bot, gate, false).await?;
    }
    Ok(())
}
/// 人在籬笆裡面就從最近的門出去，門會關好。AI 自己走路的時候不會開門，所以要先出去
pub async fn go_out(bot: &Client, fence: &Fence) -> Try { let me = see::block_at(bot.position()?); go_out_to(bot, fence, me).await }
/// 走過去最順的門排前面。真的發生過：廣場在南邊，卻從最近的北門出去，繞不過籬笆，547 件都說站不到
fn on_the_way(mut all: Vec<BlockPos>, me: BlockPos, to: BlockPos) -> Vec<BlockPos> {
    let far = |a: BlockPos, b: BlockPos| ((a - b).length_squared() as f64).sqrt();
    all.sort_by(|a, b| (far(me, *a) + far(*a, to)).total_cmp(&(far(me, *b) + far(*b, to))));
    all
}
/// 要去的地方和現在的位置，一個在外圍籬笆裡、一個在外面的話，就走門過去
pub async fn pass(bot: &Client, fence: &Fence, to: BlockPos) -> Try {
    match (enclosed(see::block_at(bot.position()?)), enclosed(to)) { (true, false) => go_out_to(bot, fence, to).await, (false, true) => go_in(bot, fence).await, _ => Ok(()) }
}
/// 要去外面的 to，從順路的門出去
async fn go_out_to(bot: &Client, fence: &Fence, to: BlockPos) -> Try {
    let me = see::block_at(bot.position()?);
    let all = on_the_way(ways(bot)?, me, to);
    if !enclosed(me) || all.is_empty() { return Ok(()); }
    let mut why = Err("沒有門".into());
    for gate in all.into_iter().take(4) { why = reach(bot, fence, sides(gate).1).await; if why.is_ok() { break; } }
    why
}
/// 從外面最近的門走進來
async fn go_in(bot: &Client, fence: &Fence) -> Try {
    let me = see::block_at(bot.position()?);
    let mut all = ways(bot)?;
    all.sort_by_key(|p| (*p - me).length_squared());
    let mut why = Err("沒有門".into());
    for gate in all.into_iter().take(4) { why = reach(bot, fence, sides(gate).0).await; if why.is_ok() { break; } }
    why
}
/// 每一塊大田中間那格水的位置，決定要開田了才有
pub fn fields() -> Vec<BlockPos> {
    let Some(site) = Site::load() else { return vec![] };
    let t = Taste::new(site.seed, site.east);
    [Part::Field, Part::Field2, Part::Farms].into_iter().filter(|p| site.done.contains(p)).flat_map(|p| estate::design(&t, &[p])).filter(|(_, w)| kind(w) == "water").map(|((x, y, z), _)| site.from + BlockPos::new(x, y, z)).collect()
}
/// 噴水池蓋好了、還沒有水的話，倒在哪一格
pub fn fountain(bot: &Client) -> azalea::Result<Option<BlockPos>> {
    let Some(site) = Site::load().filter(|s| s.done.contains(&Part::Plaza)) else { return Ok(None) };
    let all = estate::design(&Taste::new(site.seed, site.east), &[Part::Plaza]);
    let of = |c: &(i32, i32, i32)| act::block(bot, site.from + BlockPos::new(c.0, c.1, c.2));
    let water: Vec<_> = all.iter().filter(|(_, w)| kind(w) == "water").map(|a| *a.0).collect();
    let mut wet = false;
    for c in &water {
        wet |= crate::go::wet(of(c)?);
        // 四周和底下都是實心的，水才不會流掉
        for (x, y, z) in [(1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, -1, 0)] { let n = (c.0 + x, c.1 + y, c.2 + z); if !water.contains(&n) && !of(&n)?.is_collision_shape_full() { return Ok(None); } }
    }
    Ok(water.iter().max().filter(|_| !wet).map(|c| site.from + BlockPos::new(c.0, c.1, c.2)))
}
fn item(want: &str) -> Option<ItemKind> { kind(want).parse().ok() }
fn have(bot: &Client, k: ItemKind) -> azalea::Result<i32> { act::count(bot, &vec![k].into()) }

/// 新家的分類箱，一層六個，還沒放好的是 None。離新家太遠，或一個都還沒有，就是沒有
pub fn boxes(bot: &Client) -> Try<Option<Vec<Option<BlockPos>>>> {
    let Some(site) = Site::load() else { return Ok(None) };
    let all: Vec<BlockPos> = estate::shelves(&Taste::new(site.seed, site.east)).into_iter().map(|(x, y, z)| site.from + BlockPos::new(x + estate::CORE.0, y, z + estate::CORE.1)).collect();
    let d = see::block_at(bot.position()?) - all[0];
    if d.x.abs().max(d.z.abs()) > 16 { return Ok(None); }
    let mut found = vec![];
    for p in all { let s = act::block(bot, p)?; let k = BlockKind::from(s); found.push((k == BlockKind::Chest || k == BlockKind::Barrel).then_some(p)); }
    Ok(found.iter().any(|p| p.is_some()).then_some(found))
}
/// 蓋到一半還缺的方塊名字，這些不能收進箱子
pub fn missing(bot: &Client) -> HashSet<String> {
    Site::load().map(|site| short(|p| bot.world().ok()?.read().get_block_state(p), &site.draft(), site.from).into_keys().collect()).unwrap_or_default()
}

/// 要去的地方和現在的位置，一個在新家裡、一個在外面的話，就從大門走過去，門會關好。回傳有沒有過門
pub async fn cross(bot: &Client, to: BlockPos) -> Try<bool> {
    let Some(site) = Site::load().filter(|s| s.done.contains(&Part::House)) else { return Ok(false) };
    let t = Taste::new(site.seed, site.east);
    let inside = |p: BlockPos| { let d = p - site.from; estate::indoors(&t, (d.x, d.y, d.z)) };
    let out = inside(see::block_at(bot.position()?));
    if out == inside(to) { return Ok(false); }
    let (x, y, z) = estate::entry(&t);
    let door = site.from + BlockPos::new(x, y, z);
    if BlockKind::from(act::block(bot, door)?) != BlockKind::OakDoor && out { return Ok(false); } // 沒有門，直接走就好
    println!("{}", if out { "出新家的門" } else { "進新家的門" });
    let way = if out { [door.north(1), door, door.south(1), door.south(2)] } else { [door.south(1), door, door.north(1), door.north(2)] };
    crate::go::travel(bot, way[0], true).await?;
    crate::home::swing(bot, door, true).await?;
    for p in way {
        crate::home::guard(bot).await?;
        // 真的發生過：自己把工作台放在門口，出不了門。別人的箱子不拆
        for q in [p.up(1), p] {
            let s = act::block(bot, q)?;
            if p == door || s.is_collision_shape_empty() || crate::home::holds(s) { continue; }
            println!("        門口有 {}，挖開", BlockKind::from(s).to_str());
            act::break_block(bot, q).await?;
        }
        act::walk(bot, p).await?;
    }
    crate::home::swing(bot, door, false).await?;
    Ok(true)
}
/// 在新家裡的話就出門。回傳有沒有出門
pub async fn leave(bot: &Client) -> Try<bool> {
    let Some(site) = Site::load() else { return Ok(false) };
    cross(bot, site.from).await
}

/// 已經決定要蓋這樣了嗎
pub fn planned(name: &str) -> bool { Site::load().is_some_and(|s| s.done.iter().any(|p| p.name() == name)) }
/// 傳送門門洞左下角那格
pub fn portal() -> Option<BlockPos> {
    let site = Site::load().filter(|s| s.done.contains(&Part::Portal))?;
    let (x, _, z) = *estate::design(&Taste::new(site.seed, site.east), &[Part::Portal]).keys().find(|k| k.1 == -1)?;
    Some(site.from + BlockPos::new(x, 0, z))
}
/// 養動物的柵欄蓋好了的話，每一格的門在哪裡
pub fn gates(bot: &Client) -> azalea::Result<Vec<BlockPos>> {
    let Some(site) = Site::load().filter(|s| s.done.contains(&Part::Pen)) else { return Ok(vec![]) };
    let mut all = vec![];
    for ((x, y, z), w) in estate::design(&Taste::new(site.seed, site.east), &[Part::Pen]) {
        let p = site.from + BlockPos::new(x, y, z);
        if kind(&w) == "oak_fence_gate" && BlockKind::from(act::block(bot, p)?) == BlockKind::OakFenceGate { all.push(p); }
    }
    Ok(all)
}
/// 養動物的柵欄圍住的範圍，[x 小, z 小, x 大, z 大]，還沒蓋也算
pub fn pen() -> Option<[i32; 4]> {
    let site = Site::load()?;
    let all: Vec<(i32, i32)> = estate::design(&Taste::new(site.seed, site.east), &[Part::Pen]).into_keys().map(|(x, _, z)| (x + site.from.x, z + site.from.z)).collect();
    Some([all.iter().map(|p| p.0).min()?, all.iter().map(|p| p.1).min()?, all.iter().map(|p| p.0).max()?, all.iter().map(|p| p.1).max()?])
}
/// 領地裡現在沒蓋東西、以後整個帝國也不蓋的地方，離那些東西至少 far 格。給種樹用
pub fn vacant(far: i32) -> Vec<(i32, i32)> {
    let Some(site) = Site::load() else { return vec![] };
    let used: HashSet<(i32, i32)> = estate::design(&Taste::new(site.seed, site.east), &PARTS).into_keys().chain(site.plan().into_keys()).map(|(x, _, z)| (x, z))
        // 貼著高的建築和田裡的樹本來就會被砍掉
        .chain(site.draft().woods.into_iter().map(|w| w.0)).map(|(x, z)| (x + site.from.x, z + site.from.z)).collect();
    let mut all: Vec<(i32, i32)> = claim::load().into_iter().flat_map(|a| (a[0]..=a[3]).flat_map(move |x| (a[2]..=a[5]).map(move |z| (x, z)))).collect();
    all.sort();
    all.dedup();
    // 真的發生過：把畜欄裡面當成空地，挑了兩個種樹的位置，一直走不進去
    if let Some(p) = pen() { all.retain(|&(x, z)| x < p[0] || z < p[1] || x > p[2] || z > p[3]); }
    all.retain(|&(x, z)| (-far + 1..far).all(|a| (-far + 1..far).all(|b| !used.contains(&(x + a, z + b)))));
    all
}
/// 主屋蓋好了的話，大門在哪裡
pub fn door() -> Option<BlockPos> {
    let site = Site::load().filter(|s| s.done.contains(&Part::House))?;
    let (x, y, z) = estate::entry(&Taste::new(site.seed, site.east));
    Some(site.from + BlockPos::new(x, y, z))
}
/// 新家的工作台，在分類箱西邊兩格
pub fn table() -> Option<BlockPos> {
    let site = Site::load().filter(|s| s.done.contains(&Part::House))?;
    let (x, y, z) = estate::boxes(&Taste::new(site.seed, site.east))[0];
    Some(site.from + BlockPos::new(x + estate::CORE.0 - 2, y, z + estate::CORE.1))
}
pub fn indoors(p: BlockPos) -> bool {
    Site::load().filter(|s| s.done.contains(&Part::House)).is_some_and(|s| { let d = p - s.from; estate::indoors(&Taste::new(s.seed, s.east), (d.x, d.y, d.z)) })
}

/// 上次離開時還差幾件，用來看出房子有沒有被弄壞
const LEFT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/left.txt");
/// 不知道去哪裡拿原料的，缺了也算蓋好，有了再補
fn rare(k: &str) -> bool { !crate::stock::common(k) }
/// 差這麼多塊以內就可以蓋下一樣
const FEW: i32 = 8;
/// 加上 p 以後會動到的方塊，全部都在領地裡嗎
fn within(site: &Site, p: Part, claims: &[Area]) -> bool {
    changes(site, &[p]).into_iter().all(|(x, y, z)| claims.iter().any(|a| claim::has(a, (x + site.from.x, y + site.from.y, z + site.from.z))))
}
/// 加上 more 以後會動到哪幾格
fn changes(site: &Site, more: &[Part]) -> Vec<(i32, i32, i32)> {
    let (t, old) = (Taste::new(site.seed, site.east), site.plan());
    let new = estate::design(&t, &site.done.iter().chain(more).copied().collect::<Vec<_>>());
    new.into_iter().filter(|(k, v)| old.get(k) != Some(v)).map(|a| a.0).collect()
}
/// 自己的領地
pub struct Land {
    claim: [i32; 6],
    /// 全部的領地。claim 是最早的那塊，家和田都在裡面
    all: Vec<Area>,
    /// 自己蓋的東西，不算別人家
    pub mine: HashSet<BlockPos>,
    /// 蓋了東西或以後要蓋的地方，連旁邊一格，不拿來種田
    taken: HashSet<(i32, i32)>,
}
impl Land {
    fn new(site: &Site, all: Vec<Area>) -> Option<Land> {
        let claim = *all.first()?;
        let put = |b: Build| b.into_keys().map(|(x, y, z)| site.from + BlockPos::new(x, y, z)).collect::<Vec<_>>();
        let future = estate::design(&Taste::new(site.seed, site.east), &site.done.iter().copied().chain(PARTS).collect::<Vec<_>>());
        let taken = put(future).into_iter().flat_map(|p| (-1..=1).flat_map(move |a| (-1..=1).map(move |b| (p.x + a, p.z + b)))).collect();
        Some(Land { claim, all, mine: put(site.plan()).into_iter().collect(), taken })
    }
    #[cfg(test)]
    pub fn plain(claim: [i32; 6]) -> Land { Land { claim, all: vec![claim], mine: HashSet::new(), taken: HashSet::new() } }
    /// 在領地裡，也沒有要蓋東西
    pub fn free(&self, p: BlockPos) -> bool {
        let c = self.claim;
        (c[0]..=c[3]).contains(&p.x) && (c[1] + 1..=c[4]).contains(&p.y) && (c[2]..=c[5]).contains(&p.z) && !self.taken.contains(&(p.x, p.z))
    }
    /// 蓋了東西或以後要蓋的地方
    pub fn taken(&self, p: BlockPos) -> bool { self.taken.contains(&(p.x, p.z)) }
    /// 在領地裡
    pub fn holds(&self, p: BlockPos) -> bool { self.all.iter().any(|a| claim::has(a, (p.x, p.y, p.z))) }
    /// 領地裡，或離得太近：放在這裡的工作台和熔爐，離自己的籬笆不到 5 格，會被當成別人的不敢用。手再伸長一格
    pub fn close(&self, p: BlockPos) -> bool {
        let r = see::HOME + 2;
        self.all.iter().any(|c| (c[0] - r..=c[3] + r).contains(&p.x) && (c[2] - r..=c[5] + r).contains(&p.z))
    }
    /// 每隔 step 格挑一個點，y 是大門外面的高度，用來把整塊領地看一遍
    pub fn spots(&self, step: i32) -> Vec<BlockPos> {
        let (c, y) = (self.claim, if self.mine.is_empty() { None } else { door() }.map_or((self.claim[1] + self.claim[4]) / 2, |d| d.y - 1));
        let along = |a: i32, b: i32| (0..=(b - a) / step).map(move |n| (a + step / 2 + n * step).min(b));
        along(c[0], c[3]).flat_map(|x| along(c[2], c[5]).map(move |z| BlockPos::new(x, y, z))).collect()
    }
    pub fn far(&self, p: BlockPos) -> i32 { (p.x - (self.claim[0] + self.claim[3]) / 2).abs().max((p.z - (self.claim[2] + self.claim[5]) / 2).abs()) }
}
pub fn land() -> Option<Land> { Land::new(&Site::load()?, claim::load()) }
fn gone(bot: &Client, site: &Site) -> azalea::Result<BTreeMap<String, i32>> {
    let world = bot.world()?;
    let world = world.read();
    Ok(short(|p| world.get_block_state(p), &site.draft(), site.from))
}
/// 正在蓋的這一樣還要放哪些，照順序，不管身上有沒有。試過做不到的不算；沒有新家就是空的
pub fn todo_now(bot: &Client) -> azalea::Result<Vec<String>> {
    let Some(site) = Site::load() else { return Ok(vec![]) };
    let (plan, world) = (site.draft(), bot.world()?);
    let world = world.read();
    let all = queue(|p| world.get_block_state(p), &plan, site.from);
    Ok(all.into_iter().filter(|a| !given(a.1)).map(|a| kind(wanted(&plan, site.from, a.1)).to_string()).filter(|k| k != "air" && k != "wheat").collect())
}
/// 上一樣蓋好了的話，挑下一樣記下來。超出領地就先把地畫起來，畫不了就挑別的。回傳名字和為什麼
pub async fn plan_next(bot: &Client) -> Try<Option<(&'static str, &'static str)>> {
    let Some(mut site) = Site::load() else { return Ok(None) };
    // 有些地方還沒載入的話看不出來有沒有蓋好，下次再說
    { let (plan, world) = (site.plan(), bot.world()?); let world = world.read(); if plan.keys().any(|&(x, y, z)| world.get_block_state(site.from + BlockPos::new(x, y, z)).is_none()) { return Ok(None); } }
    // 只差幾塊鋪不到的也算蓋好，以後每次回家還是會再試。這場試過兩趟都做不到的也不等
    if todo_now(bot)?.iter().filter(|k| !rare(k)).count() > FEW as usize { return Ok(None); }
    if claim::load().is_empty() { return Err("不知道領地多大，不加蓋".into()); }
    let t = Taste::new(site.seed, site.east);
    let life = Life { food: act::count(bot, &act::food())?, gems: have(bot, ItemKind::Diamond)?, died: false };
    // 黑曜石夠做一整個門才開始蓋
    let rock = have(bot, ItemKind::Obsidian)? + crate::boxes::holds("obsidian") >= crate::nether::FRAME;
    let ok = |p: Part| p != Part::Portal || rock;
    let Some((want, _)) = estate::wish_from(&t, &site.done, life, ok) else { return Ok(None) };
    if !within(&site, want, &claim::load()) {
        println!("        想加{}，要先畫領地", want.name());
        let whole: Vec<_> = estate::design(&t, &PARTS).into_keys().collect();
        if let Err(e) = claim::cover(bot, site.from, &whole, &changes(&site, &[want])).await { println!("        領地沒畫成：{e}"); }
    }
    let claims = claim::load();
    let Some((p, why)) = estate::wish_from(&t, &site.done, life, |p| ok(p) && within(&site, p, &claims)) else { return Ok(None) };
    if p == Part::Fence && !fence_off(bot, &site)? { return Ok(None); } // 四周還沒全部看到，下次回家再說
    site.done.push(p);
    site.save()?;
    remember(bot)?;
    Ok(Some((p.name(), why)))
}
/// 這一場試過做不到的，和試了幾趟。門的兩邊都站不到，或一趟試了 4 次還是不行才算；缺材料的不算
static GIVEN: Mutex<BTreeMap<(i32, i32, i32), u32>> = Mutex::new(BTreeMap::new());
/// 兩趟都做不到就先不再試。真的發生過：同樣四塊每次回家都試，一次白花半分鐘
fn given(p: BlockPos) -> bool { GIVEN.lock().unwrap().get(&(p.x, p.y, p.z)).is_some_and(|&n| n >= 2) }
/// 這趟有做成東西，之前放不了的可能就放得了，全部重新數。真的發生過：牆缺木頭沒蓋好，屋頂的樓梯放不了，兩趟就會永遠不蓋屋頂
fn give_up(g: &mut BTreeMap<(i32, i32, i32), u32>, did: usize, all: HashSet<BlockPos>) {
    if did > 0 { g.clear(); }
    for p in all { *g.entry((p.x, p.y, p.z)).or_insert(0) += 1; }
}
/// 有沒有現在就能做的：要清掉的，或身上有材料可以放的
pub fn ready(bot: &Client) -> Try<bool> {
    let Some(site) = Site::load() else { return Ok(false) };
    let plan = site.draft();
    let all = { let world = bot.world()?; let world = world.read(); queue(|p| world.get_block_state(p), &plan, site.from) };
    for (_, p, need) in all.into_iter().filter(|a| !given(a.1)) {
        if need == Need::Clear || item(wanted(&plan, site.from, p)).is_some_and(|i| have(bot, i).is_ok_and(|n| n > 0)) { return Ok(true); }
    }
    Ok(false)
}
/// 記下現在還差幾件，下次回家少得更多就是被弄壞了
pub fn remember(bot: &Client) -> Try { let Some(site) = Site::load() else { return Ok(()) }; let n: i32 = gone(bot, &site)?.values().sum(); Ok(std::fs::write(LEFT, format!("{n}\n"))?) }
/// 連續幾次一進來就看到少了一大片
const GHOST: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/ghost.txt");
/// 上次差 last 件，現在差 now 件，已經懷疑過 seen 次：要相信嗎。一次少兩百塊以上先不信，重連三次還是一樣才信
fn believe(last: Option<i32>, now: i32, seen: i32) -> bool { last.is_none_or(|l| now <= l + 200) || seen >= 3 }
/// 看到的跟上次差太多，就離線重連再看，什麼都不動。
/// 真的發生過：重連時伺服器送來以前的地形，她以為家不見了，在自己的小屋裡走進牆壁，血剩 2，差點拆掉自己蓋的
pub async fn trust(bot: &Client) -> Try {
    let Some(site) = Site::load() else { return Ok(()) };
    let last = std::fs::read_to_string(LEFT).ok().and_then(|s| s.trim().parse::<i32>().ok());
    let count = || Try::Ok(gone(bot, &site)?.values().sum::<i32>());
    let mut now = count()?;
    if !believe(last, now, 0) { bot.wait_ticks(60).await; now = count()?; }
    let seen = std::fs::read_to_string(GHOST).ok().and_then(|s| s.trim().parse::<i32>().ok()).unwrap_or(0);
    if !believe(last, now, seen) {
        std::fs::write(GHOST, format!("{}\n", seen + 1))?;
        println!("        一下子少了 {} 塊，可能是伺服器送來舊的畫面，什麼都不動，重連再看（第 {} 次）", now - last.unwrap_or(0), seen + 1);
        std::process::exit(1);
    }
    if seen > 0 { let _ = std::fs::remove_file(GHOST); if believe(last, now, 0) { println!("        家還在，剛才是舊的畫面"); } }
    Ok(())
}
/// 房子跟上次離開時一樣嗎，有變就講出來
pub async fn inspect(bot: &Client) -> Try {
    trust(bot).await?;
    let Some(site) = Site::load() else { return Ok(()) };
    let last = std::fs::read_to_string(LEFT).ok().and_then(|s| s.trim().parse::<i32>().ok());
    let count = || Try::Ok(gone(bot, &site)?.values().sum::<i32>());
    let mut now = count()?;
    // 可能只是還沒收到，等 3 秒再看一次才算數
    if last.is_some_and(|l| now > l) { bot.wait_ticks(60).await; now = count()?; }
    let (taller, changed) = {
        let (plan, world) = (site.draft(), bot.world()?);
        let world = world.read();
        looks(|p| world.get_block_state(p), &plan, &Taste::new(site.seed, site.east), site.from)
    };
    crate::manor::react(bot, last.map_or(0, |l| (now - l).max(0)) as usize, taller, changed);
    remember(bot)
}
/// 主屋上面多蓋了幾格高，和有幾塊是別人放的。長出來的樹不算，煙囪在屋子外面也不算
fn looks(at: impl Fn(BlockPos) -> Option<BlockState>, plan: &Draft, t: &Taste, from: BlockPos) -> (i32, usize) {
    let mut roof: HashMap<(i32, i32), i32> = HashMap::new();
    for (&(x, y, z), w) in &plan.plan { if w != "air" && estate::indoors(t, (x, 0, z)) { let top = roof.entry((x, z)).or_insert(y); *top = y.max(*top); } }
    let there = |x: i32, y: i32, z: i32| at(from + BlockPos::new(x, y, z)).is_some_and(|s| !s.is_air() && !s.is_collision_shape_empty() && !BlockKind::from(s).to_str().ends_with("_log") && !BlockKind::from(s).to_str().ends_with("_leaves"));
    let taller = roof.iter().map(|(&(x, z), &y)| (1..=40).take_while(|&n| there(x, y + n, z)).count()).max().unwrap_or(0) as i32;
    let ours = &plan.ours;
    (taller, plan.iter().filter(|(_, w)| !skip(w)).filter(|(k, w)| at(from + BlockPos::new(k.0, k.1, k.2)).is_some_and(|s| foreign(s, w, ours))).count())
}

/// 接下來想加什麼，記下來，印出還缺什麼材料
pub async fn choose(bot: &Client) -> Try {
    if let Some((what, why)) = plan_next(bot).await? { println!("  想加：{what}。{why}"); }
    let site = Site::load().ok_or("還沒選地")?;
    let need = short(|p| bot.world().ok()?.read().get_block_state(p), &site.draft(), site.from);
    for (k, n) in need { println!("  要 {k} {n} 個，身上有 {}", item(&k).map_or(Ok(0), |i| have(bot, i))?); }
    Ok(())
}
/// 用身邊的工作台把 what 做到 want 個
pub async fn make(bot: &Client, what: &str, want: i32) -> Try {
    let k = item(what).ok_or("沒有這種東西")?;
    let me = see::block_at(bot.position()?);
    let table = {
        let world = bot.world()?;
        let world = world.read();
        (-4..=4).flat_map(|x| (-2..=3).flat_map(move |y| (-4..=4).map(move |z| me + BlockPos::new(x, y, z)))).filter(|&p| world.get_block_state(p).is_some_and(|s| BlockKind::from(s) == BlockKind::CraftingTable)).min_by_key(|p| (*p - me).length_squared())
    };
    // 2×2 做得出來的就用背包做，在工作台做這些會拿不到
    let table = if k == ItemKind::Stick || k == ItemKind::Torch || k == ItemKind::CraftingTable || what.ends_with("_planks") { None } else { table };
    let mut miss = 0; // 伺服器慢的時候會沒拿到，最多連續試 4 次
    while have(bot, k)? < want { match act::craft(bot, k, table).await { Ok(()) => miss = 0, Err(e) if miss >= 3 || e.to_string().contains("Missing ingredients") => return Err(e), Err(_) => { miss += 1; bot.wait_ticks(20).await; } } }
    println!("  {what} 有 {} 個", have(bot, k)?);
    Ok(())
}
/// 用身邊的熔爐把沙子燒成玻璃，一次 5 個
pub async fn glass(bot: &Client, want: i32) -> Try {
    while have(bot, ItemKind::Glass)? < want {
        let me = see::block_at(bot.position()?);
        let w = see::look(bot, &Fence::default())?;
        // 直接看身邊的方塊。用地圖找的話，屋子裡會找不到
        let near: Vec<BlockPos> = {
            let world = bot.world()?;
            let world = world.read();
            (-4..=4).flat_map(|x| (-2..=2).flat_map(move |y| (-4..=4).map(move |z| me + BlockPos::new(x, y, z)))).filter(|&p| world.get_block_state(p).is_some_and(|s| BlockKind::from(s) == BlockKind::Furnace)).collect()
        };
        let at = near.iter().copied().find(|&p| act::aim(bot, p, false).is_ok_and(|a| a.is_some())).ok_or(if near.is_empty() { "附近沒有熔爐" } else { "點不到熔爐" })?;
        let n = (want - have(bot, ItemKind::Glass)?).min(5);
        act::burn(bot, &w, me, at, vec![ItemKind::Sand].into(), ItemKind::Glass, n).await?;
    }
    println!("  玻璃有 {} 個", have(bot, ItemKind::Glass)?);
    Ok(())
}
/// 走到定點最多差 0.11 格，所以算的時候手短一點。真的發生過：剛好搆不到，同一片樹葉每次回家都試 4 次
const SLACK: f64 = 0.15;
/// 照圖蓋，最多蓋 secs 秒。回傳還剩幾件事
pub async fn work(bot: &Client, secs: u64) -> Try<usize> {
    let site = Site::load().ok_or("還沒選地")?;
    let plan = site.draft();
    let from = site.from;
    let farms = crate::farm::load();
    let fence = Fence { lit: crate::light::load(), farms, ..Default::default() };
    // 趁還在工作台旁邊，先做一個空水桶
    let sunk = { let world = bot.world()?; let world = world.read(); !springs(|p| world.get_block_state(p), &plan, from).is_empty() };
    if sunk && act::count(bot, &ItemKind::Bucket.into())? == 0 && act::count(bot, &ItemKind::IronIngot.into())? >= 3 && let Err(e) = make(bot, "bucket", 1).await { println!("        空水桶沒做成：{e}"); }
    let begin = std::time::Instant::now();
    let want = |p: BlockPos| wanted(&plan, from, p).to_string();
    let (mut tried, mut drains) = (None, 0); // 做到第幾件、人在哪一邊的時候試過撈水，和撈了幾次
    // 在屋子裡面嗎，在外圍籬笆裡面嗎
    let (t, fenced) = (Taste::new(site.seed, site.east), !posterns().is_empty());
    let side = |p: BlockPos| { let d = p - from; let d = (d.x, d.y, d.z); (estate::indoors(&t, d), fenced && estate::enclosed(d)) };
    let (mut bad, mut fails): (HashSet<(Perch, BlockPos)>, HashMap<BlockPos, i32>) = Default::default();
    let (mut did, mut open, mut moves) = (0, false, 0);
    // 現在放不到、先跳過的。有進展以後再回頭試
    let (mut later, mut since): (HashSet<BlockPos>, i32) = (HashSet::new(), 0);
    loop {
        crate::home::guard(bot).await?;
        let me = see::block_at(bot.position()?);
        let reach = bot.attributes()?.block_interaction_range.calculate() - SLACK;
        // 沒有材料的先跳過，試了好幾次都不行的也跳過
        let own: HashSet<String> = { let mut all = HashSet::new(); for w in plan.values().map(|w| w.as_str()).chain(["dirt"]) { let k = kind(w).to_string(); if !all.contains(&k) && let Some(i) = item(w) && have(bot, i)? > 0 { all.insert(k); } } all };
        let (total, perch) = {
            let world = bot.world()?;
            let world = world.read();
            let at = |p: BlockPos| world.get_block_state(p);
            let all = queue(at, &plan, from);
            let mut left = stage(all.iter().filter(|(_, p, need)| !later.contains(p) && !given(*p) && fails.get(p).is_none_or(|&n| n < 4) && (*need == Need::Clear || own.contains(kind(&want(*p))))).copied().collect());
            nearest(&plan, from, me, &mut left);
            (all.len(), if moves < 6 && left.iter().all(|a| side(a.0) != side(me)) { Err(left) } else { match next(&world.chunks, &plan, from, me, &left, reach, &bad) { Ok(p) => Ok((p, left)), Err(seen) => { left.retain(|a| seen.contains(&a.0)); Err(left) } } })
        };
        if begin.elapsed().as_secs() >= secs { println!("        時間到，做了 {did} 件，還剩 {total} 件"); return Ok(total); }
        if !act::menace(bot, act::WARY)?.is_empty() { println!("        有精英怪，先不蓋了，做了 {did} 件"); return Ok(total); }
        // 真的發生過：在屋子裡試過一次走不到，出了門也沒有再試
        if sunk && tried != Some((did, side(me))) && drains < 6 {
            tried = Some((did, side(me)));
            let w = { let world = bot.world()?; let world = world.read(); springs(|p| world.get_block_state(p), &plan, from).first().copied() };
            if let Some(w) = w { match drain(bot, &fence, w).await {
                Ok(true) => { drains += 1; later.clear(); bad.clear(); continue; }
                Ok(false) => {}
                Err(e) => { println!("        撈水：{e}"); drains += 1; }
            } }
        }
        // 先確定真的走得到，走不到就換地方站，不用走過去才知道
        if let Ok((perch, _)) = &perch && crate::nether::apart(me, perch.base) <= 8 {
            let way = { let world = bot.world()?; let world = world.read(); crate::go::route(|p| world.get_block_state(p), &fence, &posterns(), me, perch.base, 0) };
            if way.is_none() { bad.insert(lost(perch.base)); continue; }
        }
        let (perch, left) = match perch { Ok(p) => p, Err(left) => {
            if !left.is_empty() {
                println!("        先跳過 {} 件：{}", left.len(), left.iter().take(6).map(|(p, n)| format!("{n:?} {} {} {} {}", p.x, p.y, p.z, kind(&want(*p)))).collect::<Vec<_>>().join("、"));
                later.extend(left.into_iter().map(|a| a.0));
                continue;
            }
            // 人在高處，走不到別的地方：往下挖回地面，拆到自己房子的話之後會補
            if me.y > from.y + 2 && !earth(act::block(bot, me.down(1))?) {
                println!("        在高處 {} {} {}，先下去", me.x, me.y, me.z);
                for _ in 0..12 { if see::block_at(bot.position()?).y <= from.y { break; } act::down(bot).await?; }
                later.clear();
                continue;
            }
            if !later.is_empty() && did > since { (since, moves) = (did, 0); later.clear(); bad.clear(); continue; }
            // 剩的在大門或外圍籬笆的另一邊，就走過去；都不行的話，可能被自己蓋的東西圍住了，傳送回家再試
            if !later.is_empty() && moves < 6 {
                let k = moves % 3;
                moves += 1;
                let went = if k == 0 && later.iter().any(|&p| side(p).0 != side(me).0) && let Some(door) = door() && BlockKind::from(act::block(bot, door)?) == BlockKind::OakDoor {
                    cross(bot, if indoors(me) { door.south(2) } else { door.north(2) }).await?
                } else if k == 1 && !side(me).0 && later.iter().any(|&p| side(p).1 != side(me).1) {
                    let to = later.iter().copied().filter(|&p| side(p).1 != side(me).1).min_by_key(|p| (*p - me).length_squared()).unwrap_or(me);
                    if let Err(e) = if enclosed(me) { go_out_to(bot, &fence, to).await } else { go_in(bot, &fence).await } { println!("        {e}"); }
                    true
                } else { k == 2 && crate::go::retreat(bot).await? };
                if went { later.clear(); bad.clear(); }
                continue;
            }
            // 大門還沒裝的時候，門擋住就先拆
            let shut = { let world = bot.world()?; let world = world.read(); doors(|p| world.get_block_state(p), &plan, from) };
            let walk = match door() { Some(d) => BlockKind::from(act::block(bot, d)?) == BlockKind::OakDoor, None => false };
            // 城裡小屋的門可以拆，家裡的大門和柵欄門不行
            let shut: Vec<BlockPos> = shut.into_iter().filter(|&p| { let d = p - from; !walk || !estate::enclosed((d.x, d.y, d.z)) && !posterns().contains(&p) }).collect();
            if !later.is_empty() && !open && !shut.is_empty() { open = true; later.clear(); for p in shut { if let Err(e) = act::break_block(bot, p).await { println!("        門拆不下來：{e}"); } } continue; }
            give_up(&mut GIVEN.lock().unwrap(), did as usize, later.iter().copied().chain(fails.iter().filter(|f| *f.1 >= 4).map(|f| *f.0)).collect());
            println!("        能做的都做了，做了 {did} 件，還剩 {total} 件");
            for (p, need) in queue(|p| bot.world().ok()?.read().get_block_state(p), &plan, from).into_iter().take(8).map(|a| (a.1, a.2)) { println!("          還沒做：{need:?} {} {} {} {}，試了 {} 次", p.x, p.y, p.z, want(p), fails.get(&p).unwrap_or(&0)); }
            return Ok(total);
        } };
        let before = did;
        let went = async {
            // 遠的先走到附近
            for _ in 0..30 { if crate::nether::apart(see::block_at(bot.position()?), perch.base) <= 8 { break; } crate::home::guard(bot).await?; crate::ranch::toward(bot, &fence, perch.base, 8, 2).await?; }
            crate::home::stand(bot, &fence, perch.base).await?;
            for _ in 0..perch.high { act::up(bot).await?; }
            Try::Ok(())
        }.await;
        if let Err(e) = &went { println!("        站不到 {:?}：{e}", perch.feet()); bad.insert(lost(perch.base)); }
        let mut all = queue(|p| bot.world().ok()?.read().get_block_state(p), &plan, from);
        // 站在同一個地方，做得到的一直做
        while went.is_ok() && see::block_at(bot.position()?) == perch.feet() {
            if act::close(bot)?.is_some() { break; }
            let own: HashSet<String> = own.iter().filter(|k| item(k).is_some_and(|i| have(bot, i).is_ok_and(|n| n > 0))).cloned().collect();
            let job = job(&bot.world()?.read().chunks, &plan, from, &all, perch, reach, |p, need, w| !later.contains(&p) && !given(p) && !bad.contains(&(perch, p)) && fails.get(&p).is_none_or(|&n| n < 4) && (need == Need::Clear || own.contains(kind(w))));
            let Some((p, need, wall, point)) = job else { break };
            let what = want(p);
            if need == Need::Clear { if let Err(e) = act::break_block(bot, p).await { println!("        拆不掉 {p:?}：{e}"); *fails.entry(p).or_insert(0) += 1; bad.insert((perch, p)); } else { did += 1; } refresh(&mut all, |p| bot.world().ok()?.read().get_block_state(p), &plan, from, p); continue; }
            bot.hold(item(&what).ok_or("沒有這種東西")?)?;
            act::face(bot, point).await?;
            bot.block_interact(wall);
            let mut ok = false;
            for _ in 0..12 { bot.wait_ticks(1).await; if fits(act::block(bot, p)?, &what) { ok = true; break; } }
            refresh(&mut all, |p| bot.world().ok()?.read().get_block_state(p), &plan, from, p);
            if ok { did += 1; } else {
                *fails.entry(p).or_insert(0) += 1;
                bad.insert((perch, p)); // 換個地方站再試
                println!("        {p:?} 要 {what}，結果是 {:?}", act::block(bot, p)?);
            }
        }
        // 從柱子上下來，墊腳的順便收回來
        for _ in 0..perch.high + 2 {
            let y = see::block_at(bot.position()?).y;
            if y <= perch.base.y || (see::block_at(bot.position()?).x, see::block_at(bot.position()?).z) != (perch.base.x, perch.base.z) { break; }
            if let Err(e) = act::down(bot).await { println!("        下不來：{e}"); crate::home::guard(bot).await?; }
        }
        if did == before { for (p, _) in left { bad.insert((perch, p)); } }
        else if did / 50 > before / 50 { println!("        蓋了 {did} 件，還剩 {total} 件，{} 秒", begin.elapsed().as_secs()); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::estate::{self, Part, Taste};
    use azalea::core::position::ChunkPos;
    use azalea::world::{Chunk, PartialChunkStorage};

    /// 一大片草地，地面在 y 69，x 和 z 從 0 到 111
    fn meadow() -> (PartialChunkStorage, ChunkStorage) {
        let (mut near, mut chunks) = (PartialChunkStorage::new(8), ChunkStorage::default());
        for x in 0..7 { for z in 0..7 { near.set(&ChunkPos::new(x, z), Some(Chunk::default()), &mut chunks); } }
        for x in 0..112 { for z in 0..112 { for y in 67..70 { chunks.set_block_state(BlockPos::new(x, y, z), if y == 69 { BlockKind::GrassBlock } else { BlockKind::Dirt }.into()); } } }
        (near, chunks)
    }
    /// 有坡、有池塘、有樹的地。家的四周是平的，跟真的那塊一樣，離得越遠越起伏
    fn hills() -> (PartialChunkStorage, ChunkStorage) {
        let (near, chunks) = meadow();
        let high = |x: i32, z: i32| { let far = ((x - 52).abs().max((z - 50).abs()) - 18).clamp(0, 12) as f64 / 12.; ((((x as f64) / 9.).sin() * 3. + ((z as f64) / 7.).cos() * 2.) * far).round() as i32 };
        for x in 0..112 { for z in 0..112 {
            let top = 69 + high(x, z);
            for y in 60..=top.max(67) { chunks.set_block_state(BlockPos::new(x, y, z), if y > top { BlockKind::Water } else if y == top { BlockKind::GrassBlock } else { BlockKind::Dirt }.into()); }
            for y in top.max(67) + 1..72 { chunks.set_block_state(BlockPos::new(x, y, z), BlockKind::Air.into()); }
        } }
        for (x, z) in [(20, 70), (60, 75), (80, 20), (30, 10), (50, 98), (12, 45)] {
            let top = 69 + high(x, z);
            for y in 1..6 { chunks.set_block_state(BlockPos::new(x, top + y, z), BlockKind::OakLog.into()); }
            for a in -2..=2 { for b in -2..=2 { for y in 4..7 { let p = BlockPos::new(x + a, top + y, z + b); if chunks.get_block_state(p).is_some_and(|s| s.is_air()) { chunks.set_block_state(p, BlockKind::OakLeaves.into()); } } } }
        }
        (near, chunks)
    }
    /// 在模擬裡把設計圖蓋完，跟 work 一樣做不到的先跳過，有進展再回頭試，卡住就傳送回 me 開始的地方。
    /// 回傳做了幾件事、墊了幾格、剩下做不到的
    fn erect(chunks: &ChunkStorage, plan: &Draft, from: BlockPos, me: &mut BlockPos) -> (i32, i32, Vec<(BlockPos, Need)>) {
        let (mut did, mut climbed, mut since, mut lost, home) = (0, 0, usize::MAX, false, *me);
        let bad = HashSet::new();
        let mut later: HashSet<BlockPos> = HashSet::new();
        let mut all = queue(|p| chunks.get_block_state(p), plan, from);
        for _ in 0..50_000 {
            let left = stage(all.iter().filter(|a| !later.contains(&a.1)).copied().collect());
            if left.is_empty() {
                // 門拆了又裝不算有進展
                let more = all.iter().filter(|a| !gateway(wanted(plan, from, a.1))).count();
                if later.is_empty() || more >= since { return (did, climbed, all.into_iter().map(|a| (a.1, a.2)).collect()); }
                since = more;
                later.clear();
                for p in doors(|p| chunks.get_block_state(p), plan, from) { let tall = chunks.get_block_state(p).is_some_and(|s| BlockKind::from(s).to_str().ends_with("_door")); chunks.set_block_state(p, BlockKind::Air.into()); if tall { chunks.set_block_state(p.up(1), BlockKind::Air.into()); } }
                all = queue(|p| chunks.get_block_state(p), plan, from);
                continue;
            }
            let perch = match next(chunks, plan, from, *me, &left, 4.5 - SLACK, &bad) { Ok(p) => p, Err(seen) => {
                if !lost && *me != home { (*me, lost) = (home, true); continue; }
                lost = false;
                later.extend(seen);
                continue;
            } };
            lost = false;
            *me = perch.base;
            climbed += perch.high;
            // 墊腳的方塊真的放上去，才知道會不會擋到或被當成要清的
            for n in 0..perch.high { chunks.set_block_state(perch.base.up(n), BlockKind::Dirt.into()); }
            let mut any = false;
            // 站在同一個地方，做得到的一直做
            loop {
                let Some((p, need, ..)) = job(chunks, plan, from, &all, perch, 4.5 - SLACK, |p, _, _| !later.contains(&p)) else { break };
                let want = wanted(plan, from, p);
                chunks.set_block_state(p, if need == Need::Clear { BlockKind::Air.into() } else { estate::state(want).unwrap() });
                // 底下的土挖掉，上面的草和落葉會跟著掉
                if need == Need::Clear && chunks.get_block_state(p.up(1)).is_some_and(|s| ["leaf_litter", "short_grass", "tall_grass", "wheat", "cornflower", "dandelion", "poppy"].contains(&BlockKind::from(s).to_str().trim_start_matches("minecraft:"))) { chunks.set_block_state(p.up(1), BlockKind::Air.into()); }
                if need == Need::Put && kind(want).ends_with("_door") { chunks.set_block_state(p.up(1), estate::state(&want.replace("half=lower", "half=upper")).unwrap()); }
                refresh(&mut all, |p| chunks.get_block_state(p), plan, from, p);
                did += 1;
                any = true;
            }
            for n in 0..perch.high { chunks.set_block_state(perch.base.up(n), BlockKind::Air.into()); }
            assert!(any, "選了 {perch:?} 卻什麼都做不了");
        }
        panic!("蓋不完");
    }
    /// 真的那塊地：自己會加的都在領地裡，二樓太高、大田以外的時代在外面
    #[test]
    fn no_tables_beside_the_fence() {
        let land = Land::plain([-314, 57, -55, -274, 75, -15]);
        // 第 11 場在籬笆外放了又不敢用的地方
        for (x, z) in [(-273, -36), (-271, -37), (-297, -13), (-313, -9), (-318, -40), (-294, -30)] { assert!(land.close(BlockPos::new(x, 64, z)), "{x} {z}"); }
        // 這兩個地方放了用得到
        for (x, z) in [(-307, -68), (-325, -51)] { assert!(!land.close(BlockPos::new(x, 64, z)), "{x} {z}"); }
    }
    #[test]
    fn stays_in_the_claim() {
        let site = Site { from: BlockPos::new(-342, 64, -80), seed: 2, east: true, done: vec![Part::House, Part::Path, Part::Pen, Part::Chimney] };
        let claim = [[-314, 57, -55, -274, 75, -15]];
        assert!([Part::Lamps, Part::Garden, Part::Portal, Part::Field, Part::Shelves].iter().all(|&p| within(&site, p, &claim)));
        assert!(!within(&site, Part::Upper, &claim) && !within(&site, Part::Avenue, &claim));
    }
    /// 用錄下來的真地形試蓋大田和籬笆：LAND=檔案 cargo test real_land。沒給檔案就跳過
    #[test]
    fn builds_on_the_real_land() {
        let Ok(file) = std::env::var("LAND") else { return };
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        let n = |k: &str| v[k].as_i64().unwrap() as i32;
        let kinds: Vec<BlockState> = v["names"].as_array().unwrap().iter().map(|s| estate::state(s.as_str().unwrap()).unwrap_or(BlockKind::Stone.into())).collect();
        // 搬到 0 附近，座標才放得進小的地圖
        let (x0, z0, w, d) = (n("X0"), n("Z0"), n("W"), n("D"));
        let (mut near, mut chunks) = (PartialChunkStorage::new(8), ChunkStorage::default());
        for x in 0..7 { for z in 0..7 { near.set(&ChunkPos::new(x, z), Some(Chunk::default()), &mut chunks); } }
        let to = |x: i32, y: i32, z: i32| BlockPos::new(x - x0, y, z - z0);
        for (i, k) in v["cells"].as_array().unwrap().iter().enumerate() {
            let i = i as i32;
            chunks.set_block_state(to(x0 + i % w, n("Y0") + i / (w * d), z0 + i / w % d), kinds[k.as_u64().unwrap() as usize]);
        }
        let at = |p| chunks.get_block_state(p);
        let from = to(-342, 64, -80);
        let mut site = Site { from, seed: 2, east: true, done: vec![Part::House, Part::Pen, Part::Path, Part::Lamps, Part::Garden, Part::Chimney, Part::Portal, Part::Field] };
        let mut me = to(-294, 64, -38);
        let begin = std::time::Instant::now();
        let plan = site.draft();
        println!("大田還缺 {:?}", short(at, &plan, from));
        let (did, climbed, left) = erect(&chunks, &plan, from, &mut me);
        println!("大田：{did} 件，墊 {climbed} 格，剩 {:?}，{:.1} 秒", left.iter().map(|(p, n)| (*p - from, *n, wanted(&plan, from, *p).to_string())).collect::<Vec<_>>(), begin.elapsed().as_secs_f32());
        let t = Taste::new(2, true);
        let (x, y, z) = estate::design(&t, &[Part::Field]).into_iter().find(|(_, w)| kind(w) == "water").unwrap().0;
        let water = from + BlockPos::new(x, y, z);
        println!("水在 {water:?}，旁邊和底下 {:?}", [(1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, -1, 0)].map(|(a, b, c)| at(water + BlockPos::new(a, b, c)).map(BlockKind::from)));
        for a in -5..=5 { for c in -5..=5 { let p = water + BlockPos::new(a, 0, c); if (a, c) != (0, 0) { assert!(!at(p).unwrap().is_air(), "田裡有洞 {a} {c}"); } for h in 1..=2 { assert!(see::solid(at(p.up(h)).unwrap()).is_none(), "田上面有東西 {a} {h} {c}"); } } }
        let all = estate::rails(&t, |x, z| ground(at, from.x + x, from.z + z, from.y).map(|(a, b)| (a - from.y, b - from.y))).expect("有地方沒看到");
        println!("門在 {:?}", all.iter().filter(|(_, w)| kind(w) == "oak_fence_gate").map(|((x, y, z), _)| (x - 342, y + 64, z - 80)).collect::<Vec<_>>());
        site.done.push(Part::Fence);
        let mut plan = site.plan();
        let flat: Vec<_> = estate::design(&t, &[Part::Fence]).into_keys().collect();
        for k in flat { plan.remove(&k); }
        plan.extend(all.clone());
        let plan = Draft::from(plan);
        println!("籬笆還缺 {:?}", short(at, &plan, from));
        let begin = std::time::Instant::now();
        let (did, climbed, left) = erect(&chunks, &plan, from, &mut me);
        println!("籬笆：{did} 件，墊 {climbed} 格，剩 {:?}，{:.1} 秒", left.iter().map(|(p, n)| (*p - from, *n, wanted(&plan, from, *p).to_string())).collect::<Vec<_>>(), begin.elapsed().as_secs_f32());
        for ((x, y, z), want) in &all {
            let have = at(from + BlockPos::new(*x, *y, *z)).unwrap();
            assert!(fits(have, want), "籬笆少一格：{x} {y} {z} 要 {want}，是 {}", BlockKind::from(have).to_str());
        }
        // 門關著就走不出去：從門口往外淹，跳得上 1 格，跨不過籬笆
        let start = to(-294, 64, -38);
        let seen = flood(at, start, |p| (p.x - start.x).abs() < 34 && (p.z - start.z).abs() < 34);
        let out: Vec<_> = seen.keys().map(|p| *p - from).filter(|p| !(0..estate::SIZE).contains(&(p.x - estate::CORE.0)) || !(0..estate::SIZE).contains(&(p.z - estate::CORE.1))).collect();
        println!("裡面走得到 {} 格，漏到外面 {} 格 {:?}", seen.len(), out.len(), &out[..out.len().min(5)]);
        // 漏的話，把站在籬笆線上的那幾格印出來
        for p in seen.keys().filter(|p| { let d = **p - from; estate::rim(estate::CORE.0, estate::CORE.1, estate::SIZE, estate::SIZE).any(|c| c == (d.x, d.z)) }) {
            let d = *p - from;
            println!("  漏 {} {} {}：{:?}", d.x - 342, d.y + 64, d.z - 80, (-2..=2).map(|y| (at(p.up(y)).map(BlockKind::from), plan.get(&(d.x, d.y + y, d.z)).cloned())).collect::<Vec<_>>());
        }
        assert!(out.is_empty());
    }
    /// 現在真的樣子：NOW 是網頁的 /blocks 存下來的檔，ME 是人在哪裡（64 高的那種座標）。
    /// 門口挖得開、底下的水撈得到，撈完蓋得完，而且她走得進去
    #[test]
    fn finishes_what_stands_there_now() {
        let (Ok(file), Ok(me)) = (std::env::var("NOW"), std::env::var("ME")) else { return };
        let raw = std::fs::read(file).unwrap();
        let cut = raw.iter().position(|b| *b == b'\n').unwrap();
        let v: serde_json::Value = serde_json::from_slice(&raw[..cut]).unwrap();
        let (w, h) = (v["w"].as_i64().unwrap() as i32, v["h"].as_i64().unwrap() as i32);
        let a: Vec<i32> = v["at"].as_array().unwrap().iter().map(|n| n.as_i64().unwrap() as i32).collect();
        let kinds: Vec<Option<BlockState>> = v["names"].as_array().unwrap().iter().map(|s| estate::state(s.as_str().unwrap().trim_end())).collect();
        // 搬到 0 附近，座標才放得進小的地圖
        let to = |x: i32, y: i32, z: i32| BlockPos::new(x - a[0], y, z - a[2]);
        let (mut near, mut chunks) = (PartialChunkStorage::new(8), ChunkStorage::default());
        for x in 0..7 { for z in 0..7 { near.set(&ChunkPos::new(x, z), Some(Chunk::default()), &mut chunks); } }
        for y in 0..h { for z in 0..w { for x in 0..w {
            let i = cut + 1 + ((y * w + z) * w + x) as usize * 2;
            if let Some(s) = kinds[u16::from_le_bytes([raw[i], raw[i + 1]]) as usize] { chunks.set_block_state(BlockPos::new(x, a[1] + y, z), s); }
        } } }
        let n: Vec<i32> = me.split_whitespace().map(|n| n.parse().unwrap()).collect();
        let mut site = Site::load().unwrap();
        site.from = to(site.from.x, site.from.y, site.from.z);
        let (from, plan) = (site.from, site.draft());
        let mut me = to(n[0], n[1], n[2]);
        let at = |p| chunks.get_block_state(p);
        let real = |p: BlockPos| (p.x + a[0], p.y, p.z + a[2]);
        let fence = { let mut farms: Vec<_> = crate::farm::load().into_iter().map(|f| crate::farm::Farm { spot: to(f.spot.x, f.spot.y, f.spot.z), ..f }).collect(); farms.retain(|f| !buried(&plan, from, f)); Fence { farms, ..Default::default() } };
        for &(d, out) in &plan.doors { let s = stoop(at, &plan, from, d, out); if !s.is_empty() { println!("門 {d:?} 外面 {out:?}，要挖 {:?}", s.iter().map(|&p| real(p)).collect::<Vec<_>>()); } }
        // 一步一步挖，站得到又看得到的才算
        for _ in 0..40 {
            let at = |p| chunks.get_block_state(p);
            let left: Vec<(BlockPos, Need)> = plan.doors.iter().flat_map(|&(d, out)| stoop(at, &plan, from, d, out)).map(|p| (p, Need::Clear)).collect();
            if left.is_empty() { break; }
            let mut bad: HashSet<(Perch, BlockPos)> = HashSet::new();
            let p = loop {
                let p = next(&chunks, &plan, from, me, &left, 4.4, &bad).unwrap_or_else(|_| panic!("沒地方站：{:?}", left.iter().map(|a| real(a.0)).collect::<Vec<_>>()));
                if crate::go::route(at, &fence, &[], me, p.base, 0).is_some() { break p; }
                bad.insert(lost(p.base));
            };
            me = p.base;
            let did: Vec<BlockPos> = left.iter().map(|a| a.0).filter(|&t| can(&chunks, p, 4.4, t, Need::Clear, wanted(&plan, from, t)).is_some()).take(1).collect();
            println!("站 {:?} 高 {}，挖 {:?}", real(p.base), p.high, did.iter().map(|&t| real(t)).collect::<Vec<_>>());
            for t in did { chunks.set_block_state(t, BlockState::AIR); }
        }
        let at = |p| chunks.get_block_state(p);
        assert!(plan.doors.iter().all(|&(d, out)| stoop(at, &plan, from, d, out).is_empty()), "門口沒挖完");
        for w in springs(at, &plan, from) {
            let path = crate::go::reach(at, &fence, &[], me, w, |p| (p - w).length_squared() < 30 && dips(at, p.center_bottom().up(1.62), w).is_some());
            println!("水在 {:?}，從 {:?} 撈", real(w), path.as_ref().and_then(|p| p.last()).map(|m| real(m.to)));
            assert!(path.is_some(), "撈不到");
            chunks.set_block_state(w, BlockState::AIR);
        }
        // 源頭沒了，流過來的也會乾
        for &(x, y, z) in plan.keys() { let p = from + BlockPos::new(x, y, z); if at(p).is_some_and(crate::go::wet) && kind(wanted(&plan, from, p)) != "water" { chunks.set_block_state(p, BlockState::AIR); } }
        for q in [to(-294, 64, -57), to(-294, 64, -13)] {
            let left: Vec<_> = todo(at, &plan, from).into_iter().filter(|(p, _)| { let r = real(*p); (-302..-286).contains(&r.0) && (-13..5).contains(&r.2) }).collect();
            if !left.is_empty() && flood(at, q, |_| true).len() > 2000 { let r = next(&chunks, &plan, from, q, &left, 4.35, &HashSet::new()); println!("廣場從 {:?}：{:?}", real(q), r.as_ref().map(|p| real(p.base)).map_err(|v| v.len())); }
        }
        let mut kinds = BTreeMap::<String, i32>::new();
        for (_, p, n) in queue(at, &plan, from) { if n == Need::Put { *kinds.entry(kind(wanted(&plan, from, p)).to_string()).or_default() += 1; } }
        println!("要放的：{kinds:?}");
        let before = todo(at, &plan, from).len();
        let (did, climbed, left) = erect(&chunks, &plan, from, &mut me);
        println!("還有 {before} 件以上，做了 {did} 件，墊 {climbed} 格，剩 {:?}", left.iter().map(|(p, n)| (real(*p), *n, wanted(&plan, from, *p).to_string())).collect::<Vec<_>>());
        // 四面都被牆和土坡蓋住的牆角看不到，差一根就算了
        assert!(left.len() <= 1);
    }
    /// 2026-12-28 真的門和廣場：從家門口去南邊的廣場，要走南門，不是最近的北門
    /// 西門外面低兩格，站不到；兩邊一樣高的可以走；還沒載入的先當成可以
    #[test]
    fn skips_a_gate_above_a_drop() {
        let ground = |x: i32| if x <= -314 { 63 } else { 65 };
        let at = |p: BlockPos| (p.x > -400).then(|| if p.y <= ground(p.x) { BlockKind::Dirt.into() } else { BlockKind::Air.into() });
        let p = |x| BlockPos::new(x, 66, -35);
        assert!(!usable(at, (p(-312), p(-314))));
        assert!(usable(at, (p(-310), p(-312))));
        assert!(usable(at, (p(-450), p(-452))));
    }
    #[test]
    fn leaves_by_the_gate_on_the_way() {
        let p = BlockPos::new;
        let all = vec![p(-294, 64, -56), p(-313, 64, -35), p(-274, 64, -36), p(-294, 64, -15)];
        for (to, gate) in [(p(-294, 63, -11), p(-294, 64, -15)), (p(-250, 63, -40), p(-274, 64, -36)), (p(-330, 63, -35), p(-313, 64, -35)), (p(-294, 63, -70), p(-294, 64, -56))] {
            assert_eq!(on_the_way(all.clone(), p(-294, 64, -38), to)[0], gate, "{to:?}");
        }
    }
    /// 重連看到家不見了，前三次不信；少幾塊或本來就沒記過就照平常
    #[test]
    fn doubts_a_vanished_home() {
        assert!(!believe(Some(157), 1764, 0) && !believe(Some(157), 1764, 2));
        assert!(believe(Some(157), 1764, 3), "真的被拆了還是要蓋回去");
        assert!(believe(Some(157), 300, 0) && believe(None, 5000, 0));
    }
    /// 連兩趟都沒進展才放棄，有進展就重新試
    #[test]
    fn tries_the_roof_again_after_the_walls() {
        let (mut g, roof) = (BTreeMap::new(), BlockPos::new(-312, 67, -12));
        give_up(&mut g, 76, [roof].into());
        give_up(&mut g, 0, [roof].into());
        assert_eq!(g[&(-312, 67, -12)], 2);
        give_up(&mut g, 40, HashSet::new());
        assert!(g.is_empty());
    }
    /// 田只開在領地裡沒有要蓋東西的地方
    #[test]
    fn knows_free_land() {
        let site = Site { from: BlockPos::new(-342, 64, -80), seed: 2, east: true, done: vec![Part::House, Part::Pen] };
        let land = Land::new(&site, vec![[-314, 57, -55, -274, 75, -15]]).unwrap();
        assert!(land.free(BlockPos::new(-300, 63, -51)), "屋子後面");
        assert!(!land.free(BlockPos::new(-279, 63, -40)), "以後的第二塊大田");
        assert!(!land.free(BlockPos::new(-305, 63, -1)), "領地外面");
        assert!(!land.free(BlockPos::new(-294, 64, -44)), "屋子裡");
        assert!(!land.free(BlockPos::new(-294, 64, -39)), "門口的路");
        assert!(land.mine.contains(&BlockPos::new(-294, 64, -40)), "自己的大門");
        for x in -314..=-274 { for z in -55..=-15 { assert!(land.spots(24).iter().any(|s| (s.x - x).abs() <= 12 && (s.z - z).abs() <= 12), "沒看到 {x} {z}"); } }
    }
    /// 別人放的箱子和換過的牆不拆，屋頂上多蓋的看得出來，多出來的石頭會清掉
    #[test]
    fn notices_changes() {
        let (_near, chunks) = meadow();
        let (t, from) = (Taste::new(2, true), BlockPos::new(5, 70, 5));
        let plan = Draft::from(estate::design(&t, &[Part::House]));
        for (&(x, y, z), w) in &plan.plan { if let Some(s) = estate::state(w) { chunks.set_block_state(from + BlockPos::new(x, y, z), s); } }
        let at = |p| chunks.get_block_state(p);
        assert_eq!(looks(at, &plan, &t, from), (0, 0));
        let left = todo(at, &plan, from).len();
        let inside = |x: i32, y: i32| { let (a, _, c) = estate::entry(&t); from + BlockPos::new(a + x, y, c - 3) };
        let put = |p, k: BlockKind| { chunks.set_block_state(p, k.into()); };
        put(inside(0, 0), BlockKind::Chest);
        let (x, y, z) = *plan.iter().find(|(_, w)| kind(w) == "oak_planks").unwrap().0;
        put(from + BlockPos::new(x, y, z), BlockKind::RedWool);
        assert_eq!((looks(at, &plan, &t, from), todo(at, &plan, from).len()), ((0, 2), left));
        put(inside(1, 0), BlockKind::Stone);
        assert!(todo(at, &plan, from).contains(&(inside(1, 0), Need::Clear)));
        let top = (0..30).rev().find(|&y| !at(inside(0, y)).unwrap().is_air()).unwrap();
        for n in 1..=3 { put(inside(0, top + n), BlockKind::Stone); }
        assert_eq!(looks(at, &plan, &t, from).0, 3);
    }
    /// 真的發生過：箱子放歪了，朝東又朝西
    #[test]
    fn chests_face_the_room() {
        let (_near, chunks) = meadow();
        let at = BlockPos::new(50, 70, 50);
        for want in ["chest facing=south,type=single,waterlogged=false", "barrel facing=south,open=false", "furnace facing=south,lit=false"] {
            let from = |x: i32, z: i32| put(&chunks, Perch { base: at + BlockPos::new(x, 0, z), high: 0 }.eye(), 4.5, at, want).is_some();
            assert!(from(0, 3), "站在南邊放得到 {want}");
            assert!(!from(3, 0) && !from(-3, 0) && !from(0, -3), "其他邊會放歪 {want}");
        }
    }
    /// 分類箱算出來的位置，在整張設計圖上真的是箱子
    #[test]
    fn finds_the_boxes() {
        for (seed, east) in [(2, true), (5, false)] {
            let t = Taste::new(seed, east);
            let plan = estate::design(&t, &[Part::named("房子").unwrap()]);
            for (x, y, z) in estate::boxes(&t) { let w = kind(&plan[&(x + estate::CORE.0, y, z + estate::CORE.1)]).to_string(); assert!(w == "chest" || w == "barrel", "{w}"); } let (x, y, z) = estate::entry(&t); assert_eq!(kind(&plan[&(x, y, z)]), "oak_door"); assert!(estate::indoors(&t, (x, y, z - 1)) && !estate::indoors(&t, (x, y, z)) && !estate::indoors(&t, (x, y, z + 1)));
        }
    }
    /// 真的發生過：要換成石頭路的地上蓋著落葉，一直說站不到
    #[test]
    fn clears_ground_under_litter() {
        let (_near, chunks) = meadow();
        let from = BlockPos::new(50, 70, 50);
        let plan = Draft::from(Plan::from([((0, -1, 0), "cobblestone".to_string())]));
        for on in [BlockKind::Air, BlockKind::LeafLitter, BlockKind::ShortGrass] {
            chunks.set_block_state(from, on.into());
            let left = todo(|p| chunks.get_block_state(p), &plan, from);
            assert_eq!(left, [(from.down(1), Need::Clear)]);
            assert!(next(&chunks, &plan, from, from + BlockPos::new(3, 0, 0), &left, 4.5, &HashSet::new()).is_ok(), "上面是 {on:?}");
        }
    }
    /// 做不到的試兩趟就好，不要每次回家都試
    #[test]
    fn gives_up_after_two_trips() {
        let p = BlockPos::new(12345, 70, 0);
        for want in [false, false, true] { assert_eq!(given(p), want); give_up(&mut GIVEN.lock().unwrap(), 0, [p].into()); }
    }
    /// 城鎮、城堡、帝國的每一樣都蓋得完。前面的直接放好，不用再蓋一次，四個執行緒分著試
    #[test]
    fn grows_an_empire() { grow(meadow, 0); }
    /// 有坡、有池塘的地也蓋得完，搆不到的不多過可以蓋下一樣的數目
    #[test]
    fn grows_on_hills() { grow(hills, FEW as usize); }
    fn grow(land: fn() -> (PartialChunkStorage, ChunkStorage), few: usize) {
        let t = Taste::new(2, true);
        let mut order: Vec<Part> = vec![];
        while let Some((p, _)) = estate::wish(&t, &order, estate::Life { food: 20, ..Default::default() }) { order.push(p); }
        let only = std::env::var("PART").ok();
        let (turn, bad) = (std::sync::atomic::AtomicUsize::new(0), Mutex::new(vec![]));
        std::thread::scope(|s| for _ in 0..4 { s.spawn(|| loop {
            let i = turn.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(&p) = order.get(i) else { break };
            if p.era() == 0 || only.as_ref().is_some_and(|o| !p.name().contains(o.as_str())) { continue; }
            let (_near, chunks) = land();
            let from = BlockPos::new(4, 70, 4);
            let mut me = from + BlockPos::new(48, 0, if few == 0 { 80 } else { 41 });
            let old = Draft::from(estate::design(&t, &order[..i]));
            for (_, p, need) in queue(|p| chunks.get_block_state(p), &old, from) { chunks.set_block_state(p, if need == Need::Clear { BlockKind::Air } else { BlockKind::Dirt }.into()); }
            for (&(x, y, z), w) in &old.plan { if let Some(s) = estate::state(w) { chunks.set_block_state(from + BlockPos::new(x, y, z), s); } }
            let plan = Draft::from(estate::design(&t, &order[..=i]));
            let begin = std::time::Instant::now();
            let (did, climbed, left) = erect(&chunks, &plan, from, &mut me);
            println!("{}：{did} 件，墊 {climbed} 格，剩 {}，{:.1} 秒，人在 {:?}", p.name(), left.len(), begin.elapsed().as_secs_f32(), me - from);
            // 站在水裡搆不到的可以跳過，試過兩趟就會去蓋下一樣
            let lake = |p: BlockPos| (-4..=4).any(|x| (-4..=4).any(|z| (-DEEP..0).any(|y| chunks.get_block_state(BlockPos::new(p.x + x, from.y + y, p.z + z)).is_some_and(crate::go::wet))));
            for (p, need) in left.iter().filter(|a| few == 0 || !lake(a.0)).take(40) { let d = *p - from; println!("   {need:?} {d:?} {}", wanted(&plan, from, *p)); }
            if left.iter().filter(|a| few == 0 || !lake(a.0)).count() > few { bad.lock().unwrap().push(p.name()); }
        }); });
        assert!(bad.lock().unwrap().is_empty(), "有放不到的：{:?}", bad.lock().unwrap());
    }
    /// 每個時代各要多少塊、多少原料。不知道去哪裡拿的只有幾種，都是裝飾
    #[test]
    fn needs_few_kinds_of_stuff() {
        use crate::stock;
        let t = Taste::new(2, true);
        let (mut done, mut odd): (Vec<Part>, HashSet<String>) = (vec![], HashSet::new());
        let mut old = Plan::new();
        while let Some((p, _)) = estate::wish(&t, &done, estate::Life { food: 20, ..Default::default() }) {
            done.push(p);
            let new = estate::design(&t, &done);
            let mut need = stock::Pile::new();
            for (_, w) in new.iter().filter(|(k, w)| *w != "air" && !skip(w) && old.get(k) != Some(w)) { *need.entry(kind(w).to_string()).or_default() += 1; }
            old = new;
            let lack = stock::plan(&need, &stock::Pile::new()).lack;
            println!("{}（{}）：{} 塊，要 {}", p.name(), estate::ERAS[p.era()], need.values().sum::<i32>(), lack.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join("、"));
            odd.extend(need.into_keys().filter(|k| rare(k)));
        }
        let mut odd: Vec<_> = odd.into_iter().collect();
        odd.sort();
        println!("缺了也算蓋好的：{}", odd.join("、"));
        for k in ["cobbled_deepslate_stairs", "deepslate_bricks", "oak_door", "oak_slab", "chest"] { assert!(!rare(k)); }
        assert!(odd.iter().all(|k| ["_leaves", "glass", "torch", "wool", "hay_block", "pumpkin", "gold_block", "bookshelf", "enchanting_table", "obsidian", "andesite", "short_grass", "dirt", "cornflower", "oxeye_daisy"].iter().any(|w| k.contains(w))), "{odd:?}");
    }
    /// 莊園的每一樣都照順序蓋上去，每一塊都放得到，方向也對
    #[test]
    fn builds_the_whole_estate() {
        let t = Taste::new(2, true);
        let (_near, chunks) = meadow();
        let from = BlockPos::new(4, 70, 4);
        let mut me = from + BlockPos::new(48, 0, 80);
        let mut done: Vec<Part> = vec![];
        while let Some((p, _)) = estate::wish(&t, &done, estate::Life { food: 20, ..Default::default() }) {
            if p.era() > 0 { break; }
            done.push(p);
            let begin = std::time::Instant::now();
            let (did, climbed, left) = erect(&chunks, &estate::design(&t, &done).into(), from, &mut me);
            println!("{}：{did} 件，墊 {climbed} 格，剩 {}，{:.1} 秒", p.name(), left.len(), begin.elapsed().as_secs_f32());
            for (p, need) in left.iter().take(8) { let d = *p - from; println!("   {need:?} {d:?} {}", wanted(&estate::design(&t, &done), from, *p)); }
            if !left.is_empty() { let d = me - from; println!("人在 {d:?}，走得到 {} 格", flood(|p| chunks.get_block_state(p), me, |p| (p - me).length_squared() < 400).len()); for y in [-2, -1, 0, 1] { for z in d.z - 3..=d.z + 3 { println!("  {y} {}", (d.x - 6..=d.x + 6).map(|x| chunks.get_block_state(from + BlockPos::new(x, y, z)).map_or("?".into(), |s| BlockKind::from(s).to_str()[10..13].to_string())).collect::<Vec<_>>().join(" ")); } } }
            assert!(left.is_empty(), "{} 有放不到的", p.name());
        }
    }
}
