//! 照設計圖蓋東西：算出站在哪裡、要墊多高、點哪一面，一塊一塊放。墊腳的鵝卵石用完就拆掉。
//! 種的東西和水不歸這裡管，田用 farm.rs 的方法種。
use crate::act::{self, Try};
use crate::claim::{self, Area};
use crate::estate::{self, Build, Life, PARTS, Part, Taste};
use crate::{loft, north};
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
/// 外觀換過的地方：原本是什麼，和從外面看得到的是哪幾格
type Worn = std::sync::Arc<(Plan, HashSet<(i32, i32, i32)>)>;
struct Draft { plan: Plan, ours: HashSet<String>, woods: Vec<((i32, i32), i32)>, spots: Vec<(i32, i32)>, /** 要整平的地方 */ level: Vec<(i32, i32)>, /** 整平時留著湖的地方：離要蓋的東西夠遠 */ ponds: HashSet<(i32, i32)>, /** 每個大門：下半格在哪裡、外面是哪邊 */ doors: Vec<((i32, i32, i32), (i32, i32))>, /** 小屋、塔樓的木門，下半格在哪裡。走到會自己開、自己關 */ lodges: Vec<(i32, i32, i32)>, /** 外觀換過的地方 */ was: Worn }
impl Draft {
    /// 這一格還是換外觀以前蓋的那塊嗎
    fn aged(&self, from: BlockPos, p: BlockPos, have: BlockState) -> bool { let d = p - from; self.was.0.get(&(d.x, d.y, d.z)).is_some_and(|w| fits(have, w)) }
    /// 舊的那塊，從外面看不到，就不用換。真的試過：角樓頂樓那圈被屋簷包住，站哪裡都換不到
    fn tucked(&self, from: BlockPos, p: BlockPos, have: BlockState) -> bool { let d = p - from; self.aged(from, p, have) && !self.was.1.contains(&(d.x, d.y, d.z)) }
    /// 記下外觀換掉了哪些，見 worn。舊的材料也是自己放的，可以拆
    fn restyle(&mut self, was: Worn) { self.ours.extend(was.0.values().map(|w| kind(w).to_string())); self.was = was; }
    /// 找站的地方時，小屋的木門當成開著的。真的發生過：把門當成牆，進不了小屋，每次回家都想拆七扇門
    fn unlocked<'a>(&'a self, at: impl Fn(BlockPos) -> Option<BlockState> + 'a, from: BlockPos) -> impl Fn(BlockPos) -> Option<BlockState> + 'a {
        move |p| at(p).map(|s| if BlockKind::from(s) == BlockKind::OakDoor && { let d = p - from; [d.y, d.y - 1].iter().any(|&y| self.lodges.contains(&(d.x, y, d.z))) } { BlockState::AIR } else { s })
    }
    /// 整個莊園，連籬笆外面一格，都要一樣高。湖留著打水，但離要蓋的東西一格內的填掉
    fn flatten(&mut self, t: &Taste) {
        let near: HashSet<(i32, i32)> = estate::design(t, &estate::manor()).into_keys().flat_map(|(x, _, z)| (-1..=1).flat_map(move |a| (-1..=1).map(move |c| (x + a, z + c)))).collect();
        let yard = (-1..=estate::SIZE).flat_map(|x| (-1..=estate::SIZE).map(move |z| (x + estate::CORE.0, z + estate::CORE.1)));
        let had: HashSet<(i32, i32)> = self.level.iter().copied().collect();
        for c in yard { if !had.contains(&c) { self.level.push(c); } if !near.contains(&c) { self.ponds.insert(c); } }
    }
    /// 加上北邊外城已經開始的那幾步。港口的水面和領地外面不整地
    fn outward(&mut self, steps: &[usize]) {
        let mut b = Plan::new();
        for &n in steps { b.extend(north::draw(n).iter().map(|(c, w)| (*c, w.clone()))); }
        let new = Draft::from(b);
        let mut had: HashSet<(i32, i32)> = self.level.iter().copied().collect();
        for c in new.level.into_iter().chain(steps.iter().flat_map(|&n| north::level(n))) { if north::ground(c) && had.insert(c) { self.level.push(c); } }
        self.ours.extend(new.ours);
        self.woods.extend(new.woods);
        self.spots.extend(new.spots);
        self.doors.extend(new.doors);
        self.plan.extend(new.plan);
    }
    /// 整個帝國的地都跟主屋一樣高，連建築中間的空地。只動自己領地裡的，別人可能也在用外面的地
    fn spread(&mut self, seed: u32, east: bool, from: BlockPos, claims: &[Area]) {
        let whole = whole(seed, east);
        let had: HashSet<(i32, i32)> = self.level.iter().copied().collect();
        let [x0, z0, x1, z1] = whole.0;
        for c in (x0..=x1).flat_map(|x| (z0..=z1).map(move |z| (x, z))) {
            let p = from + BlockPos::new(c.0, -1, c.1);
            if had.contains(&c) || !claims.iter().any(|a| claim::has(a, (p.x, p.y, p.z))) { continue; }
            self.level.push(c);
            if !whole.1.contains(&c) { self.ponds.insert(c); }
        }
    }
}
/// 換外觀以後跟以前不一樣的是哪些，和從外面看得到的是哪幾格：外面的空氣一格一格淹過來，碰得到的才算。
/// 設計圖上寫空氣的是屋裡，淹不進去；地面以下也不算
fn worn(old: &Plan, new: &Plan) -> (Plan, HashSet<(i32, i32, i32)>) {
    let was: Plan = old.iter().filter(|(c, w)| !skip(w) && kind(w) != "air" && new.get(c).is_some_and(|n| n != *w)).map(|(c, w)| (*c, w.clone())).collect();
    let (lo, hi) = new.keys().fold(((i32::MAX, i32::MAX), (i32::MIN, i32::MIN, 0)), |(a, b), c| ((a.0.min(c.0 - 1), a.1.min(c.2 - 1)), (b.0.max(c.0 + 1), b.1.max(c.2 + 1), b.2.max(c.1 + 1))));
    let (mut seen, mut bare, mut todo) = (HashSet::from([(lo.0, 0, lo.1)]), HashSet::new(), vec![(lo.0, 0, lo.1)]);
    while let Some((x, y, z)) = todo.pop() {
        for n in [(0, 1, 0), (0, -1, 0), (1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1)].map(|d| (x + d.0, y + d.1, z + d.2)) {
            if new.contains_key(&n) { if was.contains_key(&n) { bare.insert(n); } continue; }
            if (lo.0..=hi.0).contains(&n.0) && (0..=hi.2).contains(&n.1) && (lo.1..=hi.1).contains(&n.2) && seen.insert(n) { todo.push(n); }
        }
    }
    (was, bare)
}
/// 同上，照蓋了哪些算。算一次就記著，只記最後一次的
fn aging(seed: u32, east: bool, done: &[Part], new: &Plan) -> Worn {
    type Key = (u32, bool, Vec<Part>);
    static KNOWN: Mutex<Option<(Key, Worn)>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap();
    if let Some((k, w)) = &*known && (k.0, k.1, &k.2[..]) == (seed, east, done) { return w.clone(); }
    let all = Worn::new(worn(&estate::plan(&Taste::new(seed, east), done, 0), new));
    *known = Some(((seed, east, done.to_vec()), all.clone()));
    all
}
/// 整個帝國的四個邊，和要蓋東西的地方連旁邊一格。算一次就記著
type Whole = std::sync::Arc<([i32; 4], HashSet<(i32, i32)>)>;
fn whole(seed: u32, east: bool) -> Whole {
    static KNOWN: Mutex<Vec<((u32, bool), Whole)>> = Mutex::new(vec![]);
    let mut known = KNOWN.lock().unwrap();
    if let Some(a) = known.iter().find(|a| a.0 == (seed, east)) { return a.1.clone(); }
    let all: HashSet<(i32, i32)> = estate::design(&Taste::new(seed, east), &PARTS).into_keys().map(|(x, _, z)| (x, z)).collect();
    let edge = all.iter().fold([i32::MAX, i32::MAX, i32::MIN, i32::MIN], |e, c| [e[0].min(c.0), e[1].min(c.1), e[2].max(c.0), e[3].max(c.1)]);
    let near = all.iter().flat_map(|&(x, z)| (-1..=1).flat_map(move |a| (-1..=1).map(move |c| (x + a, z + c)))).collect();
    let new = Whole::new((edge, near));
    known.push(((seed, east), new.clone()));
    new
}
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
        // 蓋東西的地方要先整地：高出來的土坡挖掉，低的地方填平，連旁邊兩格，才走得過去、站得住。
        // 莊園是整塊一起整，見 Site::draft；以前照地形蓋、還沒重蓋的莊園先不動
        let home = |x: i32, z: i32| (0..estate::SIZE).contains(&(x - estate::CORE.0)) && (0..estate::SIZE).contains(&(z - estate::CORE.1));
        let level = spots.iter().filter(|c| !home(c.0, c.1)).flat_map(|&(x, z)| round(x, z, 2)).filter(|c| !home(c.0, c.1)).collect::<HashSet<_>>().into_iter().collect();
        // 門外是設計圖上沒有東西的那一邊。兩邊都是屋裡的門就不管
        let doors = plan.iter().filter(|(_, w)| kind(w).ends_with("_door") && prop(w, "half") == Some("lower")).filter_map(|(&(x, y, z), w)| {
            let ways = if matches!(prop(w, "facing"), Some("north" | "south")) { [(0, 1), (0, -1)] } else { [(1, 0), (-1, 0)] };
            let mut out = ways.into_iter().filter(|d| !plan.contains_key(&(x + d.0, y, z + d.1)));
            out.next().filter(|_| out.next().is_none()).map(|d| ((x, y, z), d))
        }).collect();
        Draft { ours, spots, level, ponds: HashSet::new(), doors, lodges: vec![], was: Worn::default(), woods: near.into_iter().map(|c| (c, 14)).chain(field.into_iter().map(|c| (c, 2))).collect(), plan }
    }
}

fn kind(want: &str) -> &str { want.split(' ').next().unwrap_or(want) }
fn prop<'a>(want: &'a str, key: &str) -> Option<&'a str> { want.split_once(' ')?.1.split(',').find_map(|p| p.strip_prefix(key)?.strip_prefix('=')) }
/// 這種不用手放：門的上半會自己長出來，水和農作物用別的方法
fn skip(want: &str) -> bool { matches!(kind(want), "water" | "farmland" | "wheat") || kind(want).ends_with("_door") && prop(want, "half") == Some("upper") }
/// 門和柵欄門
fn gateway(want: &str) -> bool { kind(want).ends_with("_door") || kind(want).ends_with("_gate") }
/// 方向不對就很難看或不能用的，才檢查方向
fn strict(want: &str) -> bool { let k = kind(want); ["_log", "_stairs", "_slab", "_door", "_fence_gate", "ladder", "hay_block", "carved_pumpkin"].iter().any(|e| k.ends_with(e)) }
/// 放的時候看人站哪裡、面向哪裡的
fn turns(want: &str) -> bool { prop(want, "facing").is_some() || prop(want, "half").is_some() || prop(want, "type").is_some() }
/// 現在的樣子對不對
pub fn fits(have: BlockState, want: &str) -> bool {
    let k = BlockKind::from(have).to_str();
    // 田的底土，草地和翻過的都行。籬笆那一格剛好有樹，樹幹一樣擋得住
    if kind(want) == "dirt" { return matches!(BlockKind::from(have), BlockKind::Dirt | BlockKind::GrassBlock | BlockKind::Farmland); }
    if kind(want) == "oak_fence" && k.ends_with("_log") { return true; }
    if k.trim_start_matches("minecraft:") != kind(want) { return false; }
    if !strict(want) { return true; }
    let has = have.to_trait().property_map();
    // 柵欄門朝南朝北一樣，看的是橫的還是直的
    if kind(want).ends_with("_fence_gate") { let across = |v: &str| matches!(v, "north" | "south"); return prop(want, "facing").is_none_or(|v| has.iter().any(|(a, b)| *a == "facing" && across(b) == across(v))); }
    ["axis", "facing", "half", "type"].iter().all(|key| prop(want, key).is_none_or(|v| has.iter().any(|(a, b)| a == key && *b == v)))
}
/// 點下去會打開的東西，不能拿來當靠的牆
fn opens(s: BlockState) -> bool { let k = BlockKind::from(s).to_str(); ["crafting_table", "furnace", "chest", "barrel", "_door", "_gate", "enchanting_table", "brewing_stand"].iter().any(|e| k.ends_with(e)) }

/// 站在 eye 要在 at 放 want：點哪一塊的哪個位置，方向才會對
fn put(chunks: &ChunkStorage, eye: Vec3, reach: f64, at: BlockPos, want: &str) -> Option<(BlockPos, Vec3)> { place(chunks, eye, reach, at, want, false) }
/// full 是 at 現在還有一塊舊的：當成已經拆掉，看補不補得回去
fn place(chunks: &ChunkStorage, eye: Vec3, reach: f64, at: BlockPos, want: &str, full: bool) -> Option<(BlockPos, Vec3)> {
    let k = kind(want);
    let half = prop(want, "half").or(prop(want, "type"));
    for (x, y, z) in [(0, -1, 0), (1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, 1, 0)] {
        let wall = at + BlockPos::new(x, y, z);
        if chunks.get_block_state(wall).is_none_or(|s| s.is_air() || opens(s) && !(k == "chest" && y == -1)) { continue; } // 箱子是蹲著放的，可以點底下那個箱子的頂面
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
            // 柵欄門朝著人看的方向，站錯邊會轉 90 度或反過來。放好以後有人從另一邊開門，遊戲會自己轉向，所以 fits 只看橫的還是直的
            if k.ends_with("_gate") && prop(want, "facing").is_some() && facing(p - eye) != prop(want, "facing") { continue; }
            // 樓梯和門看人面向哪裡
            if (k.ends_with("_stairs") || k.ends_with("_door")) && prop(want, "facing") != facing(p - eye) { continue; }
            // 箱子、木桶、熔爐和南瓜的正面會朝著人。木桶低頭放會朝上
            if ["chest", "barrel", "furnace", "carved_pumpkin"].contains(&k) && let Some(front) = prop(want, "facing") {
                let d = p - eye;
                let back = match front { "south" => "north", "north" => "south", "east" => "west", _ => "east" };
                if facing(d) != Some(back) || k == "barrel" && d.y.abs() * 1.1 > d.x.abs().max(d.z.abs()) { continue; }
            }
            let hit = pick_block(direction_looking_at(eye, p), eye, chunks, reach);
            // 看得到舊的那塊，就看得到它後面那一面，中間只隔著它自己
            let seen = if full { hit.block_pos == at && (p - eye).length() <= reach } else { hit.block_pos == wall && hit.block_pos.offset_with_direction(hit.direction) == at };
            if !hit.miss && seen { return Some((wall, p)); }
        }
    }
    None
}
/// 往 d 看的時候面向哪邊。太斜的不算，免得伺服器算成另一邊
fn facing(d: Vec3) -> Option<&'static str> {
    let (x, z) = (d.x.abs(), d.z.abs());
    if x > z * 1.1 { Some(if d.x > 0. { "east" } else { "west" }) } else if z > x * 1.1 { Some(if d.z > 0. { "south" } else { "north" }) } else { None }
}

/// 要做的一件事。Swap 是換外觀：舊的拆掉，馬上補新的
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Need { Clear, Put, Swap }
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
    y > 0 && plan.get(&(x, y, z)).is_some_and(|w| kind(w).ends_with("_planks") || ["polished_deepslate", "deepslate_bricks", "polished_andesite", "stone_bricks", "andesite", "cobblestone"].contains(&kind(w))) && hollow(y - 1) && hollow(y + 1)
}
/// 還差哪些：要清掉的和要放的，照順序。先拆，再從下往上放；屋頂從西往東一排一排封，才有地方站；
/// 門最後裝，不然自己進不去。只給同一個階段的，前面的沒做完不能先做後面的
#[cfg(test)]
fn todo(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, plan: &Draft, from: BlockPos) -> Vec<(BlockPos, Need)> { stage(queue(at, plan, from)) }
fn stage(all: Vec<(i32, BlockPos, Need)>) -> Vec<(BlockPos, Need)> {
    let Some(first) = all.first().map(|a| a.0) else { return vec![] };
    all.into_iter().take_while(|a| together(first, a.0)).map(|a| (a.1, a.2)).collect()
}
/// 排在 first 後面的這一件，是不是同一個階段的。屋頂一次看三排以上的話，屋脊會被圍住，缺幾塊放不進去
fn together(first: i32, rank: i32) -> bool {
    let side = |r: i32| (r + TOWN / 2).div_euclid(TOWN);
    if side(first) != side(rank) { return false; }
    let (first, rank) = (first - side(first) * TOWN, rank - side(first) * TOWN);
    if first < -1 { rank < -1 } else if first == -1 { rank == -1 } else { rank <= first + 1 }
}
/// 莊園外面的排在莊園全部做完以後。真的發生過：拆完重蓋，照座標排，鎮上的小屋在主屋前面，66 分鐘有一半站在小屋那裡
const TOWN: i32 = 20_000;
/// 北邊外城再往後排一層。一趟先蓋內城，下一趟先蓋外城，見 NORTHWARD
const OUTER: i32 = TOWN * 2;
/// 這一格是莊園外面的話，順序要往後排多少
fn aside(from: BlockPos, p: BlockPos) -> i32 { let d = p - from; let near = |a: i32, core: i32| (0..estate::SIZE).contains(&(a - core)); if near(d.x, estate::CORE.0) && near(d.z, estate::CORE.1) { 0 } else if beyond(from, p) { OUTER } else { TOWN } }
/// 這一格在內城外面，是北邊的外城
fn beyond(from: BlockPos, p: BlockPos) -> bool { let d = p - from; d.z < 0 || d.x < 0 }
/// 別人放的，不拆：裝東西的箱子、設計圖上沒有的材料、拆不掉的方塊。屋裡空的地方多出來的擋路，要清掉
fn foreign(have: BlockState, want: &str, ours: &HashSet<String>) -> bool {
    let k = BlockKind::from(have).to_str().trim_start_matches("minecraft:");
    if have.is_air() || k == kind(want) { return false; }
    act::solid(have) || ["chest", "barrel", "shulker_box", "hopper"].iter().any(|w| k.ends_with(w)) || kind(want) != "air" && see::made(have) && !ours.contains(k)
}
/// 換外觀的排在同一邊缺的都補完以後，繞著城牆一段一段換。拆掉一塊，那格就變成缺的，會先補好才拆下一塊。
/// 照高低排的話，會把整圈的牆腳先拆光，怪物就走進來了
const SWAP: i32 = 7_000;
/// 角樓一座補完再補下一座，每座往後排這麼多。一座裡面最後面的是 1000，要比它大。
/// 真的發生過：四座照高低一起蓋，5 分鐘換了 6 次角落，走了 176 秒，只做 75 秒的事
const TOWER: i32 = 1_100;
const _: () = assert!(5 * TOWER + 1_000 < SWAP && SWAP + 64 < TOWN / 2);
/// 這一格在第幾座角樓，屋簷也算
fn turret(from: BlockPos, p: BlockPos) -> Option<usize> { let d = p - from; estate::CORNERS.iter().position(|c| (d.x - c.0).abs().max((d.z - c.1).abs()) <= 5) }
#[cfg(test)]
thread_local! { /** 測試用：四座照高低一起蓋，拿來比 */ static MIXED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; /** 測試用：補缺的走了幾格、換了幾次角落，做滿一趟的量時走了幾格 */ static WALKED: std::cell::Cell<(f64, i32, f64)> = const { std::cell::Cell::new((0., 0, 0.)) }; /** 測試用：爬了幾格梯子 */ static RUNGS: std::cell::Cell<i32> = const { std::cell::Cell::new(0) }; }
/// 測試用：一趟差不多做幾件
#[cfg(test)]
const TRIP: i32 = 150;
/// 這一件真正排第幾：莊園的最先，角樓一座一座來，城牆上的火把和鎮上的門等角樓都好了再說。
/// 要挖掉的和填地的（負的）不分角落，全部先做。
/// 真的發生過：火把排到角樓前面，5 分鐘繞著城放了 4 支，一塊磚都沒砌
fn slot(from: BlockPos, (rank, p, need): (i32, BlockPos, Need)) -> i32 {
    #[cfg(test)]
    if MIXED.get() { return rank + aside(from, p); }
    if need == Need::Swap || rank < 0 || aside(from, p) != TOWN { return rank + aside(from, p); }
    rank + TOWN + turret(from, p).map_or(if rank >= 850 { 5 } else { 0 }, |n| n as i32 + 1) * TOWER
}
/// 這次要去做哪幾件：被弄壞的先修，再來是同一個階段的。正在補第 post 座角樓的話，就留在那裡補完。
/// 真的發生過：精英怪走來走去，要避開的地方一直變，她就跟著在四個角落之間跑
fn aims(able: &[(i32, BlockPos, Need)], broken: &HashSet<BlockPos>, from: BlockPos, post: Option<usize>) -> Vec<(BlockPos, Need)> {
    let fix = stage(able.iter().filter(|a| broken.contains(&a.1)).copied().collect());
    if !fix.is_empty() { return fix; }
    if post.is_some() && able.first().is_some_and(|a| (TOWN..TOWN + SWAP).contains(&a.0)) {
        let stay = stage(able.iter().filter(|a| a.0 >= TOWN && a.2 != Need::Swap && turret(from, a.1) == post).copied().collect());
        if !stay.is_empty() { return stay; }
    }
    stage(able.to_vec())
}
fn turnout((x, z): (i32, i32)) -> i32 { let c = estate::LAND as f32 / 2.; (((z as f32 - c).atan2(x as f32 - c) / std::f32::consts::TAU + 0.5) * 64.) as i32 }
/// 看不到也碰不到的：地面那層上面壓著牆或土坡，或厚牆中間漏了幾格，四周都已經包住了
fn sealed(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos, y: i32, want: &str) -> bool {
    let full = |p| at(p).is_some_and(|s| s.is_collision_shape_full());
    y == -1 && !kind(want).starts_with("oak_fence") && full(p.up(1)) || want != "air" && at(p).is_some_and(|s| s.is_air()) && {
        let mut hole = vec![p];
        let mut n = 0;
        while let Some(&q) = hole.get(n).filter(|_| hole.len() <= HOLE) {
            for r in [q.up(1), q.down(1), q.north(1), q.south(1), q.east(1), q.west(1)] { if !full(r) && !hole.contains(&r) { hole.push(r); } }
            n += 1;
        }
        hole.len() <= HOLE && hole.iter().all(|&q| at(q).is_some_and(|s| s.is_air()))
    }
}
/// 牆裡漏掉的洞最多幾格，再大就是房間了
const HOLE: usize = 4;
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
    // 換外觀才有看不看得到的問題，牆上開門洞的每一塊都要拆
    if sealed(&at, p, y, want) || want != "air" && plan.tucked(from, p, have) { return None; }
    let need = if have.is_air() || crate::go::wet(have) { Need::Put } else if want != "air" && plan.aged(from, p, have) { Need::Swap } else { Need::Clear };
    // 要清的從上往下，要放的從下往上。高的梯子要在鋪樓板以前裝，不然搆不到；一樓的最後裝，洞口才站得了人。
    // 角樓的樓板和梯子跟牆一起往上蓋，蓋好一層就站上去蓋上面的
    let rank = if need == Need::Swap { SWAP + turnout((x, z)) } else if want == "air" { -1000 - y } else if gateway(want) { 1000 } else if loft::part((x, y, z), kind(want)) { y } else if roof(want, y) { 500 + x } else if inner(plan, (x, y, z)) { 750 - y } else if kind(want) == "torch" { 850 + y } else if kind(want) == "ladder" { if y > 5 { 600 + y } else { 900 + y } } else { y };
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
        if let Some(new) = plan.get(&(c.x, c.y, c.z)).and_then(|w| cell(&at, plan, from, (c.x, c.y, c.z), w)).map(|a| (slot(from, a), a.1, a.2)) { let i = all.partition_point(|a| order(a) < order(&new)); all.insert(i, new); }
    }
}
fn order(a: &(i32, BlockPos, Need)) -> (i32, i32, i32, i32) { (a.0, a.1.y, a.1.x, a.1.z) }
/// 黏在主屋屋頂上、圖上沒有的木板、樓梯磚和半磚，是自己放歪的，要拆掉。
/// 真的發生過：伺服器把一塊木板和一個樓梯磚放到隔壁，屋頂上凸出兩塊，也不算沒蓋好
fn warts(at: impl Fn(BlockPos) -> Option<BlockState>, plan: &Draft, from: BlockPos) -> HashSet<BlockPos> {
    let tiles = plan.iter().filter(|(c, w)| c.1 >= 6 && roof(w, c.1) && aside(from, from + BlockPos::new(c.0, c.1, c.2)) == 0);
    tiles.flat_map(|(&(x, y, z), _)| [(0, 1, 0), (1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1)].map(|d| (x + d.0, y + d.1, z + d.2)))
        .filter(|c| !plan.contains_key(c)).map(|(x, y, z)| from + BlockPos::new(x, y, z))
        .filter(|&p| at(p).is_some_and(|s| { let k = BlockKind::from(s).to_str().trim_start_matches("minecraft:"); ["_planks", "_stairs", "_slab"].iter().any(|e| k.ends_with(e)) && plan.ours.contains(k) })).collect()
}
fn queue(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, plan: &Draft, from: BlockPos) -> Vec<(i32, BlockPos, Need)> {
    let mut all: Vec<(i32, BlockPos, Need)> = plan.iter().filter_map(|(&c, want)| cell(at, plan, from, c, want)).collect();
    // 籬笆的位置在矮樹葉底下的話，旁邊的樹葉會擋住視線，先清掉。真的發生過：樹底下留了 5 格寬的洞，還以為蓋好了
    let leafy: HashSet<BlockPos> = all.iter().filter(|(_, p, _)| kind(wanted(plan, from, *p)).starts_with("oak_fence"))
        .flat_map(|&(_, p, _)| (-1..=1).flat_map(move |x| (-1..=1).flat_map(move |z| (0..=1).map(move |y| p + BlockPos::new(x, y, z)))))
        .filter(|&p| { let c = p - from; !plan.contains_key(&(c.x, c.y, c.z)) && at(p).is_some_and(|s| BlockKind::from(s).to_str().ends_with("_leaves")) }).collect();
    all.extend(leafy.into_iter().map(|p| (-1000 - (p.y - from.y), p, Need::Clear)));
    all.extend(warts(at, plan, from).into_iter().map(|p| (-1000 - (p.y - from.y), p, Need::Clear)));
    all.extend(trees(at, plan, from));
    all.extend(plan.doors.iter().flat_map(|&(door, out)| stoop(at, plan, from, door, out)).map(|p| (-1000 - (p.y - from.y), p, Need::Clear)));
    for &(x, z) in &plan.level {
        let spot = |y: i32| from + BlockPos::new(x, y, z);
        let free = |y: i32| !plan.contains_key(&(x, y, z));
        let yard = !plan.ponds.is_empty() && estate::enclosed((x, 0, z));
        let wet = |p: BlockPos| at(p).is_some_and(crate::go::wet);
        // 擋著水的土不挖，挖了水會流進來
        let dam = |y: i32| [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(a, c)| wet(spot(y) + BlockPos::new(a, 0, c))) || wet(spot(y + 1));
        // 爬高墊的石頭有時候沒收回來，立在旁邊很醜，莊園裡的一起清
        let perch = |s: BlockState| yard && matches!(BlockKind::from(s), BlockKind::Cobblestone | BlockKind::CobbledDeepslate | BlockKind::Netherrack);
        let dig: Vec<i32> = (0..HIGH).filter(|&y| free(y) && at(spot(y)).is_some_and(|s| soil(s) || perch(s)) && !dam(y)).collect();
        // 坡上和窪地裡的樹要先砍，不然會浮在半空中，或擋住填土的地方
        let sunk = (-DEEP..0).find(|&y| free(y) && at(spot(y)).is_some_and(|s| BlockKind::from(s).to_str().ends_with("_log")));
        if let Some(low) = sunk.or(dig.first().copied()) { all.extend((low..HIGH + 14).filter(|&y| free(y) && at(spot(y)).is_some_and(|s| BlockKind::from(s).to_str().ends_with("_log"))).map(|y| (-3000 + y, spot(y), Need::Clear))); }
        all.extend(dig.into_iter().map(|y| (-1000 - y, spot(y), Need::Clear)));
        if plan.ponds.contains(&(x, z)) && wet(spot(-1)) { continue; }
        // 比地面低的從底下一層一層填上來。站在上面看不到邊緣的側面，懸空的補不了
        // 真的發生過：洞裡有落葉堆就以為不是空的，莊園裡兩百多個洞都沒填
        let core = !plan.ponds.is_empty() && aside(from, spot(0)) == 0;
        let junk = |y: i32| at(spot(y)).is_some_and(|s| litter(s, core));
        // 拆剩的柵欄，圖上沒有的收掉
        if core { all.extend((0..HIGH).filter(|&y| free(y) && at(spot(y)).is_some_and(rail)).map(|y| (-1000 - y, spot(y), Need::Clear))); }
        let hole = |y: i32| at(spot(y)).is_some_and(|s| s.is_air() || crate::go::wet(s)) || junk(y);
        let deep = (1..=DEEP).find(|&k| !hole(-k));
        // 深的湖從岸上搆不到底，就只鋪最上面一層，從岸邊一格一格往外鋪，見 brink
        if wet(spot(-1)) && deep.is_none_or(|k| k > SHALLOW) || lid(&at, spot(-1)) { if hole(-1) && free(-1) { all.push((-1, spot(-1), Need::Put)); } continue; }
        // 深不見底的洞，只從旁邊鋪上最上面一層
        let Some(deep) = deep else { if !plan.ponds.is_empty() && hole(-1) && free(-1) && !junk(-1) { all.push((-1, spot(-1), Need::Put)); } continue };
        if deep > 1 { all.extend((-DEEP..3).filter(|&y| free(y) && at(spot(y)).is_some_and(|s| BlockKind::from(s).to_str().ends_with("_leaves"))).map(|y| (-2000 + y, spot(y), Need::Clear))); }
        all.extend((1..deep).filter(|&k| free(-k)).map(|k| if junk(-k) { (-1000 + k, spot(-k), Need::Clear) } else { (-1, spot(-k), Need::Put) }));
    }
    // 要砍的樹幹被樹葉包住，看不到也砍不到，擋住的樹葉先清。
    // 真的發生過：廣場上空剩兩截樹幹，三個小時都砍不掉，一直算沒整平，就不蓋新的
    let hid: HashSet<BlockPos> = all.iter().filter(|a| a.2 == Need::Clear && at(a.1).is_some_and(|s| BlockKind::from(s).to_str().ends_with("_log")))
        .flat_map(|a| (1..=3).map(move |k| a.1.down(k)).chain([(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().flat_map(move |(x, z)| (-1..=0).map(move |y| a.1 + BlockPos::new(x, y, z)))))
        .filter(|&p| { let c = p - from; !plan.contains_key(&(c.x, c.y, c.z)) && at(p).is_some_and(|s| BlockKind::from(s).to_str().ends_with("_leaves")) }).collect();
    let had: HashSet<BlockPos> = all.iter().map(|a| a.1).collect();
    all.extend(hid.into_iter().filter(|p| !had.contains(p)).map(|p| (-3500 + p.y - from.y, p, Need::Clear)));
    // 自己以前隨手放的工作台，壓在設計圖上的也收掉
    all.extend(plan.spots.iter().flat_map(|&(x, z)| (0..3).map(move |y| (x, y, z))).filter(|&(x, y, z)| at(from + BlockPos::new(x, y, z)).is_some_and(|s| BlockKind::from(s) == BlockKind::CraftingTable) && !plan.contains_key(&(x, y, z)))
        .map(|(x, y, z)| (-1500, from + BlockPos::new(x, y, z), Need::Clear)));
    for a in &mut all { a.0 = slot(from, *a); }
    all.sort_by_key(order);
    all
}

/// 柵欄和柵欄門
fn rail(s: BlockState) -> bool { let k = BlockKind::from(s).to_str(); k.ends_with("_fence") || k.ends_with("_fence_gate") }
/// 長在或掉在洞裡的東西：落葉堆、草、花，要先清掉才填得了。莊園裡面連柵欄和小麥也算，外面的可能是別人的。樹苗留著
fn litter(s: BlockState, core: bool) -> bool {
    let k = BlockKind::from(s).to_str();
    if rail(s) || crate::farm::crop(s) { return core; }
    !s.is_air() && !crate::go::wet(s) && s.is_collision_shape_empty() && !["_sapling", "_portal", "_sign", "_banner", "rail"].iter().any(|e| k.ends_with(e))
}
/// 水比這個深，就不從底下填了
const SHALLOW: i32 = 3;
/// 深水上面那一格：自己是空的，往下都是空氣和水，水面離這裡不到 DEEP 格，水又比 SHALLOW 深
fn lid(at: &impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos) -> bool {
    let Some(top) = (0..DEEP).find(|&k| !at(p.down(k)).is_some_and(|s| s.is_air())) else { return false };
    (0..=SHALLOW - top.min(SHALLOW)).all(|k| at(p.down(top + k)).is_some_and(crate::go::wet))
}
/// 往湖上鋪路：站在岸邊哪一格、鋪前面哪一格。只鋪地面那一層，走得到的裡面挑最近的
fn brink(chunks: &ChunkStorage, plan: &Draft, from: BlockPos, me: BlockPos, left: &[(BlockPos, Need)], reach: f64) -> Option<(BlockPos, BlockPos)> {
    let at = |p| chunks.get_block_state(p);
    let loose = |p: BlockPos| at(p).is_some_and(|s| s.is_air() || crate::go::wet(s));
    let all: Vec<BlockPos> = left.iter().filter(|(p, n)| *n == Need::Put && p.y == from.y - 1 && loose(*p) && loose(p.down(1))).map(|a| a.0).collect();
    if all.is_empty() { return None; }
    let walk = flood(plan.unlocked(at, from), me, |p| (p.x - me.x).abs().max((p.z - me.z).abs()) <= 64 && (p.y - from.y).abs() <= 6);
    let mut all: Vec<_> = all.into_iter().flat_map(|p| [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|(x, z)| (p + BlockPos::new(x, 1, z), p)))
        .filter(|(q, _)| q.y == from.y && at(q.down(1)).is_some_and(|s| s.is_collision_shape_full() && !opens(s)))
        .filter_map(|a| Some((*walk.get(&a.0)?, a))).collect();
    // 從近的開始試，第一個放得到的就是了。視線很慢，不要每一格都試
    all.sort_by_key(|(n, (q, p))| (*n, q.x, q.z, p.x, p.z));
    all.into_iter().map(|a| a.1).find(|&(q, p)| put(chunks, leaning(q, p), reach, p, wanted(plan, from, p)).is_some())
}
/// 樓板鋪好以後，屋脊和樓上的牆從底下搆不到：站哪一格、從下往上要先拆哪幾塊樓板，才墊得上去。
/// 拆掉的樓板會照順序排在最後補回來
fn hatch(chunks: &ChunkStorage, plan: &Draft, from: BlockPos, me: BlockPos, left: &[(BlockPos, Need)], reach: f64) -> Option<(BlockPos, Vec<BlockPos>)> {
    let at = |p| chunks.get_block_state(p);
    let high: Vec<BlockPos> = left.iter().filter(|(p, n)| *n == Need::Put && p.y >= from.y + 6 && held(at, *p, wanted(plan, from, *p))).map(|a| a.0).collect();
    if high.is_empty() { return None; }
    let walk = flood(plan.unlocked(at, from), me, |p| (p.x - me.x).abs().max((p.z - me.z).abs()) <= 64);
    walk.iter().filter(|(b, _)| b.y <= from.y + 2 && at(b.down(1)).is_some_and(|s| s.is_collision_shape_full())).filter_map(|(&b, &n)| {
        let near: Vec<BlockPos> = high.iter().filter(|p| (p.x - b.x).abs().max((p.z - b.z).abs()) <= 4).copied().collect();
        let (mut cut, mut best) = (vec![], None);
        // 一格一格往上看：這麼高的時候看得到幾件
        for h in 1..=near.iter().map(|p| p.y).max()? - b.y {
            let p = b.up(h + 1); // 頭
            if !at(p).is_some_and(covers) {
                let c = p - from;
                if !inner(plan, (c.x, c.y, c.z)) || foreign(at(p)?, "air", &plan.ours) { break; }
                cut.push(p);
            }
            if cut.is_empty() { continue; }
            let perch = Perch { base: b, high: h };
            let gain = near.iter().filter(|&&p| can(chunks, perch, reach, p, Need::Put, wanted(plan, from, p)).is_some()).count();
            if gain > 0 && best.as_ref().is_none_or(|(g, _)| gain > *g) { best = Some((gain, cut.clone())); }
        }
        best.map(|(gain, cut)| ((std::cmp::Reverse(gain), cut.len(), n, b.x, b.z), b, cut))
    }).min_by_key(|a| a.0).map(|a| (a.1, a.2))
}
/// 站在 base 邊邊蹲著，半個身體在外面的時候，眼睛在哪裡
fn leaning(base: BlockPos, p: BlockPos) -> Vec3 { let d = p.up(1) - base; base.center_bottom() + Vec3::new(d.x as f64 * crate::trek::EDGE, 1.27, d.z as f64 * crate::trek::EDGE) }

/// 門口被土坡或舊田埋住的話，要挖掉哪些才走得出去：門前面一格，再往旁邊或往前一階一階上去。
/// 真的發生過：附魔區的門外就是坡，蓋好了也進不去
fn stoop(at: impl Fn(BlockPos) -> Option<BlockState>, plan: &Draft, from: BlockPos, (x, y, z): (i32, i32, i32), out: (i32, i32)) -> Vec<BlockPos> {
    let earthy = |s: BlockState| soil(s) || BlockKind::from(s) == BlockKind::Farmland || crate::farm::crop(s);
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
    let crops: Vec<BlockPos> = dig.iter().map(|p| p.up(1)).filter(|p| at(*p).is_some_and(crate::farm::crop)).collect();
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
pub fn dips(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, eye: Vec3, w: BlockPos) -> Option<Vec3> {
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
        crate::go::reach(at, fence, &wickets(), me, w, |p| (p - w).length_squared() < 30 && dips(at, p.center_bottom().up(1.62), w).is_some())
    };
    let Some(path) = path else { return Ok(false) };
    crate::go::tread(bot, &path, false).await?;
    act::halt(bot, see::block_at(bot.position()?)).await?;
    let eye = bot.eye_position()?;
    let point = { let world = bot.world()?; let world = world.read(); dips(|p| world.get_block_state(p), eye, w) }.ok_or("看不到那格水")?;
    bot.hold(ItemKind::Bucket)?;
    act::face(bot, point).await?;
    act::use_held(bot)?;
    for _ in 0..20 { bot.wait_ticks(1).await; if !springs_at(bot, w)? { println!("        把底下的水撈走了，在 {} {} {}", w.x, w.y, w.z); bot.wait_ticks(100).await; return Ok(true); } }
    let (me, eye) = (bot.position()?, bot.eye_position()?);
    Err(format!("水沒撈起來：站在 {:.2} {:.2} {:.2}，眼睛 {:.2} {:.2} {:.2}，看著 {:.2} {:.2} {:.2}", me.x, me.y, me.z, eye.x, eye.y, eye.z, point.x, point.y, point.z).into())
}
fn springs_at(bot: &Client, w: BlockPos) -> azalea::Result<bool> { Ok(BlockKind::from(act::block(bot, w)?) == BlockKind::Water && act::block(bot, w)?.to_trait().property_map().get("level").is_some_and(|l| *l == "0")) }
/// 拿掉已經蓋了房子的田
pub fn unbury(farms: &mut Vec<crate::farm::Farm>) { if let Some(site) = Site::load() { let plan = site.draft(); farms.retain(|f| !buried(&plan, site.from, f) && !(site.flat && f.spot.y < site.from.y && (aside(site.from, f.spot) == 0 || beyond(site.from, f.spot) && plan.level.contains(&{ let d = f.spot - site.from; (d.x, d.z) })))); } }
/// 這塊田被設計圖上的東西壓住了嗎。大田的耕地在圖上寫的是泥土。
/// 真的發生過：泥土也算壓住，每次讀檔都把兩塊大田刪掉，不認得是自己的田
fn buried(plan: &Draft, from: BlockPos, f: &crate::farm::Farm) -> bool {
    f.plots().into_iter().flat_map(|p| [p, p.down(1)]).any(|p| { let c = p - from; plan.get(&(c.x, c.y, c.z)).is_some_and(|w| !matches!(kind(w), "wheat" | "farmland" | "water") && !(f.big() && kind(w) == "dirt")) })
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
/// 有這一邊的就只留這一邊的
fn here(left: &mut Vec<(BlockPos, Need)>, same: impl Fn(BlockPos) -> bool) { if left.iter().any(|a| same(a.0)) { left.retain(|a| same(a.0)); } }
/// 整地分批做：挖夠一批土才去填，填到沒土再挖。回傳現在是不是在填。
/// 真的發生過：撿到一塊土就跑回去填一個洞，四分鐘都在繞圈。
/// 也發生過：從屋裡開始，外面的都先跳過，就變成在填；剩的洞填不到，土一直用不掉，335 格一整晚都沒挖。所以沒有洞可以填就回去挖
fn hauling(filling: bool, soil: i32, digs: bool, fills: bool, stuffed: bool) -> bool { soil > 0 && (fills || !digs) && (filling || soil >= LOAD || stuffed || !digs) }
/// 整地現在輪不輪得到這件：挖的時候只挖，填的時候只填。不是整地的隨時都可以。
/// 挑站哪裡和站好以後做哪件都要問這個。真的發生過：只有前面那個問，她撿到土以後站在坡上只想填莊園的洞，
/// 搆不到就換地方，一整趟都在走路，什麼都沒做
fn turn(land: bool, need: Need, filling: bool) -> bool { !land || (need == Need::Put) == filling }
/// 整地挑下一格的時候，最多看最近的幾格
const CLOSE: usize = 150;
/// 一批土有幾塊
const LOAD: i32 = 192;
/// 先做哪件都一樣的，從近的開始，不要在兩頭跑來跑去
fn nearest(plan: &Draft, from: BlockPos, me: BlockPos, left: &mut [(BlockPos, Need)]) {
    // 挖土坡從近的一小塊開始，一塊裡面從上往下。真的發生過：照整個帝國的高低排，東西兩頭一直跑
    if left.iter().all(|(p, need)| { let d = *p - from; *need == Need::Clear && !plan.contains_key(&(d.x, d.y, d.z)) }) && !plan.ponds.is_empty() { left.sort_by_key(|(p, _)| ((p.x - me.x).abs().max((p.z - me.z).abs()) / 6, -p.y, (*p - me).length_squared())); }
    // 外城一排很長，低的先，同一層的從近的開始
    if left.iter().all(|(p, n)| *n == Need::Put && beyond(from, *p) && p.y >= from.y) { left.sort_by_key(|(p, _)| (p.y, (*p - me).length_squared())); }
    if left.iter().all(|(p, _)| ["oak_fence", "oak_fence_gate", "dirt", "torch"].contains(&kind(wanted(plan, from, *p)))) { left.sort_by_key(|(p, _)| (*p - me).length_squared()); }
}
/// 這件事從這裡做得到的話，要看哪一點、點哪一塊
fn can(chunks: &ChunkStorage, perch: Perch, reach: f64, at: BlockPos, need: Need, want: &str) -> Option<(BlockPos, Vec3)> {
    if perch.fills(at) || at == perch.base.down(1) { return None; }
    if (at.center() - perch.eye()).length() > reach + 1. { return None; }
    match need {
        Need::Clear => act::sight(chunks, perch.eye(), reach, at, false).or_else(|| veiled(chunks, perch.eye(), reach, at)).map(|p| (at, p)),
        Need::Put => put(chunks, perch.eye(), reach, at, want),
        // 站在同一個地方拆得到也補得回去才動手。真的試過：拆了一塊補不回去，後面三百多塊都卡住
        Need::Swap => act::sight(chunks, perch.eye(), reach, at, false).filter(|_| place(chunks, perch.eye(), reach, at, want, true).is_some_and(|(_, p)| !perch.blind(p))).map(|p| (at, p)),
    }.filter(|(_, p)| !perch.blind(*p))
}

/// 一次最少看幾件做不到的才能停。高的建築一次有幾百件搆不到，全部看完要好幾秒，人會站著發呆
const LOOKS: usize = 24;
/// 看了這麼多毫秒才停。看得快就多看幾件，不然每 24 件就把整張圖重算一次。
/// 真的發生過：外城整地剩兩千多格，一趟跳過了 374 次 24 件，遊戲一直卡住
const GLANCE: u128 = 80;
/// 六面都被整塊的方塊包住，站在哪裡都看不到
fn walled(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos) -> bool { [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)].iter().all(|&(x, y, z)| at(p + BlockPos::new(x, y, z)).is_some_and(|s| s.is_collision_shape_full())) }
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
/// 有材料的 all 裡面，哪些貼得上去：旁邊已經有東西，或旁邊那塊這次也放得了。
/// 真的發生過：城牆的牆腳沒有深板岩，每趟都帶 250 個鵝卵石去蓋上面幾排，一塊也貼不上去
fn sticks(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, plan: &Plan, from: BlockPos, all: Vec<BlockPos>) -> HashSet<BlockPos> {
    let (each, mut good): (HashSet<BlockPos>, HashSet<BlockPos>) = (all.iter().copied().collect(), HashSet::new());
    let mut todo = all;
    while let Some(p) = todo.pop() {
        // 這次放得了的，先當成已經放好。火把只能插在上面，柱子只能順著長，所以每一塊都照 held 看
        if good.contains(&p) || !held(|q| if good.contains(&q) { Some(BlockKind::Stone.into()) } else { at(q) }, p, wanted(plan, from, p)) { continue; }
        good.insert(p);
        todo.extend([(0, 1, 0), (0, -1, 0), (1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1)].map(|(x, y, z)| p + BlockPos::new(x, y, z)).into_iter().filter(|q| each.contains(q)));
    }
    good
}
/// 走得到角樓的一層，就爬得到同一座的別層。爬一格算走 3 步
fn upstairs(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, plan: &Draft, from: BlockPos, walk: &mut HashMap<BlockPos, i32>, near: impl Fn(BlockPos) -> bool) {
    // 人可能在樓上：先爬下來，才走得到別座
    for _ in 0..2 { for n in 0..estate::CORNERS.len() {
        let open: Vec<(i32, BlockPos)> = loft::LEVELS.iter().map(|&y| (y, loft::landing(from, n, y))).filter(|a| near(a.1) && loft::open(at, from, n, a.0)).collect();
        let Some((y, cost)) = open.iter().filter_map(|(y, p)| Some((*y, *walk.get(p)?))).min_by_key(|a| a.1) else { continue };
        for (to, p) in open {
            if walk.contains_key(&p) { continue; }
            for (q, k) in flood(plan.unlocked(at, from), p, |q| near(q) && (to == 0 || loft::on(from, q) == Some((n, to)))) {
                let k = cost + (to - y).abs() * 3 + k;
                walk.entry(q).and_modify(|a| *a = (*a).min(k)).or_insert(k);
            }
        }
    } }
}
/// 下一次站哪裡最划算：先挑最前面做得到的那件事，再從站得到的地方選一次能做最多件的。
/// 都做不到的話，回傳看過哪幾件
#[cfg(test)]
fn next(chunks: &ChunkStorage, plan: &Draft, from: BlockPos, me: BlockPos, left: &[(BlockPos, Need)], reach: f64, bad: &HashSet<(Perch, BlockPos)>) -> Result<Perch, Vec<BlockPos>> { next_in(8, chunks, plan, from, me, left, reach, bad) }
/// 在城牆的另一邊做得到的，要繞過整面牆，範圍放大到整座城
const ROUND: i32 = estate::LAND;
/// 同上，around 是站的地方最多離要做的和人多遠
#[allow(clippy::too_many_arguments)]
fn next_in(around: i32, chunks: &ChunkStorage, plan: &Draft, from: BlockPos, me: BlockPos, left: &[(BlockPos, Need)], reach: f64, bad: &HashSet<(Perch, BlockPos)>) -> Result<Perch, Vec<BlockPos>> {
    let at = |p| chunks.get_block_state(p);
    let want = |p: BlockPos| wanted(plan, from, p);
    let Some(&(first, _)) = left.first() else { return Err(vec![]) };
    let (lo, hi) = left.iter().fold((first, first), |(a, b), (p, _)| (BlockPos::new(a.x.min(p.x), a.y.min(p.y), a.z.min(p.z)), BlockPos::new(b.x.max(p.x), b.y.max(p.y), b.z.max(p.z))));
    let near = |pad: i32| move |p: BlockPos| (lo.x.min(me.x) - pad..=hi.x.max(me.x) + pad).contains(&p.x) && (lo.z.min(me.z) - pad..=hi.z.max(me.z) + pad).contains(&p.z) && (lo.y.min(me.y).min(from.y) - 6..=hi.y.max(me.y) + 6).contains(&p.y);
    let look = |pad: i32| { let mut walk = flood(plan.unlocked(at, from), me, near(pad)); upstairs(at, plan, from, &mut walk, near(pad)); walk };
    let mut walk = look(around);
    // 一件都走不近的話，可能要繞過整圈籬笆，範圍放大再看一次
    if around < 40 && !left.iter().any(|(t, _)| walk.keys().any(|p| (p.x - t.x).abs() <= 4 && (p.z - t.z).abs() <= 4)) { walk = look(40); }
    // 門口走得過去，但不站在那裡做事
    walk.retain(|p, _| { let d = *p - from; !plan.lodges.contains(&(d.x, d.y, d.z)) });
    let mut columns: HashMap<(i32, i32), Vec<(BlockPos, i32)>> = HashMap::new();
    // 只從地面和角樓的樓板開始墊。站到樹上或屋頂上的話，會下不來
    for (&p, &n) in walk.iter().filter(|(p, _)| (p.y <= from.y + 2 || loft::on(from, **p).is_some() || at(p.down(1)).is_some_and(earth)) && loft::hung(at, from, **p).is_none() && !bad.contains(&lost(**p))) { columns.entry((p.x, p.z)).or_default().push((p, n)); }
    let empty = |p| at(p).is_some_and(|s| see::solid(s).is_none());
    let (mut seen, mut tried, begun) = (vec![], 0, std::time::Instant::now());
    for &(target, need) in left {
        seen.push(target);
        if need == Need::Put && !held(at, target, want(target)) { continue; }
        if need != Need::Put && walled(at, target) { continue; }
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
        let good: Vec<(i32, Perch)> = all.into_iter().filter(|(_, p)| can(chunks, *p, reach, target, need, want(target)).is_some()).take(if roof(want(target), target.y - from.y) { 60 } else { 12 }).collect();
        // 蓋屋頂時一根柱子會用到底，所以上面幾格和下來時經過的也算
        let gain = |p: Perch| {
            if !roof(want(target), target.y - from.y) { return left.iter().filter(|(t, n)| !bad.contains(&(p, *t)) && can(chunks, p, reach, *t, *n, want(*t)).is_some()).count() as f32; }
            let tall = (0..=p.high + TALLER).map(|high| Perch { high, ..p }).take_while(|q| q.high <= p.high || empty(q.base.up(q.high - 1)) && empty(q.base.up(q.high + 1))).collect::<Vec<_>>();
            left.iter().filter(|(t, n)| tall.iter().any(|q| !bad.contains(&(*q, *t)) && (t.y - q.feet().y).abs() <= 6 && can(chunks, *q, reach, *t, *n, want(*t)).is_some())).count() as f32
        };
        if let Some(best) = good.into_iter().map(|(c, p)| (gain(p) / (c as f32 + 15.), p)).max_by(|a, b| a.0.total_cmp(&b.0)) { return Ok(best.1); }
        tried += 1;
        if tried >= LOOKS && begun.elapsed().as_millis() >= GLANCE { break; }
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

/// 站好以後先做專程來做的 aim，做完再看同一座角樓還有沒有別的。
/// 真的發生過：到了西北角樓，卻從整張清單最前面的開始挑，那是南牆的火把，在這裡放不到，白爬一趟就下來了
#[allow(clippy::too_many_arguments)]
fn task(chunks: &ChunkStorage, plan: &Draft, from: BlockPos, all: &[(i32, BlockPos, Need)], perch: Perch, reach: f64, aim: &HashSet<BlockPos>, ok: impl Fn(BlockPos, Need, &str) -> bool) -> Option<(BlockPos, Need, BlockPos, Vec3)> {
    let spot = aim.iter().next().and_then(|&p| turret(from, p));
    job(chunks, plan, from, all, perch, reach, |p, need, w| aim.contains(&p) && ok(p, need, w))
        .or_else(|| job(chunks, plan, from, all, perch, reach, |p, need, w| turret(from, p) == spot && ok(p, need, w)))
}

/// 這根柱子再墊高一點，還有沒有東西可以做。有的話回傳要墊到多高。
/// 真的發生過：墊了八格只放一兩個樓梯，就整根拆掉換地方，蓋屋頂十分鐘才放五十塊
fn taller(chunks: &ChunkStorage, plan: &Draft, from: BlockPos, all: &[(i32, BlockPos, Need)], perch: Perch, reach: f64, ok: impl Fn(Perch, BlockPos, Need, &str) -> bool) -> Option<i32> {
    let at = |p| chunks.get_block_state(p);
    for high in perch.high + 1..=perch.high + TALLER {
        if !(at(perch.base.up(high - 1)).is_some_and(covers) && at(perch.base.up(high + 1)).is_some_and(|s| see::solid(s).is_none())) { return None; }
        let up = Perch { high, ..perch };
        if job(chunks, plan, from, all, up, reach, |p, need, w| ok(up, p, need, w)).is_some() { return Some(high); }
    }
    None
}
/// 站在柱子上，最多再往上看幾格
const TALLER: i32 = 3;
/// 主屋的屋頂還沒封完，這件是樓上的地板，先不要鋪，不然會把自己擋在下面。
/// 真的發生過：屋脊剩 14 塊就先鋪好地板，之後拆一塊、放一塊屋脊、又鋪回去，一塊要一分鐘
fn floors(plan: &Draft, from: BlockPos, all: &[(i32, BlockPos, Need)]) -> HashSet<BlockPos> {
    let home = |p: BlockPos| aside(from, p) == 0;
    if !all.iter().any(|&(_, p, need)| need == Need::Put && home(p) && roof(wanted(plan, from, p), p.y - from.y)) { return HashSet::new(); }
    all.iter().filter(|&&(_, p, need)| { let c = p - from; need == Need::Put && home(p) && inner(plan, (c.x, c.y, c.z)) }).map(|a| a.1).collect()
}
/// 屋頂放好 p 以後，隔壁的就有東西可以貼了，不用再跳過。
/// 真的發生過：屋脊一塊貼一塊，每放一塊都要把整張圖跳過一輪才回頭，八分鐘放二十塊
fn beside(later: &mut HashSet<BlockPos>, p: BlockPos) { later.retain(|&q| (q - p).length_squared() > 2); }
/// 現在這個階段是在蓋屋頂嗎。只有蓋屋頂時才把一根柱子用到底：
/// 蓋牆也這樣做的話，牆會一次疊太高，宮殿的屋頂和高牆會有 47 塊放不進去
fn roofy(plan: &Draft, from: BlockPos, all: &[(i32, BlockPos, Need)], perch: Perch, ok: impl Fn(BlockPos) -> bool) -> bool {
    all.iter().find(|a| !perch.fills(a.1) && ok(a.1)).is_some_and(|a| a.2 == Need::Put && roof(wanted(plan, from, a.1), a.1.y - from.y))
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
    crate::trial::save(GROUND, all.iter().map(|((x, z), s)| format!("{x} {z} {s}\n")).collect::<String>())?;
    Ok(n)
}

/// 裝好的門會擋路。什麼都做不了的時候先拆下來，最後會再裝回去
fn doors(at: impl Fn(BlockPos) -> Option<BlockState>, plan: &Plan, from: BlockPos) -> Vec<BlockPos> {
    plan.iter().filter(|(_, w)| gateway(w) && !skip(w)).map(|(&(x, y, z), w)| (from + BlockPos::new(x, y, z), w)).filter(|(p, w)| at(*p).is_some_and(|s| fits(s, w))).map(|a| a.0).collect()
}

/// 莊園在哪裡、牠的喜好種子、田在不在東邊、有了哪些
const SITE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/estate.txt");
/// 有這個檔案，莊園就是先整地再蓋的。裡面有字的話是正在拆，字是拆之前有哪些；拆完就清空
const FLAT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/flat.txt");
/// old 是正在拆的有哪些，不在拆就是空的。flat 是整塊莊園要不要整平
#[derive(Clone, Default)]
struct Site { from: BlockPos, seed: u32, east: bool, done: Vec<Part>, old: Vec<Part>, flat: bool, /** 北邊外城開始了哪幾步，見 north.rs */ north: Vec<usize> }
/// 拆掉重蓋時留著的：本來就在整平後的高度，拆了也是蓋回一樣的。箱子留著，東西才不用搬
const KEEP: [Part; 4] = [Part::Field, Part::Field2, Part::Portal, Part::Shelves];
impl Site {
    fn load() -> Option<Site> {
        let s = std::fs::read_to_string(SITE).ok()?;
        let w: Vec<&str> = s.split_whitespace().collect();
        let n = |i: usize| w.get(i)?.parse::<i32>().ok();
        let flat = std::fs::read_to_string(FLAT).ok();
        let old = flat.as_deref().unwrap_or_default().split_whitespace().filter_map(Part::named).collect();
        let north = std::fs::read_to_string(NORTH).unwrap_or_default().lines().filter_map(north::named).collect();
        Some(Site { north, old, flat: flat.is_some(), from: BlockPos::new(n(0)?, n(1)?, n(2)?), seed: n(3)? as u32, east: n(4)? == 1, done: w[5..].iter().filter_map(|p| Part::named(p)).collect() })
    }
    /// 整理好的設計圖
    fn draft(&self) -> Draft { let mut d: Draft = self.city().into(); if estate::LOOK > 0 && !self.razing() { let was = aging(self.seed, self.east, &self.done, &d.plan); d.restyle(was); } if self.flat { d.flatten(&Taste::new(self.seed, self.east)); if !self.razing() { d.spread(self.seed, self.east, self.from, &owned()); } d.ponds.extend(wells().into_iter().map(|w| (w.x - self.from.x, w.z - self.from.z))); } if self.razing() { d.ours.extend(["oak_fence", "oak_fence_gate", "oak_log", "birch_log", "torch"].map(String::from)); } if !self.north.is_empty() && !self.razing() { d.outward(&self.north); } d.lodges = lodges(&d.plan, &Taste::new(self.seed, self.east)); d }
    /// 正在拆
    fn razing(&self) -> bool { !self.old.is_empty() }
    /// 外圍籬笆還圍著：蓋好了，或正在拆、以前圍過。
    /// 真的發生過：一開始拆就當成沒有籬笆，其實還站著，出門後 10 分鐘都困在莊園裡
    fn fenced(&self) -> bool { self.done.contains(&Part::Fence) || self.old.contains(&Part::Fence) }
    /// 拆的時候的圖：地面以上全部清空，留下箱子、工作台、熔爐，還有 KEEP 那幾樣。地面那層不拆，蓋新的時候不合的自己會換
    fn ruin(&self) -> Plan {
        let t = Taste::new(self.seed, self.east);
        let was = Site { from: self.from, seed: self.seed, east: self.east, done: self.old.clone(), ..Default::default() }.plan();
        let mut stay = estate::design(&t, &KEEP.into_iter().filter(|p| self.old.contains(p)).collect::<Vec<_>>());
        let (x, y, z) = estate::boxes(&t)[0];
        let desk = [(x - 2, y, z), (x - 1, y, z)];
        for (x, y, z) in desk.into_iter().chain(estate::shelves(&t)) { let at = (x + estate::CORE.0, y, z + estate::CORE.1); if let Some(w) = was.get(&at) && w != "air" { stay.insert(at, w.clone()); } }
        for w in stay.values_mut().filter(|w| kind(w) == "farmland") { *w = "dirt".into(); }
        // 籬笆以前跟著低的地方往下圍，那些也要拆，拆完填土
        let low = if self.old.contains(&Part::Fence) { rails() } else { Build::new() };
        was.into_keys().filter(|k| !stay.contains_key(k)).filter_map(|k| if k.1 >= 0 { Some((k, "air".to_string())) } else { low.contains_key(&k).then(|| (k, "dirt".to_string())) }).chain(stay.clone()).collect()
    }
    fn save(&self) -> std::io::Result<()> { crate::trial::save(SITE, format!("{} {} {} {} {} {}\n", self.from.x, self.from.y, self.from.z, self.seed, self.east as i32, self.done.iter().map(|p| p.name()).collect::<Vec<_>>().join(" "))) }
    /// 內城和已經開始的外城
    fn plan(&self) -> Plan { let mut b = self.city(); if !self.razing() { for &n in &self.north { b.extend(north::draw(n).iter().map(|(c, w)| (*c, w.clone()))); } } b }
    /// 田的底土算泥土，翻土是 farm.rs 的事。籬笆照量好的地形圍，設計圖上那個是平的
    fn city(&self) -> Plan {
        if self.razing() { return self.ruin(); }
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
/// 自己的領地。測試的時候不讀真的檔案
fn owned() -> Vec<Area> {
    #[cfg(test)]
    { tests::OWNED.with(|r| r.borrow().clone()) }
    #[cfg(not(test))]
    { claim::load() }
}
/// 自己挖來種甘蔗的水坑，一行一個「x y z」，是水那一格
const WELLS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/wells.txt");
/// 測試的時候沒有水坑，結果才不會跟著這台電腦的紀錄變
pub fn wells() -> Vec<BlockPos> {
    if cfg!(test) { return vec![]; }
    std::fs::read_to_string(WELLS).unwrap_or_default().lines().filter_map(|l| { let n: Vec<i32> = l.split(' ').map(|n| n.parse().ok()).collect::<Option<_>>()?; let [x, y, z] = n[..] else { return None }; Some(BlockPos::new(x, y, z)) }).collect()
}
/// 記下新的水坑，整地才不會把它填掉
pub fn keep_well(w: BlockPos) -> std::io::Result<()> {
    let mut all = wells();
    if !all.contains(&w) { all.push(w); }
    crate::trial::save(WELLS, all.iter().map(|w| format!("{} {} {}\n", w.x, w.y, w.z)).collect::<String>())
}
/// 外圍籬笆照地形算好的每一格，存起來才不會每次算得不一樣。一行是「x y z 方塊」
const RAILS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/rails.txt");
fn rails() -> Build {
    #[cfg(test)]
    { let all = tests::RAILED.with(|r| r.borrow().clone()); if !all.is_empty() { return all; } }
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
/// 籬笆的每一格。要整平的莊園就照整平以後的高度算，只有留著的湖照現在的。
/// 真的發生過：照還沒填的洞算，籬笆埋低一格，東邊沒有一塊平地，就沒有門
fn ring(at: impl Fn(BlockPos) -> Option<BlockState>, site: &Site, ponds: &HashSet<(i32, i32)>) -> Option<Build> {
    let y = site.from.y;
    estate::rails(&Taste::new(site.seed, site.east), |x, z| {
        let (a, b) = ground(&at, site.from.x + x, site.from.z + z, y)?;
        Some(if site.flat && !(b > a && ponds.contains(&(x, z))) { (-1, -1) } else { (a - y, b - y) })
    })
}
/// 照現在的地形算出籬笆，記下來
fn fence_off(bot: &Client, site: &Site) -> Try<bool> {
    let all = {
        let world = bot.world()?;
        let world = world.read();
        let ponds = site.draft().ponds;
        ring(|p| world.get_block_state(p), site, &ponds)
    };
    let Some(all) = all else { return Ok(false) };
    if all == rails() { return Ok(true); }
    println!("        籬笆照地面重新算過，{} 格", all.len());
    crate::trial::save(RAILS, all.iter().map(|((x, y, z), w)| format!("{x} {y} {z} {w}\n")).collect::<String>())?;
    Ok(true)
}
/// 外圍籬笆的門，沒蓋籬笆就是空的
pub fn posterns() -> Vec<BlockPos> {
    let Some(site) = Site::load().filter(|s| s.fenced()) else { return vec![] };
    rails().into_iter().filter(|(_, w)| kind(w) == "oak_fence_gate").map(|((x, y, z), _)| site.from + BlockPos::new(x, y, z)).collect()
}
/// 設計圖上小屋、塔樓的木門，下半格在哪裡。主屋的大門不算：人在屋裡還是屋外要分清楚，用 cross 走
fn lodges(plan: &Plan, t: &Taste) -> Vec<(i32, i32, i32)> {
    let main = estate::entry(t);
    plan.iter().filter(|(c, w)| **c != main && kind(w).ends_with("_door") && prop(w, "half") == Some("lower")).map(|a| *a.0).collect()
}
/// 小屋、塔樓的木門：下半格在哪裡、外面是哪一格（兩邊都是屋裡的就沒有）
type Hut = (BlockPos, Option<BlockPos>);
fn huts() -> Vec<Hut> {
    // 設計圖有一萬多格，每走一段路都重畫太慢，多蓋了一樣才重算
    static SEEN: Mutex<((Vec<Part>, Vec<usize>), Vec<Hut>)> = Mutex::new(((vec![], vec![]), vec![]));
    let Some(site) = Site::load().filter(|s| !s.razing()) else { return vec![] };
    let mut seen = SEEN.lock().unwrap();
    if seen.0.0 != site.done || seen.0.1 != site.north {
        let plan = site.draft();
        let real = |(x, y, z): (i32, i32, i32)| site.from + BlockPos::new(x, y, z);
        let out = |c: &(i32, i32, i32)| plan.doors.iter().find(|d| d.0 == *c).map(|&((x, y, z), (a, b))| real((x + a, y, z + b)));
        *seen = ((site.done.clone(), site.north.clone()), plan.lodges.iter().map(|c| (real(*c), out(c))).collect());
    }
    seen.1.clone()
}
/// 走得過去的門：外圍籬笆的，和小屋、塔樓的木門。走到的時候會自己開，過了再關
pub fn wickets() -> Vec<BlockPos> { posterns().into_iter().chain(huts().into_iter().map(|h| h.0)).collect() }
/// 人關在小屋裡的話，門外是哪一格。AI 自己走路的時候不會開門，要先走出來
fn shut_in(at: impl Fn(BlockPos) -> Option<BlockState>, all: &[Hut], me: BlockPos) -> Option<BlockPos> {
    let near: Vec<(BlockPos, BlockPos)> = all.iter().filter(|h| crate::nether::apart(h.0, me) <= 12).filter_map(|h| Some((h.0 + (h.0 - h.1?), h.1?))).collect();
    if near.is_empty() { return None; }
    let seen = flood(at, me, |p| crate::nether::apart(p, me) <= 14);
    near.into_iter().find(|(inner, outer)| seen.contains_key(inner) && !seen.contains_key(outer)).map(|a| a.1)
}
/// 同上，看現在的位置
pub fn cooped(bot: &Client) -> azalea::Result<Option<BlockPos>> {
    let (me, all) = (see::block_at(bot.position()?), huts());
    let world = bot.world()?;
    let world = world.read();
    Ok(shut_in(|p| world.get_block_state(p), &all, me))
}
/// 圍在外圍籬笆裡面嗎
pub fn enclosed(p: BlockPos) -> bool { Site::load().filter(|s| s.fenced()).is_some_and(|s| { let d = p - s.from; estate::enclosed((d.x, d.y, d.z)) }) }
/// 門的裡面和外面那一格
fn sides(gate: BlockPos) -> (BlockPos, BlockPos) {
    let all = [gate.north(1), gate.south(1), gate.east(1), gate.west(1)];
    let inner = all.into_iter().find(|&p| enclosed(p)).unwrap_or(all[0]);
    (inner, gate + (gate - inner))
}
/// 門底下和裡外兩格都站得住才走得過。太遠看不到的先當成可以。
/// 真的發生過：西門外面的地低兩格，門外那格是懸空的，每次都在門前來回走一分鐘
fn usable(at: impl Fn(BlockPos) -> Option<BlockState>, (inner, outer): (BlockPos, BlockPos)) -> bool {
    let gate = BlockPos::new((inner.x + outer.x) / 2, inner.y, (inner.z + outer.z) / 2);
    at(gate.down(1)).is_none_or(|s| s.is_collision_shape_full()) && [inner, outer].into_iter().all(|p| at(p.down(1)).is_none_or(|s| s.is_collision_shape_full()) && [p, p.up(1)].into_iter().all(|q| at(q).is_none_or(|s| s.is_collision_shape_empty())))
}
fn ways(bot: &Client) -> azalea::Result<Vec<BlockPos>> {
    let world = bot.world()?;
    let world = world.read();
    let at = |p| world.get_block_state(p);
    let gates = posterns().into_iter().filter(|&g| usable(at, sides(g)));
    Ok(gates.chain(Site::load().filter(|s| s.razing() && s.fenced()).map_or(vec![], |s| gaps(at, s.from))).collect())
}
/// 籬笆拆到一半，已經拆開、走得過去的缺口。地面可能挖過或填過，所以高低都看
fn gaps(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, from: BlockPos) -> Vec<BlockPos> {
    let (x, z, n) = (estate::CORE.0, estate::CORE.1, estate::SIZE);
    // 角落的裡面那格不在莊園裡，不算
    let edge = estate::rim(x, z, n, n).filter(|&(a, c)| (a == x || a == x + n - 1) != (c == z || c == z + n - 1));
    let open = |p: BlockPos| at(p.down(1)).is_some_and(|s| s.is_collision_shape_full()) && [p, p.up(1)].into_iter().all(|q| at(q).is_some_and(|s| s.is_collision_shape_empty() && !crate::go::wet(s)));
    edge.flat_map(|(a, c)| (-6..=12).map(move |y| from + BlockPos::new(a, y, c))).filter(|&p| { let d = p - from; let (dx, dz) = if d.x == x { (-1, 0) } else if d.x == x + n - 1 { (1, 0) } else if d.z == z { (0, -1) } else { (0, 1) }; [p, p + BlockPos::new(dx, 0, dz), p - BlockPos::new(dx, 0, dz)].into_iter().all(open) }).collect()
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
pub async fn go_out(bot: &Client, fence: &Fence) -> Try {
    if let Some(out) = cooped(bot)? { crate::go::hop(bot, fence, out, 60).await?; }
    let me = see::block_at(bot.position()?);
    go_out_to(bot, fence, me).await
}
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
    if !enclosed(me) { return Ok(()); }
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
/// 填深的洞用什麼都行，照這個順序拿。最上面那層要用土，才種得了花
const RUBBLE: [ItemKind; 6] = [ItemKind::Netherrack, ItemKind::Tuff, ItemKind::Dirt, ItemKind::Andesite, ItemKind::CobbledDeepslate, ItemKind::Cobblestone];
/// 是整地要填的洞，而且上面還會蓋一層
fn deep(plan: &Plan, from: BlockPos, p: BlockPos) -> bool { let d = p - from; d.y < -1 && !plan.contains_key(&(d.x, d.y, d.z)) }
/// 是整地要填的洞，最上面那層沒有土的時候用鵝卵石也行。上面要種東西的不行，beds 是整個帝國要種東西的地方
fn paved(plan: &Plan, from: BlockPos, p: BlockPos, beds: &HashSet<(i32, i32)>) -> bool { let d = p - from; !beyond(from, p) && d.y == -1 && !plan.contains_key(&(d.x, d.y, d.z)) && !beds.contains(&(d.x, d.z)) }
/// 整個帝國要種花、草、小麥的地方，連還沒蓋的也算
fn beds() -> &'static HashSet<(i32, i32)> {
    static BEDS: std::sync::OnceLock<HashSet<(i32, i32)>> = std::sync::OnceLock::new();
    BEDS.get_or_init(|| Site::load().map_or(HashSet::new(), |s| planted(&estate::design(&Taste::new(s.seed, s.east), &PARTS))))
}
fn planted(plan: &Plan) -> HashSet<(i32, i32)> {
    let soft = |k: &str| ["cornflower", "oxeye_daisy", "dandelion", "poppy", "short_grass", "tall_grass", "fern", "wheat"].contains(&k) || k.ends_with("_sapling") || k.ends_with("_tulip");
    plan.iter().filter(|(c, w)| c.1 == 0 && soft(kind(w))).map(|(c, _)| (c.0, c.2)).collect()
}
/// 身上的鵝卵石可以拿幾個去填洞：墊腳的和等一下蓋房子要用的先留著
fn stones(bot: &Client, owed: i32) -> i32 { (have(bot, ItemKind::Cobblestone).unwrap_or(0) - 64 - owed).max(0) }
/// 還沒放的東西裡要幾個鵝卵石
fn owed(plan: &Plan, from: BlockPos, all: &[(i32, BlockPos, Need)]) -> i32 { all.iter().filter(|a| a.2 == Need::Put && kind(wanted(plan, from, a.1)) == "cobblestone").count() as i32 }
/// 這一格要拿什麼來放，身上沒有就是 None
fn stuff(bot: &Client, plan: &Plan, from: BlockPos, p: BlockPos) -> Option<ItemKind> {
    let has = |i: &ItemKind| have(bot, *i).is_ok_and(|n| n > 0);
    if deep(plan, from, p) { RUBBLE.into_iter().find(has) } else { item(wanted(plan, from, p)).filter(has).or_else(|| (paved(plan, from, p, beds()) && has(&ItemKind::Cobblestone)).then_some(ItemKind::Cobblestone)) }
}
fn have(bot: &Client, k: ItemKind) -> azalea::Result<i32> { act::count(bot, &vec![k].into()) }

/// 最後決定要蓋的那一樣，給畫面看
pub fn newest() -> Option<&'static str> { let site = Site::load()?; site.north.last().map(|&n| north::name(n)).or(site.done.last().map(|p| p.name())) }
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
/// 要換掉的舊箱子，和紀錄是第幾個：木桶、放歪的，還有最高那格的。最高的先，它們壓著底下的箱子
pub fn relics(bot: &Client) -> Try<Vec<(usize, BlockPos)>> {
    let Some(site) = Site::load() else { return Ok(vec![]) };
    let t = Taste::new(site.seed, site.east);
    // 最高那格的編號從 50 開始，才不會跟梯子旁邊那兩排撞到
    let top = estate::boxes(&t).into_iter().enumerate().map(|(i, (x, _, z))| (crate::boxes::TOP + i, (x, estate::LAYERS, z)));
    let mut all: Vec<(usize, (i32, i32, i32))> = top.chain(estate::shelves(&t).into_iter().enumerate()).collect();
    all.sort_by_key(|a| -a.1.1);
    let mut old = vec![];
    for (i, (x, h, z)) in all {
        let p = site.from + BlockPos::new(x + estate::CORE.0, h, z + estate::CORE.1);
        let s = act::block(bot, p)?;
        if relic(s, h) { old.push((i, p)); }
    }
    Ok(old)
}
/// 分類箱的位置裡還空著的
pub fn bays(bot: &Client) -> Try<Vec<BlockPos>> {
    let Some(site) = Site::load() else { return Ok(vec![]) };
    let plan = site.draft();
    let all = estate::shelves(&Taste::new(site.seed, site.east)).into_iter().map(|(x, y, z)| (x + estate::CORE.0, y, z + estate::CORE.1)).filter(|c| plan.get(c).is_some_and(|w| kind(w) == "chest"));
    let mut open = vec![];
    for (x, y, z) in all { let p = site.from + BlockPos::new(x, y, z); if act::block(bot, p)?.is_air() { open.push(p); } }
    Ok(open)
}
/// 站在前面放一個箱子。後面沒有牆的話，要點底下箱子的頂面，站在地上看不到，就墊高一格再放
pub async fn rack(bot: &Client, p: BlockPos) -> Try {
    let did = shelve(bot, p).await;
    if !did.as_ref().is_err_and(|e| e.to_string() == NOSPOT) { return did; }
    act::up(bot).await?;
    let did = shelve(bot, p).await;
    act::down(bot).await?;
    did
}
const NOSPOT: &str = "這裡放不到箱子";
/// 要蹲著，不然會跟旁邊的合成大箱子；正面要朝著房間
async fn shelve(bot: &Client, p: BlockPos) -> Try {
    bot.hold(ItemKind::Chest)?;
    bot.set_crouching(true);
    let did = async {
        bot.wait_ticks(4).await;
        let eye = bot.eye_position()?;
        let reach = bot.attributes()?.block_interaction_range.calculate();
        let (wall, point) = { let world = bot.world()?; let world = world.read(); put(&world.chunks, eye, reach, p, estate::CASE) }.ok_or(NOSPOT)?;
        act::face(bot, point).await?;
        bot.block_interact(wall);
        for _ in 0..12 { bot.wait_ticks(1).await; if BlockKind::from(act::block(bot, p)?) == BlockKind::Chest { return Ok(()); } }
        Err("箱子沒放上去".into())
    }.await;
    bot.set_crouching(false);
    bot.wait_ticks(3).await;
    did
}
/// 別的地方的舊木桶，設計圖已經改成箱子了。編號從 100 開始，不會跟分類箱的紀錄撞到
pub fn casks(bot: &Client) -> Try<Vec<(usize, BlockPos)>> {
    let Some(site) = Site::load().filter(|s| !s.razing()) else { return Ok(vec![]) };
    let world = bot.world()?;
    let world = world.read();
    let mut all: Vec<BlockPos> = site.draft().iter().filter(|(_, w)| kind(w) == "chest").map(|(&(x, y, z), _)| site.from + BlockPos::new(x, y, z)).filter(|&p| world.get_block_state(p).is_some_and(|s| BlockKind::from(s) == BlockKind::Barrel)).collect();
    all.sort_by_key(|p| (-p.y, p.x, p.z));
    Ok(all.into_iter().enumerate().map(|(i, p)| (100 + i, p)).collect())
}
fn relic(s: BlockState, h: i32) -> bool { matches!(BlockKind::from(s), BlockKind::Chest | BlockKind::Barrel) && (h >= estate::LAYERS || BlockKind::from(s) == BlockKind::Barrel || {
    // fits 不看箱子的方向，這裡自己比：朝哪邊、有沒有合成大箱子
    let has = s.to_trait().property_map();
    ["facing", "type"].iter().any(|key| prop(estate::CASE, key).is_some_and(|v| has.iter().any(|(a, b)| a == key && *b != v)))
}) }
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
    // 沒有門，或旁邊的牆還沒蓋，直接走就好
    if BlockKind::from(act::block(bot, door)?) != BlockKind::OakDoor && (out || site.razing() || see::solid(act::block(bot, door.west(1))?).is_none()) { return Ok(false); }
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
/// 測試用：讀網頁 /blocks 存下來的真地形（環境變數 NOW 是檔名），搬到 0 附近，座標才放得進小的地圖。回傳地圖和搬了多少
#[cfg(test)]
pub fn recorded() -> Option<(azalea::world::PartialChunkStorage, ChunkStorage, BlockPos)> {
    use azalea::{core::position::ChunkPos, world::Chunk};
    let raw = std::fs::read(std::env::var("NOW").ok()?).unwrap();
    let cut = raw.iter().position(|b| *b == b'\n').unwrap();
    let v: serde_json::Value = serde_json::from_slice(&raw[..cut]).unwrap();
    let n = |x: &serde_json::Value| x.as_i64().unwrap() as i32;
    let (w, h, low) = (n(&v["w"]), n(&v["h"]), n(&v["at"][1]));
    let kinds: Vec<Option<BlockState>> = v["names"].as_array().unwrap().iter().map(|s| estate::state(s.as_str().unwrap().trim_end())).collect();
    let (mut near, mut chunks) = (azalea::world::PartialChunkStorage::new(8), ChunkStorage::default());
    for x in 0..7 { for z in 0..7 { near.set(&ChunkPos::new(x, z), Some(Chunk::default()), &mut chunks); } }
    for y in 0..h { for z in 0..w { for x in 0..w {
        let i = cut + 1 + ((y * w + z) * w + x) as usize * 2;
        if let Some(s) = kinds[u16::from_le_bytes([raw[i], raw[i + 1]]) as usize] { chunks.set_block_state(BlockPos::new(x, low + y, z), s); }
    } } }
    Some((near, chunks, BlockPos::new(n(&v["at"][0]), 0, n(&v["at"][2]))))
}
/// 新家的工作台，在分類箱西邊兩格
pub fn table() -> Option<BlockPos> {
    let site = Site::load().filter(|s| s.done.contains(&Part::House))?;
    let (x, y, z) = estate::boxes(&Taste::new(site.seed, site.east))[0];
    Some(site.from + BlockPos::new(x + estate::CORE.0 - 2, y, z + estate::CORE.1))
}
/// 設計圖上這種家具在哪裡，家裡的在前面。拆房子的時候都不算
pub fn placed(what: &str) -> Vec<BlockPos> {
    let Some(site) = Site::load().filter(|s| !s.razing()) else { return vec![] };
    let mut all: Vec<BlockPos> = site.plan().iter().filter(|(_, w)| kind(w) == what).map(|(&(x, y, z), _)| site.from + BlockPos::new(x, y, z)).collect();
    all.sort_by_key(|p| (!indoors(p.south(1)), p.x, p.z));
    all
}
pub fn indoors(p: BlockPos) -> bool {
    Site::load().filter(|s| s.done.contains(&Part::House)).is_some_and(|s| { let d = p - s.from; estate::indoors(&Taste::new(s.seed, s.east), (d.x, d.y, d.z)) })
}

/// 上次離開時還差幾件，用來看出房子有沒有被弄壞
const LEFT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/left.txt");
/// 上次離開時還沒做的是哪幾格，和被弄壞、還沒修好的是哪幾格。一行一格
const UNDONE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/undone.txt");
const HURT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/hurt.txt");
type Cells = HashSet<BlockPos>;
fn cells(file: &str) -> Option<Cells> {
    Some(std::fs::read_to_string(file).ok()?.lines().filter_map(|l| { let n: Vec<i32> = l.split(' ').filter_map(|n| n.parse().ok()).collect(); let [x, y, z] = n[..] else { return None }; Some(BlockPos::new(x, y, z)) }).collect())
}
fn note(file: &str, all: &Cells) -> std::io::Result<()> { crate::trial::save(file, all.iter().map(|p| format!("{} {} {}\n", p.x, p.y, p.z)).collect::<String>()) }
/// 設計圖的指紋，記在 undone.txt 第一行。哪一格要放什麼改了，就會不一樣
fn stamp(plan: &Draft) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    // 前面的數字是數法的版本，數法改了就加一，不然舊的紀錄會被當成弄壞的
    format!("圖2 {} {:016x}", plan.level.len(), plan.iter().fold(0u64, |n, c| { let mut h = DefaultHasher::new(); c.hash(&mut h); n ^ h.finish() }))
}
/// 上次離開時還差幾件。設計圖或數法改過就不能比
fn left(plan: &Draft) -> Option<i32> { std::fs::read_to_string(UNDONE).ok().filter(|s| s.lines().next() == Some(&stamp(plan)))?; std::fs::read_to_string(LEFT).ok()?.trim().parse().ok() }
/// 還沒做的格子：要放的，和被換成別的。只是多出來要清掉的（樹、草）不算
fn undone(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, plan: &Draft, from: BlockPos) -> Cells {
    queue(at, plan, from).into_iter().filter(|a| a.2 == Need::Put || !["air", "wheat"].contains(&kind(wanted(plan, from, a.1)))).map(|a| a.1).collect()
}
/// 上次做好、現在卻不對的，加上以前弄壞還沒修好的。沒有上次的紀錄就看不出來
fn harmed(now: &Cells, last: Option<&Cells>, before: &Cells) -> Cells { let Some(last) = last else { return Cells::new() }; now.iter().filter(|p| !last.contains(p) || before.contains(p)).copied().collect() }
/// 現在有哪幾格是被弄壞的
fn hurt(bot: &Client, site: &Site, before: &Cells) -> azalea::Result<Cells> {
    let world = bot.world()?;
    let world = world.read();
    let plan = site.draft();
    let now = undone(|p| world.get_block_state(p), &plan, site.from);
    // 設計圖改過的話，上次的紀錄不能比，不然新加的東西會被當成弄壞的
    let same = std::fs::read_to_string(UNDONE).is_ok_and(|s| s.lines().next() == Some(&stamp(&plan)));
    Ok(harmed(&now, cells(UNDONE).filter(|_| same).as_ref(), before))
}
/// 有被弄壞、還沒修好的嗎
pub fn hurting() -> bool { cells(HURT).is_some_and(|c| !c.is_empty()) }
/// 在外面的時候看家有沒有被弄壞，回傳這次出門以後新壞了幾格。正在拆的時候不看。
/// 以前就壞、缺材料還沒修好的不算，不然會一直趕回家，也永遠不能出遠門
pub fn damage(bot: &Client) -> azalea::Result<usize> { let Some(site) = Site::load().filter(|s| !s.razing()) else { return Ok(0) }; Ok(hurt(bot, &site, &Cells::new())?.into_iter().filter(|&p| !given(p)).count()) }
/// 還有幾格土要挖、幾格舊的要拆。給 AI 看的，不然她以為回家沒事做
pub fn digs(bot: &Client) -> azalea::Result<u32> {
    let Some(site) = Site::load().filter(|s| s.flat) else { return Ok(0) };
    let world = bot.world()?;
    let world = world.read();
    Ok(queue(|p| world.get_block_state(p), &site.draft(), site.from).into_iter().filter(|a| a.2 == Need::Clear && !given(a.1)).count() as u32)
}
/// 整地還要挖幾格、填幾格。不算拆舊屋頂那些，那是 digs
pub fn grades(bot: &Client) -> azalea::Result<(usize, usize)> {
    let Some(site) = Site::load().filter(|s| s.flat) else { return Ok((0, 0)) };
    let plan = site.draft();
    let world = bot.world()?;
    let world = world.read();
    let mut all = queue(|p| world.get_block_state(p), &plan, site.from);
    all.retain(|a| beyond(site.from, a.1) == NORTHWARD.load(std::sync::atomic::Ordering::Relaxed));
    Ok(grading(&all, &plan, site.from))
}
/// 這一格在帝國裡面，或離帝國不到 by 格嗎。連還沒蓋的地方也算
pub fn empire(p: BlockPos, by: i32) -> bool {
    static EDGE: Mutex<Option<[i32; 4]>> = Mutex::new(None);
    let mut edge = EDGE.lock().unwrap();
    if edge.is_none() && let Some(site) = Site::load() {
        let whole = estate::design(&Taste::new(site.seed, site.east), &PARTS);
        let whole = whole.keys().copied().chain(if site.north.is_empty() { vec![] } else { north::CORNERS.to_vec() });
        *edge = Some(whole.fold([i32::MAX, i32::MIN, i32::MAX, i32::MIN], |e, k| [e[0].min(k.0 + site.from.x), e[1].max(k.0 + site.from.x), e[2].min(k.2 + site.from.z), e[3].max(k.2 + site.from.z)]));
    }
    edge.is_some_and(|e| (e[0] - by..=e[1] + by).contains(&p.x) && (e[2] - by..=e[3] + by).contains(&p.z))
}
/// 即時畫面要的：整地還要挖幾格、填幾格，驗收對了幾格、全部幾格。每次回家算一次
pub static LEVEL: Mutex<Option<[usize; 2]>> = Mutex::new(None);
pub static CHECK: Mutex<Option<[usize; 2]>> = Mutex::new(None);
/// 拆掉重蓋以前，把原本的設計存在這裡
const BEFORE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/before-raze");
/// 不平的地方有這麼多格，才值得整塊拆掉重蓋
const ROUGH: usize = 100;
/// 整平要多動幾格。現在的房子算在兩邊，所以不會算進去
fn rough(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, site: &Site) -> usize {
    let count = |flat: bool| queue(at, &Site { flat, old: vec![], ..site.clone() }.draft(), site.from).len();
    count(true).saturating_sub(count(false))
}
/// 開始拆以前背包要空幾格
const SPACE: usize = 10;
/// 現在適不適合開始拆，不適合的話是為什麼。拆了回不去，沒有牆的時候怪物也走得進來
fn unready(geared: bool, room: usize, owed: bool, elite: bool) -> Option<&'static str> {
    if !geared { Some("裝備還沒齊") } else if owed { Some("寄放的東西還沒拿回來") } else if room < SPACE { Some("背包空不到 10 格，拆下來的沒地方放") } else if elite { Some("附近有精英怪") } else { None }
}
/// 站在家裡：莊園沒整過地，又準備好了，就自己開始拆掉重蓋。該拆但是還不適合的話，回傳為什麼
pub async fn renew(bot: &Client) -> Try<Option<&'static str>> {
    let Some(site) = Site::load().filter(|s| !s.flat && s.done.contains(&Part::House)) else { return Ok(None) };
    let bumps = {
        let world = bot.world()?;
        let world = world.read();
        let at = |p| world.get_block_state(p);
        // 還有沒載入的地方，看不出來平不平
        if (-1..=estate::SIZE).any(|x| (-1..=estate::SIZE).any(|z| at(site.from + BlockPos::new(x + estate::CORE.0, 0, z + estate::CORE.1)).is_none())) { return Ok(Some("四周還沒全部看到")); }
        rough(at, &site)
    };
    if bumps < ROUGH { return Ok(None); }
    // 真的發生過：平常帶的就佔了 32 格，放過箱子還是空不到 10 格，永遠不會開始
    if act::room(bot)? < SPACE && let Err(e) = crate::boxes::lighten(bot, &boxes(bot)?.unwrap_or_default()).await { println!("        背包沒清空：{e}"); }
    if let Some(why) = unready(act::lacks(bot)?.is_empty(), act::room(bot)?, crate::hell::owed(), !act::menace(bot, act::WARY)?.is_empty()) { return Ok(Some(why)); }
    println!("        莊園還有 {bumps} 格不平，拆掉整平再重蓋");
    crate::mood::tell(bot, "我想把莊園拆掉整平，重新蓋一次".into());
    crate::trace::mark(&format!("開始拆莊園，{bumps} 格不平"));
    raze(bot)?;
    Ok(None)
}
/// 正在拆和整地
pub fn razing() -> bool { Site::load().is_some_and(|s| s.razing()) }
/// 家裡沒事：不在拆，主屋真的蓋好了，也沒有被弄壞的，才可以出遠門
pub fn settled(bot: &Client) -> azalea::Result<bool> {
    let Some(site) = Site::load().filter(|s| !s.razing() && s.done.contains(&Part::House)) else { return Ok(false) };
    let house = estate::design(&Taste::new(site.seed, site.east), &[Part::House]);
    let (from, all) = (site.from, owing(bot)?);
    Ok(all.iter().filter(|a| !rare(&a.1) && { let d = a.0 - from; house.contains_key(&(d.x, d.y, d.z)) }).count() <= FEW as usize && damage(bot)? == 0)
}
/// 蓋到哪裡了，寫進重播的「發生的事」。真的發生過：拆了一整天，從紀錄看不出來還剩多少
pub fn progress(bot: &Client) -> azalea::Result<()> {
    let Some(site) = Site::load() else { return Ok(()) };
    let all = { let (plan, world) = (site.draft(), bot.world()?); let world = world.read(); queue(|p| world.get_block_state(p), &plan, site.from) };
    let (home, town): (Vec<_>, Vec<_>) = all.into_iter().filter(|a| !given(a.1)).partition(|a| aside(site.from, a.1) == 0);
    let dig = home.iter().filter(|a| a.2 == Need::Clear).count();
    crate::trace::mark(&format!("{}：莊園要挖 {dig} 格、放 {} 格，外面還有 {} 格", if site.razing() { "正在拆" } else { "蓋房子" }, home.len() - dig, town.len()));
    Ok(())
}
/// 整塊莊園拆掉重蓋：先拆、整平，再一樣一樣蓋回來。什麼時候開始見 renew，也可以用 menu raze 叫。之後每次回家自己接著做
pub fn raze(bot: &Client) -> Try {
    let mut site = Site::load().ok_or("還沒選地")?;
    if site.flat { return Err(if site.razing() { "已經在拆了" } else { "莊園已經是整平以後蓋的" }.into()); }
    println!("  要拆掉重蓋：{}", site.done.iter().filter(|p| !KEEP.contains(p)).map(|p| p.name()).collect::<Vec<_>>().join("、"));
    println!("  留著的：箱子、工作台、熔爐{}", KEEP.iter().filter(|p| site.done.contains(p)).map(|p| format!("、{}", p.name())).collect::<String>());
    // 拆了回不去，至少把原本的設計留一份
    std::fs::create_dir_all(BEFORE)?;
    for f in [SITE, RAILS] { if let Some(name) = std::path::Path::new(f).file_name() && std::path::Path::new(f).exists() { std::fs::copy(f, std::path::Path::new(BEFORE).join(name))?; } }
    crate::trial::save(FLAT, site.done.iter().map(|p| p.name()).collect::<Vec<_>>().join(" "))?;
    // 莊園外面的（大道這些）本來就整過地，照樣留著
    site.done.retain(|p| *p == Part::House || KEEP.contains(p) || p.era() > 0);
    site.save()?;
    GIVEN.lock().unwrap().clear();
    let _ = crate::trial::remove(HURT);
    remember(bot)
}
/// 拿現在的樣子跟設計圖一格一格比：對的幾格、少的、放錯的、方向歪的。拆掉重放會掉東西的箱子和熔爐，歪了只講出來
#[derive(Default, Debug)]
struct Audit { right: usize, lack: Vec<BlockPos>, wrong: Vec<BlockPos>, askew: Vec<BlockPos>, chests: Vec<BlockPos> }
fn audit(at: impl Fn(BlockPos) -> Option<BlockState>, plan: &Draft, from: BlockPos) -> Audit {
    let mut a = Audit::default();
    for (&(x, y, z), want) in plan.iter() {
        if matches!(kind(want), "wheat" | "farmland" | "water") { continue; }
        let p = from + BlockPos::new(x, y, z);
        let Some(have) = at(p) else { a.lack.push(p); continue };
        let k = BlockKind::from(have).to_str().trim_start_matches("minecraft:");
        let turned = ["chest", "barrel", "furnace"].contains(&k) && k == kind(want) && prop(want, "facing").is_some_and(|v| have.to_trait().property_map().iter().any(|(a, b)| *a == "facing" && *b != v));
        if turned { a.chests.push(p); } else if fits(have, want) || sealed(&at, p, y, want) || plan.tucked(from, p, have) || kind(want) == "air" && have.is_collision_shape_empty() { a.right += 1; } else if k == kind(want) { a.askew.push(p); } else if have.is_collision_shape_empty() { a.lack.push(p); } else { a.wrong.push(p); }
    }
    for v in [&mut a.lack, &mut a.wrong, &mut a.askew, &mut a.chests] { v.sort_by_key(|p| (p.y, p.x, p.z)); }
    a
}
impl Audit {
    fn all(&self) -> usize { self.right + self.lack.len() + self.wrong.len() + self.askew.len() + self.chests.len() }
    fn told(&self) -> String {
        let all = self.all();
        let list = |what: &str, v: &[BlockPos]| if v.is_empty() { String::new() } else { format!("，{what} {} 格（{}）", v.len(), v.iter().take(4).map(|p| format!("{} {} {}", p.x, p.y, p.z)).collect::<Vec<_>>().join("、")) };
        format!("{all} 格對了 {} 格{}{}{}{}", self.right, list("少", &self.lack), list("放錯", &self.wrong), list("歪", &self.askew), list("箱子或熔爐歪了，裡面有東西先不拆", &self.chests))
    }
}
/// 蓋到第幾樣、差幾塊、回家看過幾趟
static STALL: Mutex<(usize, usize, u32)> = Mutex::new((0, 0, 0));
/// 差的還沒補好，可以先蓋下一樣嗎：只差 FEW 塊以內，而且連續三趟都沒有變少
fn patient(s: &mut (usize, usize, u32), done: usize, short: usize, arrived: bool) -> bool {
    *s = if s.0 == done && short >= s.1 { (done, s.1.min(short), s.2 + arrived as u32) } else { (done, short, 1) };
    short <= FEW as usize && s.2 >= 3
}
/// 整地最少剩過幾格，和回家幾趟都沒有變少
static TIRED: Mutex<(usize, u32)> = Mutex::new((usize::MAX, 0));
/// 剩沒幾格、回家三趟都沒有變少，就先往下蓋，以後每次回家還是會再試。
/// 真的發生過：剩 9 格弄不掉，比 8 格多一格，三個小時都沒有蓋新的
fn weary(s: &mut (usize, u32), left: usize, arrived: bool) -> bool {
    *s = if left < s.0 || left > 256 { (left, 1) } else { (s.0, s.1 + arrived as u32) };
    left <= 256 && s.1 >= 3
}
/// 不知道去哪裡拿原料的，缺了也算蓋好，有了再補
fn rare(k: &str) -> bool { !crate::stock::common(k) }
/// 差這麼多塊以內就可以蓋下一樣
const FEW: i32 = 8;
/// 墊高以前，鎬除了收回柱子還要多留幾次
const SPARE: u32 = 16;
/// 加上 p 以後會動到的方塊，全部都在領地裡嗎
fn within(site: &Site, p: Part, claims: &[Area]) -> bool {
    changes(site, &[p]).into_iter().all(|(x, y, z)| claims.iter().any(|a| claim::has(a, (x + site.from.x, y + site.from.y, z + site.from.z))))
}
/// 蓋二樓還缺哪些原料。蓋過了就不缺。玻璃和火把這些可以之後再補，不算
fn roofing(site: &Site, have: &crate::stock::Pile) -> crate::stock::Pile {
    if site.done.contains(&Part::Upper) { return Default::default(); }
    let new = estate::design(&Taste::new(site.seed, site.east), &site.done.iter().copied().chain([Part::Upper]).collect::<Vec<_>>());
    let mut need = crate::stock::Pile::new();
    for at in changes(site, &[Part::Upper]) { let k = kind(&new[&at]); if crate::stock::common(k) { *need.entry(k.to_string()).or_default() += 1; } }
    crate::stock::plan(&need, have).lack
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
        let taken = put(future).into_iter().chain(wells()).flat_map(|p| (-1..=1).flat_map(move |a| (-1..=1).map(move |b| (p.x + a, p.z + b)))).collect();
        Some(Land { claim, all, mine: put(site.plan()).into_iter().collect(), taken })
    }
    #[cfg(test)]
    pub fn plain(claim: [i32; 6]) -> Land { Land { claim, all: vec![claim], mine: HashSet::new(), taken: HashSet::new() } }
    /// 現在的全部領地，搬到 recorded 的座標
    #[cfg(test)]
    pub fn moved(by: BlockPos) -> Option<Land> { Land::new(&Site::load()?, claim::load().into_iter().map(|c| [c[0] - by.x, c[1], c[2] - by.z, c[3] - by.x, c[4], c[5] - by.z]).collect()) }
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
        // 也要看高度。真的發生過：在領地正下方 30 格深的地底不准放工作台，石鎬做不出來，原地來回走了 4 分鐘
        self.all.iter().any(|c| (c[0] - r..=c[3] + r).contains(&p.x) && p.y >= c[1] - r && (c[2] - r..=c[5] + r).contains(&p.z))
    }
    /// 每隔 step 格挑一個點，y 是大門外面的高度，用來把整塊領地看一遍
    pub fn spots(&self, step: i32) -> Vec<BlockPos> {
        let (c, y) = (self.claim, if self.mine.is_empty() { None } else { door() }.map_or((self.claim[1] + self.claim[4]) / 2, |d| d.y - 1));
        let along = |a: i32, b: i32| (0..=(b - a) / step).map(move |n| (a + step / 2 + n * step).min(b));
        along(c[0], c[3]).flat_map(|x| along(c[2], c[5]).map(move |z| BlockPos::new(x, y, z))).collect()
    }
    /// 全部的領地，連外面 pad 格
    pub fn around(&self, pad: i32) -> HashSet<(i32, i32)> { self.all.iter().flat_map(|c| (c[0] - pad..=c[3] + pad).flat_map(move |x| (c[2] - pad..=c[5] + pad).map(move |z| (x, z)))).collect() }
    pub fn far(&self, p: BlockPos) -> i32 { (p.x - (self.claim[0] + self.claim[3]) / 2).abs().max((p.z - (self.claim[2] + self.claim[5]) / 2).abs()) }
}
pub fn land() -> Option<Land> { Land::new(&Site::load()?, claim::load()) }
fn gone(bot: &Client, site: &Site) -> azalea::Result<BTreeMap<String, i32>> {
    let world = bot.world()?;
    let world = world.read();
    Ok(short(|p| world.get_block_state(p), &site.draft(), site.from))
}
/// 正在蓋的這一樣還要放哪些，照順序，不管身上有沒有。試過做不到的不算；沒有新家就是空的
pub fn todo_now(bot: &Client) -> azalea::Result<Vec<String>> { Ok(owing(bot)?.into_iter().map(|a| a.1).collect()) }
/// 同上，連在哪一格一起講
fn owing(bot: &Client) -> azalea::Result<Vec<(BlockPos, String)>> {
    let Some(site) = Site::load() else { return Ok(vec![]) };
    let (plan, world) = (site.draft(), bot.world()?);
    let world = world.read();
    let all = queue(|p| world.get_block_state(p), &plan, site.from);
    // 被弄壞的排前面，材料先給它們用
    let (bad, rest): (Vec<_>, Vec<_>) = { let bad = cells(HURT).unwrap_or_default(); all.into_iter().filter(|a| !given(a.1)).partition(|a| bad.contains(&a.1)) };
    let mut rest = rest;
    if NORTHWARD.load(std::sync::atomic::Ordering::Relaxed) { rest.sort_by_key(|a| !beyond(site.from, a.1)); }
    Ok(bad.into_iter().chain(rest).map(|a| (a.1, kind(wanted(&plan, site.from, a.1)).to_string())).filter(|a| a.1 != "air" && a.1 != "wheat").collect())
}
/// todo_now 裡面，現在真的貼得上去的。can 是有沒有材料
pub fn sticking(bot: &Client, can: impl Fn(&str) -> bool) -> azalea::Result<Vec<String>> {
    let Some(site) = Site::load() else { return Ok(vec![]) };
    let (plan, all) = (site.draft(), owing(bot)?);
    let some: Vec<BlockPos> = all.iter().filter(|a| can(&a.1)).map(|a| a.0).collect();
    let good = { let world = bot.world()?; let world = world.read(); sticks(|p| world.get_block_state(p), &plan, site.from, some) };
    Ok(all.into_iter().filter(|a| good.contains(&a.0)).map(|a| a.1).collect())
}
/// 北邊外城開始了哪幾步，一行一個名字
const NORTH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/north.txt");
/// 這趟先蓋外城。一趟內城、一趟外城輪流，不然要等內城剩的全部做完才輪得到
static NORTHWARD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 剛到家：決定這趟先蓋哪邊。只有一邊有事做就去那邊
pub fn swap_side(bot: &Client) -> azalea::Result<()> {
    let Some(site) = Site::load() else { return Ok(()) };
    let all = { let (plan, world) = (site.draft(), bot.world()?); let world = world.read(); queue(|p| world.get_block_state(p), &plan, site.from) };
    let any = |out: bool| all.iter().any(|a| beyond(site.from, a.1) == out && !given(a.1));
    let old = NORTHWARD.load(std::sync::atomic::Ordering::Relaxed);
    let new = any(true) && (!old || !any(false));
    if new { println!("        這趟先蓋外城"); }
    NORTHWARD.store(new, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}
/// 外城要填的洞裡，底下那幾層有幾格。那裡填什麼都行，拿箱子裡的地獄石
pub fn pits(bot: &Client) -> azalea::Result<i32> {
    let Some(site) = Site::load().filter(|_| NORTHWARD.load(std::sync::atomic::Ordering::Relaxed)) else { return Ok(0) };
    let plan = site.draft();
    let world = bot.world()?;
    let world = world.read();
    Ok(queue(|p| world.get_block_state(p), &plan, site.from).iter().filter(|a| a.2 == Need::Put && beyond(site.from, a.1) && deep(&plan, site.from, a.1)).count() as i32)
}
/// 外城現在怎樣：剛開始新的一步、還有得蓋、沒有能蓋的（還沒輪到，或都在等紅磚這些）
#[derive(Clone, Copy, Debug, PartialEq)]
enum Outer { New(usize), Busy, Idle }
/// 上次外城剩幾件，和回家看過幾趟，見 patient
static OUTWARD: Mutex<(usize, usize, u32)> = Mutex::new((0, 0, 0));
/// 外城上一步做完了就開始下一步。四座角樓都排進來才開始。還沒載入的地方看不出來，當成還沒做完
fn open_north(bot: &Client, site: &mut Site, arrived: bool) -> Try<Outer> {
    if !site.flat || !site.done.contains(&Part::Towers) { return Ok(Outer::Idle); }
    if let Some(&last) = site.north.last() {
        let plan = site.draft();
        let world = bot.world()?;
        let world = world.read();
        let at = |p| world.get_block_state(p);
        let step = north::draw(last).keys().copied().chain(north::level(last).into_iter().map(|(x, z)| (x, -1, z))).collect::<Vec<_>>();
        if step.iter().any(|&(x, y, z)| at(site.from + BlockPos::new(x, y, z)).is_none()) { println!("        外城的{}離太遠，看不到蓋好了沒", north::name(last)); return Ok(Outer::Busy); }
        let dry = crate::soil::DRY.load(std::sync::atomic::Ordering::Relaxed);
        let left = queue(at, &plan, site.from).into_iter().filter(|a| beyond(site.from, a.1) && !given(a.1) && {
            let d = a.1 - site.from;
            a.2 == Need::Clear || if plan.contains_key(&(d.x, d.y, d.z)) { !rare(kind(wanted(&plan, site.from, a.1))) } else { !dry }
        }).count();
        if left > 0 && !patient(&mut OUTWARD.lock().unwrap(), site.north.len(), left, arrived) { println!("        外城的{}還有 {left} 件", north::name(last)); return Ok(Outer::Busy); }
    }
    let have = crate::stock::with(&crate::stock::bag(bot)?, &crate::boxes::all());
    let Some(n) = north::next(&site.north, &have) else { return Ok(Outer::Idle) };
    site.north.push(n);
    crate::trial::save(NORTH, site.north.iter().map(|&n| format!("{}\n", north::name(n))).collect::<String>())?;
    // 還沒載入的新的一步先記成還沒蓋，不然走過去看到會以為是被弄壞的
    let (from, plan) = (site.from, site.draft());
    let far: Cells = { let world = bot.world()?; let world = world.read(); north::draw(n).keys().copied().chain(plan.level.iter().filter(|c| c.1 < 0).flat_map(|&(x, z)| (1..=DEEP).map(move |k| (x, -k, z)))).map(|(x, y, z)| from + BlockPos::new(x, y, z)).filter(|&p| world.get_block_state(p).is_none()).collect() };
    note(UNDONE, &cells(UNDONE).unwrap_or_default().into_iter().chain(far).collect())?;
    remember(bot)?;
    Ok(Outer::New(n))
}
/// 外城還沒開始的那幾步要先備好的紅磚和白牆，還缺哪些原料
pub fn ahead(have: &crate::stock::Pile) -> crate::stock::Pile { Site::load().filter(|s| !s.north.is_empty()).map(|s| north::wish(&s.north, have)).unwrap_or_default() }
/// 上一樣蓋好了的話，挑下一樣記下來。超出領地就先把地畫起來，畫不了就挑別的。回傳名字和為什麼。
/// arrived 是剛到家，一趟只數一次，見 patient
pub async fn plan_next(bot: &Client, arrived: bool) -> Try<Option<(&'static str, &'static str)>> {
    let Some(mut site) = Site::load() else { return Ok(None) };
    if site.flat && !site.razing() && site.done.contains(&Part::Fence) { fence_off(bot, &site)?; }
    // 有些地方還沒載入的話看不出來有沒有蓋好，下次再說
    { let (plan, world) = (site.city(), bot.world()?); let world = world.read(); if plan.keys().any(|&(x, y, z)| world.get_block_state(site.from + BlockPos::new(x, y, z)).is_none()) { return Ok(None); } }
    if site.razing() {
        let left = { let world = bot.world()?; let world = world.read(); queue(|p| world.get_block_state(p), &site.draft(), site.from).into_iter().filter(|a| !given(a.1)).collect::<Vec<_>>() };
        let (dig, hole) = (left.iter().filter(|a| a.2 == Need::Clear).count(), left.iter().filter(|a| a.2 == Need::Put).count());
        println!("        莊園正在拆和整地，還要挖 {dig} 格、填 {hole} 格");
        // 沒有土可以填的洞先留著，以後有土再填
        let soil = act::count(bot, &act::dirt())? + crate::boxes::holds("dirt");
        if dig > FEW as usize || hole > FEW as usize && soil > 0 { return Ok(None); }
        println!("        莊園整平了，開始重蓋");
        crate::trial::save(FLAT, "")?;
        GIVEN.lock().unwrap().clear();
        site.old.clear();
        remember(bot)?;
    }
    // 被弄壞的修好以前不加新的
    if cells(HURT).unwrap_or_default().into_iter().any(|p| !given(p) && !rare(kind(wanted(&site.draft(), site.from, p)))) { return Ok(None); }
    // 少一塊、歪一塊都先修好才蓋下一樣。只差幾塊、回家三趟還是修不好的，才先往下蓋，以後每次回家還是會再試
    // 下一樣還在莊園裡的話，只看莊園裡的，不等鎮上
    let yard = PARTS.into_iter().any(|p| p.era() == 0 && p != Part::Portal && !site.done.contains(&p));
    let outer = open_north(bot, &mut site, arrived)?;
    if let Outer::New(n) = outer { return Ok(Some((north::name(n), "北邊外城開工了，從離家近的往北蓋"))); }
    let short = owing(bot)?.iter().filter(|a| !rare(&a.1) && !beyond(site.from, a.0) && (!yard || aside(site.from, a.0) == 0)).count();
    let check = { let (plan, world) = (site.draft(), bot.world()?); let world = world.read(); audit(|p| world.get_block_state(p), &plan, site.from) };
    println!("        驗收：{}", check.told());
    *CHECK.lock().unwrap() = Some([check.right, check.all()]);
    // 整個帝國先整平，再蓋新的。試過做不到的，和到外面也挖不到土的，不等
    if site.flat {
        let plan = site.draft();
        let (dig, hole, which) = {
            let world = bot.world()?; let world = world.read();
            let mut all = queue(|p| world.get_block_state(p), &plan, site.from);
            all.retain(|a| !beyond(site.from, a.1));
            let (dig, hole) = grading(&all, &plan, site.from);
            let which: Vec<String> = all.iter().filter(|a| grading(&[**a], &plan, site.from) != (0, 0)).step_by((dig + hole) / 5 + 1).map(|a| format!("{} {} {} {}", a.1.x, a.1.y, a.1.z, world.get_block_state(a.1).map_or("", |s| BlockKind::from(s).to_str().trim_start_matches("minecraft:")))).collect();
            (dig, hole, which)
        };
        let soil = act::count(bot, &act::dirt())? + crate::boxes::holds("dirt");
        *LEVEL.lock().unwrap() = Some([dig, hole]);
        if dig + hole > 0 { println!("        整地還要挖 {dig} 格、填 {hole} 格，像是 {}", which.join("、")); }
        // 沒有土也等，會到外面挖。真的發生過：沒有土就不等，地還沒平就開始蓋二樓，拆了屋頂
        let weary = weary(&mut TIRED.lock().unwrap(), dig + hole, arrived);
        if !weary && (dig > FEW as usize || hole > FEW as usize && (soil > 0 || !crate::soil::DRY.load(std::sync::atomic::Ordering::Relaxed))) { println!("        地還沒整平，先不蓋新的"); return Ok(None); }
        // 自己的都平了，剩下的地先買下來再整
        let whole: Vec<_> = estate::design(&Taste::new(site.seed, site.east), &PARTS).into_keys().collect();
        let mine = claim::load();
        if !mine.is_empty() && !whole.iter().all(|&(x, y, z)| mine.iter().any(|a| claim::has(a, (x + site.from.x, y + site.from.y, z + site.from.z)))) {
            match claim::cover(bot, site.from, &whole, &whole).await {
                Ok(()) => return Ok(None),
                Err(e) => { println!("        剩下的地沒買成：{e}"); if crate::coin::short().is_some() { return Ok(None); } }
            }
        }
    }
    if short > 0 && !patient(&mut STALL.lock().unwrap(), site.done.len(), short, arrived) { println!("        還少 {short} 塊沒補好，先不蓋新的"); return Ok(None); }
    if claim::load().is_empty() { return Err("不知道領地多大，不加蓋".into()); }
    // 外城還有得蓋，內城先不加新的
    if outer == Outer::Busy { return Ok(None); }
    let t = Taste::new(site.seed, site.east);
    let life = Life { food: act::count(bot, &act::food())?, gems: have(bot, ItemKind::Diamond)?, died: crate::grave::died() };
    // 黑曜石夠做一整個門才開始蓋
    let rock = have(bot, ItemKind::Obsidian)? + crate::boxes::holds("obsidian") >= crate::nether::FRAME;
    // 蓋二樓要先拆屋頂，材料齊了才開始，不然屋頂會一直空著
    let lack = roofing(&site, &crate::stock::with(&crate::stock::bag(bot)?, &crate::boxes::all()));
    if !lack.is_empty() { println!("        二樓的材料還沒齊，先不拆屋頂，還缺 {}", lack.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join("、")); }
    let ok = |p: Part| (p != Part::Portal || rock) && (p != Part::Upper || lack.is_empty());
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
/// 整地還要挖幾格、填幾格。設計圖上有寫的不算，浮在離地 4 格以上的也不算：砍剩的樹冠不是地面，不用等它才蓋新的。
/// 高的土坡底下還有土，一樣會等
fn grading(all: &[(i32, BlockPos, Need)], plan: &Plan, from: BlockPos) -> (usize, usize) {
    let left = |n: Need| all.iter().filter(|a| a.2 == n && !given(a.1) && { let d = a.1 - from; d.y < 4 && !plan.contains_key(&(d.x, d.y, d.z)) }).count();
    (left(Need::Clear), left(Need::Put))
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
/// 有沒有現在就能做的：要清掉的，或身上有材料、也貼得上去的。都沒有就算蓋不下去，先去找缺的材料
pub fn ready(bot: &Client) -> Try<bool> {
    let Some(site) = Site::load() else { return Ok(false) };
    let plan = site.draft();
    let all = { let world = bot.world()?; let world = world.read(); queue(|p| world.get_block_state(p), &plan, site.from) };
    let all: Vec<_> = all.into_iter().filter(|a| !given(a.1)).collect();
    let yes = all.iter().any(|a| a.2 == Need::Clear) || {
        // 身上有沒有要在拿地圖之前看，不然會互等鎖死
        let some: Vec<BlockPos> = all.iter().map(|a| a.1).filter(|&p| stuff(bot, &plan, site.from, p).is_some()).collect();
        let world = bot.world()?;
        let world = world.read();
        !sticks(|p| world.get_block_state(p), &plan, site.from, some).is_empty()
    };
    STUCK.store(!yes, std::sync::atomic::Ordering::Relaxed);
    Ok(yes)
}
/// 這些格子裡有幾件是要放東西的
fn tally(cells: &Cells, plan: &Draft, from: BlockPos) -> i32 { cells.iter().filter(|&&p| !["air", "wheat"].contains(&kind(wanted(plan, from, p)))).count() as i32 }
/// 記下現在還差幾件，下次回家少得更多就是被弄壞了。
/// 真的發生過：人在遠處，沒載入的都當成不缺，492 件記成 14 件，下次一進來就以為看到舊的畫面，一直重連
pub fn remember(bot: &Client) -> Try { let Some(site) = Site::load() else { return Ok(()) };
    {
        let world = bot.world()?;
        let world = world.read();
        let at = |p| world.get_block_state(p);
        let plan = site.draft();
        let mut now = undone(at, &plan, site.from);
        // 沒載入的地方看不到，照上次的記，不然下次看到會以為是新壞的
        if let Some(last) = cells(UNDONE) { now.extend(last.into_iter().filter(|&p| at(p).is_none())); }
        let left: Cells = cells(HURT).unwrap_or_default().into_iter().filter(|p| now.contains(p)).collect();
        note(UNDONE, &now)?;
        crate::trial::save(UNDONE, format!("{}\n{}", stamp(&plan), std::fs::read_to_string(UNDONE)?))?;
        note(HURT, &left)?;
        crate::trial::save(LEFT, format!("{}\n", tally(&now, &plan, site.from)))?;
    }
    Ok(())
}
/// 連續幾次一進來就看到少了一大片
const GHOST: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/ghost.txt");
/// 上次差 last 件，現在差 now 件，已經懷疑過 seen 次：要相信嗎。一次少兩百塊以上先不信，重連三次還是一樣才信
fn believe(last: Option<i32>, now: i32, seen: i32) -> bool { last.is_none_or(|l| now <= l + 200) || seen >= 3 }
/// 看完以後要記成懷疑過幾次。還是差很多、只是決定相信的話先不清掉，等記下新的數字再清。
/// 真的發生過：一相信就清掉，同一趟回家再看一次又從頭懷疑，永遠在重連
fn doubts(last: Option<i32>, now: i32, seen: i32) -> i32 { if believe(last, now, 0) { 0 } else if believe(last, now, seen) { seen } else { seen + 1 } }
/// 看到的跟上次差太多，就離線重連再看，什麼都不動。
/// 真的發生過：重連時伺服器送來以前的地形，她以為家不見了，在自己的小屋裡走進牆壁，血剩 2，差點拆掉自己蓋的
pub async fn trust(bot: &Client) -> Try {
    let Some(site) = Site::load() else { return Ok(()) };
    let last = left(&site.draft());
    let count = || Try::Ok(gone(bot, &site)?.values().sum::<i32>());
    let mut now = count()?;
    if !believe(last, now, 0) { bot.wait_ticks(60).await; now = count()?; }
    let seen = std::fs::read_to_string(GHOST).ok().and_then(|s| s.trim().parse::<i32>().ok()).unwrap_or(0);
    if !believe(last, now, seen) {
        crate::trial::save(GHOST, format!("{}\n", doubts(last, now, seen)))?;
        println!("        一下子少了 {} 塊，可能是伺服器送來舊的畫面，什麼都不動，重連再看（第 {} 次）", now - last.unwrap_or(0), seen + 1);
        crate::trace::last("看到舊的畫面，重連再看");
        std::process::exit(crate::again::AGAIN);
    }
    if seen > 0 && doubts(last, now, seen) == 0 { let _ = crate::trial::remove(GHOST); println!("        家還在，剛才是舊的畫面"); }
    Ok(())
}
/// 房子跟上次離開時一樣嗎，有變就講出來
pub async fn inspect(bot: &Client) -> Try {
    trust(bot).await?;
    let Some(site) = Site::load() else { return Ok(()) };
    let last = left(&site.draft());
    let count = || Try::Ok(gone(bot, &site)?.values().sum::<i32>());
    let mut now = count()?;
    // 可能只是還沒收到，等 3 秒再看一次才算數
    if last.is_some_and(|l| now > l) { bot.wait_ticks(60).await; now = count()?; }
    let (taller, changed) = {
        let (plan, world) = (site.draft(), bot.world()?);
        let world = world.read();
        looks(|p| world.get_block_state(p), &plan, &Taste::new(site.seed, site.east), site.from)
    };
    // 拆的時候本來就會少
    let bad = if site.razing() { Cells::new() } else { hurt(bot, &site, &cells(HURT).unwrap_or_default())? };
    if !bad.is_empty() {
        let mut kinds = BTreeMap::<String, i32>::new();
        let plan = site.draft();
        for &p in &bad { let d = p - site.from; *kinds.entry(if plan.contains_key(&(d.x, d.y, d.z)) { kind(wanted(&plan, site.from, p)) } else { "地上的洞" }.to_string()).or_default() += 1; }
        println!("        被弄壞 {} 格，先修這些：{}", bad.len(), kinds.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join("、"));
        // 以前試過做不到的，壞了要重新試
        GIVEN.lock().unwrap().retain(|k, _| !bad.contains(&BlockPos::new(k.0, k.1, k.2)));
    }
    note(HURT, &bad)?;
    crate::manor::react(bot, if site.razing() { 0 } else { (last.map_or(0, |l| (now - l).max(0)) as usize).max(bad.len()) }, taller, changed);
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
    if let Some((what, why)) = plan_next(bot, true).await? { println!("  想加：{what}。{why}"); }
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
/// 走到 to 站好，遠的先走到附近
pub async fn near(bot: &Client, fence: &Fence, to: BlockPos) -> Try {
    for _ in 0..60 { if crate::nether::apart(see::block_at(bot.position()?), to) <= 8 { break; } crate::home::guard(bot).await?; crate::ranch::toward(bot, fence, to, 8, 2).await?; }
    crate::home::stand(bot, fence, to).await
}
/// 去 to 站好。要上下角樓的話就爬梯子
async fn attend(bot: &Client, fence: &Fence, from: BlockPos, to: BlockPos) -> Try {
    let (here, there) = (loft::on(from, see::block_at(bot.position()?)), loft::on(from, to));
    if here != there {
        let same = here.is_some() && here.map(|a| a.0) == there.map(|a| a.0);
        if let Some((n, y)) = here {
            crate::home::stand(bot, fence, loft::landing(from, n, y)).await?;
            loft::climb(bot, loft::landing(from, n, there.filter(|_| same).map_or(0, |a| a.1))).await?;
        }
        if let Some((n, y)) = there && !same {
            near(bot, fence, loft::landing(from, n, 0)).await?;
            loft::climb(bot, loft::landing(from, n, y)).await?;
        }
    }
    near(bot, fence, to).await
}
/// 人在角樓樓上的話就爬下來，不在樓上什麼都不做。爬不下來，或底下有打不贏的，就傳送回家
async fn descend(bot: &Client, fence: &Fence, from: BlockPos) -> Try {
    let me = see::block_at(bot.position()?); // 要在拿地圖之前，不然會互等鎖死
    let Some((n, y)) = ({ let world = bot.world()?; let world = world.read(); loft::above(|p| world.get_block_state(p), from, me) }) else { return Ok(()) };
    let hung = { let world = bot.world()?; let world = world.read(); loft::hung(|p| world.get_block_state(p), from, me).is_some() };
    let went = async {
        if !act::menace(bot, act::WARY)?.is_empty() { return Err("底下有精英怪".into()); }
        if hung { return loft::climb(bot, loft::landing(from, n, 0)).await; }
        // 還站在墊腳的柱子上就先拆掉
        for _ in 0..12 { if see::block_at(bot.position()?).y <= from.y + y { break; } act::sink(bot).await?; }
        crate::home::stand(bot, fence, loft::landing(from, n, y)).await?;
        loft::climb(bot, loft::landing(from, n, 0)).await
    }.await;
    let Err(e) = went else { return Ok(()) };
    println!("        不從角樓爬下來：{e}");
    if crate::go::retreat(bot).await? { Ok(()) } else { Err("角樓樓上下不來".into()) }
}
/// 站在 base 邊邊蹲著，在前面 p 放一塊 k。呼叫的人要記得站起來
async fn pave(bot: &Client, base: BlockPos, p: BlockPos, k: ItemKind, want: &str, reach: f64) -> Try {
    bot.set_crouching(true);
    bot.wait_ticks(3).await; // 等伺服器知道蹲下了
    crate::trek::lean(bot, base, p.up(1) - base).await?;
    bot.hold(k)?;
    let eye = bot.eye_position()?;
    let hit = { let world = bot.world()?; let world = world.read(); put(&world.chunks, eye, reach, p, want) };
    let (wall, point) = hit.ok_or("看不到腳下那塊的側面")?;
    act::face(bot, point).await?;
    bot.block_interact(wall);
    for _ in 0..12 { bot.wait_ticks(1).await; if act::block(bot, p)?.is_collision_shape_full() { return Ok(()); } }
    Err("伺服器沒讓它放".into())
}
/// 人在哪一邊：屋裡嗎、外圍籬笆裡嗎。大門拆了或還沒裝，屋裡屋外就是通的。
/// 真的發生過：主屋拆掉以後還當成有牆，站在原本的屋裡，外面 244 格全部說過不去就放棄
fn split(walled: bool, fenced: bool, indoors: bool, enclosed: bool) -> (bool, bool) { (walled && indoors, fenced && enclosed) }
/// 上次蓋的時候一件都做不了嗎。真的發生過：有 7 件材料夠、但是放不到，就一直以為還有得蓋，不去釣魚
pub static STUCK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 正被打嗎：從最多的時候掉了 4 滴以上，附近又有怪物。餓肚子和摔傷不算。
/// 真的發生過：掠奪者從遠處射，貼身的和精英怪才會理，站在城牆上繼續蓋了一分鐘，被射死
fn beset(top: f32, hp: f32, foe: bool) -> bool { foe && top - hp >= 4. }
/// 血不到八成，先不去外圍
fn faint(hp: f32, most: f32) -> bool { hp < most * 0.8 }
pub fn frail(bot: &Client) -> azalea::Result<bool> { Ok(faint(bot.health()?, *crate::MOST.lock().unwrap())) }
/// 蓋到一半被打：血夠又看得到就上去打，打完回傳 true 可以繼續蓋。不然就回家，回不去就跑開
async fn repel(bot: &Client, fence: &Fence) -> Try<bool> {
    for _ in 0..8 {
        if !act::bold(bot)? { break; }
        let Some((far, at)) = crate::brawl::prey(bot, act::WARY)? else { break };
        println!("        蓋到一半被打，上去打 {far:.1} 格外的怪物，血 {:.1}", bot.health()?);
        let went = if far > 5. { crate::go::chase(bot, fence, at, 4).await } else {
            tokio::time::timeout(std::time::Duration::from_secs(22), act::fight(bot, at)).await.unwrap_or_else(|_| { bot.walk(azalea::WalkDirection::None); Err("這一回合沒打完".into()) })
        };
        if let Err(e) = went { println!("        {e}"); break; }
        if crate::brawl::prey(bot, act::WARY)?.is_none() && act::bold(bot)? { return Ok(true); }
    }
    if !crate::brawl::dread(bot, act::WARY)?.is_empty() { crate::home::bolt(bot).await?; return Ok(false); }
    let me = bot.position()?;
    let foes: Vec<BlockPos> = see::foes(bot)?.iter().filter_map(|(e, _)| e.position().ok()).filter(|p| p.distance_to(me) < act::HORDE).map(see::block_at).collect();
    if crate::go::retreat(bot).await? { println!("        蓋到一半被打，傳送回家，血 {:.1}", bot.health()?); }
    else if !foes.is_empty() && let Err(e) = crate::go::flee(bot, fence, &foes, 24.).await { println!("        蓋到一半被打，沒跑掉：{e}"); }
    Ok(false)
}
/// 離精英怪這麼遠的地方才去蓋。牠們 30 格內都會追過來
const APART: i32 = act::HORDE as i32;
/// 被精英怪嚇跑以後，同一趟最多再出去幾次，和剩不到幾秒就不再出去
const AGAIN: (u32, u64) = (2, 60);
/// 先做離精英怪遠的。shun 是剛才把她嚇跑的，旁邊的這趟都不去；live 是現在看得到的，只剩牠們旁邊的才去
fn steer(mut able: Vec<(i32, BlockPos, Need)>, live: &[BlockPos], shun: &[BlockPos]) -> Vec<(i32, BlockPos, Need)> {
    let far = |p: BlockPos, all: &[BlockPos]| all.iter().all(|f| (p.x - f.x).abs().max((p.z - f.z).abs()) >= APART);
    able.retain(|a| far(a.1, shun));
    if able.iter().any(|a| far(a.1, live)) { able.retain(|a| far(a.1, live)); }
    able
}
/// 照圖蓋，最多蓋 secs 秒。回傳還剩幾件事。
/// 被打不贏的精英怪嚇跑的話，在家休息一下，再去離牠遠的地方接著蓋。
/// 真的發生過：24 趟有 15 趟一看到精英怪就整趟不蓋了，有的只放了 4 塊
pub async fn work(bot: &Client, secs: u64) -> Try<usize> {
    let (mut shun, mut used) = (vec![], 0);
    for n in 0.. {
        crate::home::FLED.lock().unwrap().clear();
        let begin = std::time::Instant::now();
        let done = stint(bot, secs - used, &shun).await;
        used = (used + begin.elapsed().as_secs()).min(secs);
        let fled = std::mem::take(&mut *crate::home::FLED.lock().unwrap());
        if fled.is_empty() || n >= AGAIN.0 || secs - used < AGAIN.1 {
            // 不留在角樓樓上，不然之後哪裡都走不到
            if let Some(site) = Site::load() && let Err(e) = descend(bot, &Fence { lit: crate::light::load(), farms: crate::farm::load(), ..Default::default() }, site.from).await { println!("        {e}"); }
            return done;
        }
        shun.extend(fled);
        // 在家裡等血回來，最少等 10 秒。回不了家、還在被打、血不夠都不再出去
        if !crate::home::warp(bot).await? || act::mend(bot).await.is_err() || frail(bot)? { return done; }
        println!("        換一段離精英怪遠的地方接著蓋，第 {} 次", n + 1);
    }
    unreachable!()
}
/// 出去蓋一次。shun 是不要靠近的地方
async fn stint(bot: &Client, secs: u64, shun: &[BlockPos]) -> Try<usize> {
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
    let (t, fenced) = (Taste::new(site.seed, site.east), !site.razing() && !posterns().is_empty());
    let (mut bad, mut fails): (HashSet<(Perch, BlockPos)>, HashMap<BlockPos, i32>) = Default::default();
    let (mut did, mut open, mut moves, mut cuts) = (0, false, 0, 0);
    let (mut wide, mut roamed) = (false, None); // 這一邊能做的都做了，正在找另一邊的；和上次這樣找的時候做到第幾件
    let mut dumped = false; // 這趟蓋東西的時候，回家放過箱子了嗎，沒清出位子的話不再試
    // 現在放不到、先跳過的。有進展以後再回頭試
    let (mut later, mut since): (HashSet<BlockPos>, i32) = (HashSet::new(), 0);
    let broken = cells(HURT).unwrap_or_default();
    let posts = posterns();
    let mut filling = false; // 整地的時候，現在是在填還是在挖
    let mut waits = 0; // 放不上去，等一下再試過幾次
    let mut post = None; // 正在補第幾座角樓
    let mut last = (0, std::time::Instant::now()); // 上次有進展是第幾件、什麼時候
    let (mut tiles, mut seal) = (0, false); // 這趟放了幾塊屋頂，和是不是不等屋頂了，先鋪樓上的地板
    let (mut forged, mut blunt) = (0, false); // 蓋到一半去補過幾次石鎬，和現在是不是沒有鎬了
    let mut top = bot.health()?; // 這趟血最多的時候
    loop {
        crate::home::guard(bot).await?;
        top = top.max(bot.health()?);
        let me = see::block_at(bot.position()?);
        let walled = match door() { Some(d) => BlockKind::from(act::block(bot, d)?) == BlockKind::OakDoor, None => false };
        let side = |p: BlockPos| { let d = p - from; let d = (d.x, d.y, d.z); split(walled, fenced, estate::indoors(&t, d), estate::enclosed(d)) };
        let reach = bot.attributes()?.block_interaction_range.calculate() - SLACK;
        // 沒有材料的先跳過，試了好幾次都不行的也跳過
        let own: HashSet<String> = { let mut all = HashSet::new(); for w in plan.values().map(|w| w.as_str()).chain(["dirt"]) { let k = kind(w).to_string(); if !all.contains(&k) && let Some(i) = item(w) && have(bot, i)? > 0 { all.insert(k); } } all };
        let rubble = RUBBLE.iter().any(|&i| have(bot, i).is_ok_and(|n| n > 0));
        // 拆房子和挖土的時候背包很快就滿，先回家放箱子，放不下才丟掉用不到的
        let mut stuffed = false;
        if site.flat && act::room(bot)? < 2 {
            if !dumped && act::menace(bot, act::WARY)?.is_empty() && crate::home::warp(bot).await? {
                dumped = true;
                // 備好的材料要留著，所以用 store，不用 lighten
                println!("        背包快滿了，先放箱子");
                if let Err(e) = crate::boxes::store(bot, &boxes(bot)?.unwrap_or_default()).await { println!("        背包沒清空：{e}"); }
                bad.clear();
                continue;
            }
            let junk = act::tidy(bot, 0, me).await?;
            if !junk.is_empty() { println!("        背包快滿了，丟掉 {}", junk.join("、")); }
            // 滿了就先不拆，只放。真的發生過：帶滿建材回來，因為背包滿了，連續 6 趟一塊都沒放
            stuffed = act::full(bot)?;
        } else if act::room(bot)? >= 8 { dumped = false; }
        // 門底下和裡外的洞不用等湊滿一批，有土就先填，不然過不去
        let step = |p: BlockPos| p.y == from.y - 1 && [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(x, z)| posts.contains(&(p + BlockPos::new(x, 1, z))));
        let land = |p: BlockPos| site.flat && !site.razing() && !step(p) && { let d = p - from; !plan.contains_key(&(d.x, d.y, d.z)) };
        let pick = std::time::Instant::now();
        // 地底深處的精英怪不會上來，不用避開
        let live: Vec<BlockPos> = act::elites(bot, 96.)?.into_iter().filter(|p| (p.y - from.y).abs() <= 16).collect();
        let soil = act::count(bot, &act::dirt())?; // 要在拿地圖之前數，不然會互等鎖死
        let (beds, cobble) = (beds(), stones(bot, 0));
        let (total, able, perch) = {
            let world = bot.world()?;
            let world = world.read();
            let at = |p: BlockPos| world.get_block_state(p);
            let all = queue(at, &plan, from);
            let any = |what: Need| all.iter().any(|(_, p, need)| *need == what && land(*p) && !later.contains(p) && !given(*p) && fails.get(p).is_none_or(|&n| n < 4));
            let (digs, fills) = (any(Need::Clear), any(Need::Put));
            let cobble = (cobble - owed(&plan, from, &all)).max(0);
            filling = hauling(filling, soil + cobble, digs, fills, stuffed);
            let wait = if seal { HashSet::new() } else { floors(&plan, from, &all) };
            let hope = |p: &BlockPos| !given(*p) && fails.get(p).is_none_or(|&n| n < 4);
            let got = all.iter().filter(|(_, p, need)| *need == Need::Put && hope(p) && if deep(&plan, from, *p) { rubble } else { own.contains(kind(&want(*p))) || cobble > 0 && paved(&plan, from, *p, beds) }).map(|a| a.1).collect();
            // 旁邊還沒有東西可以貼的先不試。真的發生過：牆腳沒有材料，上面 189 件每次回家都試，過兩次門又傳送回家，一塊也沒放
            let fit = sticks(at, &plan, from, got);
            // 換外觀的，手上有新的那塊才拆舊的
            let able: Vec<(i32, BlockPos, Need)> = all.iter().filter(|(_, p, need)| !wait.contains(p) && turn(land(*p), *need, filling) && !later.contains(p) && hope(p) && match need { Need::Clear => !stuffed, Need::Swap => !stuffed && own.contains(kind(&want(*p))), Need::Put => fit.contains(p) }).copied().collect();
            let mut able = steer(able, &live, shun);
            // 這趟輪到外城
            if NORTHWARD.load(std::sync::atomic::Ordering::Relaxed) { able.sort_by_key(|a| !beyond(from, a.1)); }
            let mut left = aims(&able, &broken, from, post);
            // 門的這一邊有得做就先做完，另一邊的等走過去再說
            here(&mut left, |p| side(p) == side(me));
            nearest(&plan, from, me, &mut left);
            // 整地一次有幾千格，只看最近的，不然找路和試視線要算好幾秒，遊戲會停住
            if left.first().is_some_and(|a| land(a.0)) { left.truncate(CLOSE); }
            (all.len(), able, if moves < 6 && left.iter().all(|a| side(a.0) != side(me)) { Err(left) } else { match next_in(if wide { ROUND } else { 8 }, &world.chunks, &plan, from, me, &left, reach, &bad) { Ok(p) => Ok((p, left)), Err(seen) => { left.retain(|a| seen.contains(&a.0)); Err(left) } } })
        };
        if pick.elapsed().as_millis() >= 1000 { println!("        挑下一件花了 {} 毫秒，一共 {total} 件", pick.elapsed().as_millis()); }
        if able.is_empty() && !shun.is_empty() { println!("        離精英怪遠的地方沒有能做的了，做了 {did} 件"); return Ok(total); }
        if stuffed && able.is_empty() { println!("        背包滿了，先放東西，做了 {did} 件"); return Ok(total); }
        crate::mood::topic(if site.razing() { "拆莊園" } else if able.first().is_some_and(|a| { let d = a.1 - from; !plan.contains_key(&(d.x, d.y, d.z)) }) { "整地" } else if able.first().is_some_and(|a| aside(from, a.1) != 0) { "蓋城鎮" } else { "蓋莊園" }, total);
        if begin.elapsed().as_secs() >= secs { println!("        時間到，做了 {did} 件，還剩 {total} 件"); return Ok(total); }
        // 敢打就打完再蓋，打不贏就跑。真的發生過：不蓋了以後站著等傳送，被打死
        if !act::menace(bot, act::WARY)?.is_empty() {
            if !repel(bot, &fence).await? { println!("        有精英怪，先不蓋了，做了 {did} 件"); return Ok(total); }
            top = bot.health()?;
            bad.clear();
            continue;
        }
        if able.first().is_some_and(|a| aside(from, a.1) != 0) && frail(bot)? { println!("        血 {:.0}，不到八成，先不去外圍，做了 {did} 件", bot.health()?); return Ok(total); }
        let pos = bot.position()?;
        if beset(top, bot.health()?, see::foes(bot)?.iter().any(|(e, _)| e.position().is_ok_and(|p| p.distance_to(pos) < act::HORDE))) {
            if !repel(bot, &fence).await? { println!("        先不蓋了，做了 {did} 件"); return Ok(total); }
            top = bot.health()?;
            bad.clear();
            continue;
        }
        // 人掛在梯子上就先站回樓板，這裡不是做事的地方
        let hung = { let world = bot.world()?; let world = world.read(); loft::hung(|p| world.get_block_state(p), from, me) };
        if let Some(to) = hung {
            println!("        掛在梯子上 {} {} {}，先站回去", me.x, me.y, me.z);
            if let Err(e) = loft::climb(bot, to).await { println!("        {e}"); if !crate::go::retreat(bot).await? { return Err("掛在角樓的梯子上下不來".into()); } }
            continue;
        }
        // 接下來不在這座角樓的樓上做，就先爬下來。其他的都是從地面走
        let aloft = { let world = bot.world()?; let world = world.read(); loft::above(|p| world.get_block_state(p), from, me) };
        if let Some((n, _)) = aloft && match &perch { Ok((p, _)) => loft::on(from, p.base).is_none_or(|b| b.0 != n), Err(left) => left.is_empty() } { descend(bot, &fence, from).await?; }
        let me = see::block_at(bot.position()?);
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
        // 深的湖：走到岸邊，蹲著往外鋪一格
        let out = { let world = bot.world()?; let world = world.read(); brink(&world.chunks, &plan, from, me, &able.iter().map(|a| (a.1, a.2)).collect::<Vec<_>>(), reach) };
        if let Some((base, p)) = out && perch.as_ref().map_or(true, |(_, left)| left.first().is_some_and(|a| a.0.y < from.y)) {
            let went = async { near(bot, &fence, base).await?; pave(bot, base, p, stuff(bot, &plan, from, p).ok_or("沒有土")?, &want(p), reach).await }.await;
            bot.set_crouching(false);
            match went { Ok(()) => did += 1, Err(e) => { println!("        湖上鋪不了 {} {} {}：{e}", p.x, p.y, p.z); *fails.entry(p).or_insert(0) += 1; } }
            continue;
        }
        // 先確定真的走得到，走不到就換地方站，不用走過去才知道
        // 要上下角樓的話，看走不走得到梯子旁邊
        if let Ok((perch, _)) = &perch && let stop = (match (loft::on(from, me), loft::on(from, perch.base)) { (a, b) if a == b => perch.base, (Some((n, y)), _) => loft::landing(from, n, y), (_, Some((n, _))) => loft::landing(from, n, 0), _ => perch.base }) && crate::nether::apart(me, stop) <= 8 {
            let way = { let world = bot.world()?; let world = world.read(); crate::go::route(|p| world.get_block_state(p), &fence, &wickets(), me, stop, 0) };
            if way.is_none() { bad.insert(lost(perch.base)); bot.wait_ticks(1).await; continue; } // 讓遊戲時鐘走一下
        }
        // 真的發生過：少一扇門一直放不上去，在缺口來回走了 13 分鐘，一行紀錄都沒有
        if did != last.0 { last = (did, std::time::Instant::now()); }
        if last.1.elapsed().as_secs() >= 60 && let Ok((perch, left)) = &perch {
            let near: Vec<BlockPos> = left.iter().map(|a| a.0).filter(|p| crate::nether::apart(*p, perch.base) <= 6).collect();
            let skip = if near.is_empty() { left.iter().take(1).map(|a| a.0).collect() } else { near };
            println!("        一分鐘沒有進展（換了 {} 個地方站），先跳過 {} 件：{:?}", bad.iter().map(|b| b.0).collect::<HashSet<_>>().len(), skip.len(), skip[0]);
            later.extend(skip);
            last.1 = std::time::Instant::now();
            continue;
        }
        let (perch, left) = match perch { Ok(p) => p, Err(left) => {
            if !left.is_empty() {
                println!("        先跳過 {} 件：{}", left.len(), left.iter().take(6).map(|(p, n)| format!("{n:?} {} {} {} {}", p.x, p.y, p.z, kind(&want(*p)))).collect::<Vec<_>>().join("、"));
                later.extend(left.into_iter().map(|a| a.0));
                bot.wait_ticks(1).await; // 讓遊戲時鐘走一下。真的發生過：外城兩千多格一批一批算，連著二十幾批，卡了幾秒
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
            // 城牆圍起來以後，外面那一側要繞到缺口才走得到。人還沒出籬笆的話先出去，見下面
            if !wide && roamed != Some(did) && later.iter().any(|&p| aside(from, p) != 0 && side(p) == side(me)) { (wide, roamed) = (true, Some(did)); println!("        這一邊能做的都做了，繞到另一邊看看"); later.clear(); bad.clear(); continue; }
            wide = false;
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
            // 大門還沒裝的時候，門擋住就先拆。裝好以後籬笆和小屋的門都會自己開，不用拆
            let walk = match door() { Some(d) => BlockKind::from(act::block(bot, d)?) == BlockKind::OakDoor, None => false };
            let shut = if walk { vec![] } else { let world = bot.world()?; let world = world.read(); doors(|p| world.get_block_state(p), &plan, from) };
            // 樓板擋住了，拆一格爬上去，等一下會補
            if !later.is_empty() && cuts < 8 {
                let hole = { let world = bot.world()?; let world = world.read(); hatch(&world.chunks, &plan, from, me, &later.iter().map(|&p| (p, Need::Put)).collect::<Vec<_>>(), reach) };
                if let Some((base, cut)) = hole {
                    cuts += 1;
                    println!("        樓上搆不到，先拆 {} 塊樓板爬上去", cut.len());
                    let went = async { near(bot, &fence, base).await?; for p in cut { while p.y - see::block_at(bot.position()?).y > 5 { act::up(bot).await?; } act::break_block(bot, p).await?; } Try::Ok(()) }.await;
                    if let Err(e) = went { println!("        樓板：{e}"); }
                    for _ in 0..40 { if see::block_at(bot.position()?).y <= base.y { break; } act::down(bot).await?; }
                    later.clear();
                    bad.clear();
                    continue;
                }
                // 人在門外的話看不到屋裡，進去再看一次
                if !indoors(me) && later.iter().any(|p| p.y >= from.y + 6) && let Some(d) = door() && BlockKind::from(act::block(bot, d)?) == BlockKind::OakDoor {
                    cuts += 1;
                    if cross(bot, d.north(2)).await? { continue; }
                }
            }
            if !later.is_empty() && !open && !shut.is_empty() { open = true; later.clear(); for p in shut { if let Err(e) = act::break_block(bot, p).await { println!("        門拆不下來：{e}"); } } continue; }
            // 整趟連一塊屋頂都放不上去，就不等了
            if !seal && tiles == 0 { (seal, moves) = (true, 0); later.clear(); bad.clear(); continue; }
            give_up(&mut GIVEN.lock().unwrap(), did as usize, later.iter().copied().chain(fails.iter().filter(|f| *f.1 >= 4).map(|f| *f.0)).collect());
            STUCK.store(did == 0, std::sync::atomic::Ordering::Relaxed);
            println!("        能做的都做了，做了 {did} 件，還剩 {total} 件");
            for (p, need) in queue(|p| bot.world().ok()?.read().get_block_state(p), &plan, from).into_iter().take(8).map(|a| (a.1, a.2)) { println!("          還沒做：{need:?} {} {} {} {}，試了 {} 次", p.x, p.y, p.z, want(p), fails.get(&p).unwrap_or(&0)); }
            return Ok(total);
        } };
        // 真的發生過：墊腳的石頭用完了，換了四十幾個地方都站不上去，白花四分鐘
        if perch.high > act::count(bot, &act::filler())? { println!("        墊腳的不夠，先回去拿，做了 {did} 件，還剩 {total} 件"); return Ok(total); }
        // 墊上去以後，下來要一塊一塊挖掉，鎬不夠就先補。真的發生過：石鎬在上面用壞了，用手敲著下來
        if perch.high > 0 && forged < 3 && act::picks_left(bot)? < perch.high as u32 + SPARE {
            println!("        鎬快沒了，先補再墊上去");
            forged += 1;
            match crate::manor::picks(bot).await { Ok(()) => { later.clear(); continue; } Err(e) => println!("        石鎬沒補好：{e}") }
        }
        wide = false;
        let mut aim: HashSet<BlockPos> = left.iter().map(|a| a.0).collect();
        let spot = left.first().and_then(|a| turret(from, a.0));
        if spot.is_some() && spot != post { println!("        去補{}角樓", ["西北", "東北", "東南", "西南"][spot.unwrap()]); }
        post = spot.or(post);
        let before = did;
        // 換地方以前還站在地上，有朋友就先去找他
        if loft::on(from, see::block_at(bot.position()?)).is_none() { crate::talk::bob(bot, &fence).await?; }
        let went = async {
            attend(bot, &fence, from, perch.base).await?;
            for _ in 0..perch.high { act::up(bot).await?; }
            Try::Ok(())
        }.await;
        if let Err(e) = &went { println!("        站不到 {:?}：{e}", perch.feet()); bad.insert(lost(perch.base)); }
        let mut all = queue(|p| bot.world().ok()?.read().get_block_state(p), &plan, from);
        // 站在同一根柱子上，做得到的一直做：先往上，做完再一格一格下來，經過的也順手做
        let (first, mut perch, mut rising) = (perch, perch, true);
        while went.is_ok() && see::block_at(bot.position()?) == perch.feet() {
            if act::close(bot)?.is_some() { break; }
            let own: HashSet<String> = own.iter().filter(|k| item(k).is_some_and(|i| have(bot, i).is_ok_and(|n| n > 0))).cloned().collect();
            let rubble = RUBBLE.iter().any(|&i| have(bot, i).is_ok_and(|n| n > 0));
            let wait = if seal { HashSet::new() } else { floors(&plan, from, &all) };
            let cobble = stones(bot, owed(&plan, from, &all));
            let ok = |q: Perch, p: BlockPos, need: Need, w: &str| !wait.contains(&p) && turn(land(p), need, filling) && !later.contains(&p) && !given(p) && !bad.contains(&(q, p)) && fails.get(&p).is_none_or(|&n| n < 4) && (need == Need::Clear || need == Need::Swap && own.contains(kind(w)) || need == Need::Put && if deep(&plan, from, p) { rubble } else { own.contains(kind(w)) || cobble > 0 && paved(&plan, from, p, beds) });
            // 再墊高要用的石頭，和下來要用的鎬
            let spare = act::count(bot, &act::filler())?.min(act::picks_left(bot)? as i32 - perch.high - 4);
            let (job, more, up) = {
                let world = bot.world()?;
                let world = world.read();
                let job = task(&world.chunks, &plan, from, &all, perch, reach, &aim, |p, need, w| ok(perch, p, need, w));
                let more = if job.is_none() && rising && perch.high > 0 { taller(&world.chunks, &plan, from, &all, perch, reach, ok) } else { None };
                let up = job.is_none() && roofy(&plan, from, &all, perch, |p| !wait.contains(&p) && !later.contains(&p) && !given(p));
                (job, more, up)
            };
            let Some((p, need, wall, point)) = job else {
                if perch.high == 0 || !up { break; }
                let went = match more.filter(|h| h - perch.high <= spare) {
                    Some(high) => async { for _ in perch.high..high { act::up(bot).await?; } Try::Ok(()) }.await,
                    None => { rising = false; act::sink(bot).await }
                };
                if let Err(e) = went { println!("        柱子上：{e}"); break; }
                perch.high = (see::block_at(bot.position()?).y - perch.base.y).max(0);
                if !rising && perch.high == 0 { bot.wait_ticks(10).await; } // 石頭跟著掉到底，一起撿
                continue;
            };
            let what = want(p);
            aim.insert(p); // 順手拆的也要記著，先補好才拆下一塊。真的試過：同時拆了兩個洞
            // 沒有鎬就先下來去補，補不到就跳過，不用手挖
            if need != Need::Put && act::bare(bot, p)? { later.insert(p); if forged < 3 { blunt = true; break; } continue; }
            if need != Need::Put { if let Err(e) = act::break_block(bot, p).await { println!("        拆不掉 {p:?}：{e}"); *fails.entry(p).or_insert(0) += 1; bad.insert((perch, p)); } else { did += 1; } refresh(&mut all, |p| bot.world().ok()?.read().get_block_state(p), &plan, from, p); continue; }
            let fill = deep(&plan, from, p) || paved(&plan, from, p, beds);
            bot.hold(stuff(bot, &plan, from, p).ok_or("沒有這種東西")?)?;
            // 箱子要蹲著放，不然會跟旁邊的合成一個大箱子
            let squat = kind(&what) == "chest";
            if squat { bot.set_crouching(true); bot.wait_ticks(4).await; }
            // 人不會剛好站在格子正中間，照眼睛真的在哪裡再算一次，樓梯和箱子才不會轉歪
            let eye = bot.eye_position()?;
            let (wall, point) = if fill || !turns(&what) { (wall, point) } else { match { let world = bot.world()?; let world = world.read(); put(&world.chunks, eye, reach + SLACK, p, &what) } { Some(a) => a, None => { bot.set_crouching(false); bad.insert((perch, p)); continue; } } };
            if let Err(e) = act::face(bot, point).await { bot.set_crouching(false); return Err(e.into()); }
            bot.block_interact(wall);
            if squat { bot.wait_ticks(2).await; bot.set_crouching(false); }
            let mut ok = false;
            let there = || azalea::Result::Ok({ let now = act::block(bot, p)?; if fill { now.is_collision_shape_full() } else { fits(now, &what) } });
            for _ in 0..12 { bot.wait_ticks(1).await; if there()? { ok = true; break; } }
            // 伺服器有時候慢，或剛好有東西站在那裡：等一下，再放一次，不要馬上換地方
            if !ok && !squat && waits < 10 && act::replaceable(act::block(bot, p)?) && act::close(bot)?.is_none() {
                waits += 1;
                println!("        放不上去 {} {} {}：{}", p.x, p.y, p.z, act::blame(bot, p)?);
                match act::late(bot, &there).await? {
                    Some(t) => { println!("        晚了 {t} 個 tick 才出現"); ok = true; }
                    None if see::block_at(bot.position()?) == perch.feet() => {
                        act::face(bot, point).await?;
                        bot.block_interact(wall);
                        ok = act::late(bot, &there).await?.is_some();
                        println!("        再放一次：{}", if ok { "放上去了" } else { "還是不行" });
                    }
                    None => {}
                }
            }
            refresh(&mut all, |p| bot.world().ok()?.read().get_block_state(p), &plan, from, p);
            if ok { did += 1; if roof(&what, p.y - from.y) { tiles += 1; beside(&mut later, p); } } else {
                *fails.entry(p).or_insert(0) += 1;
                bad.insert((perch, p)); // 換個地方站再試
                println!("        {p:?} 要 {what}，結果是 {:?}", act::block(bot, p)?);
            }
        }
        // 從柱子上下來，墊腳的跟著掉到底，最後一起撿。以前每拆一格就等半秒，一趟光下來就 160 秒
        for _ in 0..perch.high + 2 {
            let y = see::block_at(bot.position()?).y;
            if y <= perch.base.y || (see::block_at(bot.position()?).x, see::block_at(bot.position()?).z) != (perch.base.x, perch.base.z) { break; }
            if let Err(e) = act::sink(bot).await { println!("        下不來：{e}"); crate::home::guard(bot).await?; }
        }
        if perch.high > 0 { bot.wait_ticks(10).await; } // 剛掉的半秒內撿不起來
        if std::mem::take(&mut blunt) {
            println!("        沒有鎬了，先去補");
            forged += 1;
            match crate::manor::picks(bot).await { Ok(()) => { later.clear(); continue; } Err(e) => println!("        石鎬沒補好：{e}") }
        }
        if (site.razing() || site.flat && !filling) && did > before { salvage(bot, &fence, !site.razing()).await?; }
        if did == before { for (p, _) in left { bad.insert((first, p)); } }
        else if did / 50 > before / 50 { println!("        蓋了 {did} 件，還剩 {total} 件，{} 秒", begin.elapsed().as_secs()); }
    }
}

/// 拆下來掉在旁邊的東西撿起來，最多撿 5 秒。背包還空就什麼都撿，不浪費；快滿了只撿蓋東西的材料，土要拿去填洞的時候才撿
async fn salvage(bot: &Client, fence: &Fence, soil: bool) -> Try {
    use azalea::{ecs::query::With, entity::metadata::{Item, ItemItem}};
    let roomy = act::room(bot)? >= 6;
    let good = |k: ItemKind| { let k = k.to_str(); roomy || soil && k == "minecraft:dirt" || ["_log", "_planks", "_stairs", "_slab", "_fence", "_fence_gate", "_door", "_wool", "bookshelf", "book", "ladder", "torch", "barrel", "chest", "enchanting_table", "hay_block"].iter().any(|e| k.ends_with(e)) };
    for _ in 0..100 {
        let me = bot.position()?;
        let any = see::near::<With<Item>>(bot)?.into_iter().any(|e| e.get_component::<ItemItem>().is_some_and(|i| good(i.0.kind())) && e.position().is_ok_and(|p| p.distance_to(me) < 6.));
        if !any || act::room(bot)? == 0 || act::close(bot)?.is_some() { break; }
        act::fetch(bot, fence, good)?;
        bot.wait_ticks(1).await;
    }
    bot.walk(azalea::WalkDirection::None);
    bot.set_jumping(false);
    act::halt(bot, see::block_at(bot.position()?)).await.or(Ok(()))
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
            for y in 60..=top.max(67) { chunks.set_block_state(BlockPos::new(x, y, z), if y > top || high(x, z) < -3 { BlockKind::Water } else if y == top { BlockKind::GrassBlock } else { BlockKind::Dirt }.into()); }
            for y in top.max(67) + 1..72 { chunks.set_block_state(BlockPos::new(x, y, z), BlockKind::Air.into()); }
        } }
        for (x, z) in [(20, 70), (60, 75), (80, 20), (30, 10), (50, 98), (12, 45)] {
            let top = 69 + high(x, z);
            for y in 1..6 { chunks.set_block_state(BlockPos::new(x, top + y, z), BlockKind::OakLog.into()); }
            for a in -2..=2 { for b in -2..=2 { for y in 4..7 { let p = BlockPos::new(x + a, top + y, z + b); if chunks.get_block_state(p).is_some_and(|s| s.is_air()) { chunks.set_block_state(p, BlockKind::OakLeaves.into()); } } } }
        }
        (near, chunks)
    }
    /// 外城的第 n 步之前的都蓋好了，照順序從頭蓋到完。整地的那幾步從高低不平、有水塘的地開始
    fn town(n: usize) -> (i32, i32, usize) {
        let from = BlockPos::new(16, 70, 112);
        let (mut near, mut chunks) = (PartialChunkStorage::new(8), ChunkStorage::default());
        for x in 0..8 { for z in 0..8 { near.set(&ChunkPos::new(x, z), Some(Chunk::default()), &mut chunks); } }
        let (level, step) = (north::level(n), north::draw(n));
        let rough: HashSet<(i32, i32)> = level.iter().copied().collect();
        for x in 0..128 { for z in 0..128 {
            let d = (x - from.x, z - from.z);
            let high = if rough.contains(&d) { (((x as f64) / 5.).sin() * 3. + ((z as f64) / 4.).cos() * 2.).round() as i32 } else { 0 };
            for y in 58..=69 + high { chunks.set_block_state(BlockPos::new(x, y, z), if y == 69 + high { BlockKind::GrassBlock } else { BlockKind::Dirt }.into()); }
            if high < -2 || north::harbour(d.0, d.1) && d.1 < 0 { for y in 66 + high.min(0)..70 { chunks.set_block_state(BlockPos::new(x, y, z), BlockKind::Water.into()); } }
        } }
        let place = |b: &Build| for (&(x, y, z), w) in b { if let Some(s) = estate::state(w) { chunks.set_block_state(from + BlockPos::new(x, y, z), s); } };
        // 內城的北牆
        if step.keys().any(|c| c.2 > 0) { place(&estate::design(&Taste::new(2, true), &[Part::WallNorth]).into_iter().filter(|(c, _)| c.2 < 15 && (-8..110).contains(&c.0)).collect()); }
        for k in 0..n { place(&north::draw(k)); }
        let mut plan: Draft = Plan::new().into();
        plan.outward(&(0..=n).collect::<Vec<_>>());
        // 從離這一步最近的大街上開始
        let mid = step.keys().map(|c| c.2).chain(level.iter().map(|c| c.1)).fold((i32::MAX, i32::MIN), |a, z| (a.0.min(z), a.1.max(z)));
        let street = (-94..0).flat_map(|z| (42..=50).map(move |x| (x, z))).filter(|&(x, z)| [0, 1].iter().all(|y| chunks.get_block_state(from + BlockPos::new(x, *y, z)).is_some_and(|s| s.is_air())) && chunks.get_block_state(from + BlockPos::new(x, -1, z)).is_some_and(|s| s.is_collision_shape_full())).min_by_key(|c| (c.1 - (mid.0 + mid.1) / 2).abs()).unwrap();
        let mut me = from + BlockPos::new(street.0, 0, street.1);
        let (did, climbed, left) = erect(&chunks, &plan, from, &mut me);
        for a in left.iter().take(12) { println!("{} 剩 {:?} {:?} {}，旁邊 {:?}", north::name(n), a.0 - from, a.1, wanted(&plan, from, a.0), [a.0.up(1), a.0.down(1), a.0.north(1), a.0.south(1), a.0.east(1), a.0.west(1)].map(|p| chunks.get_block_state(p).map(|s| BlockKind::from(s).to_str()))); }
        (did, climbed, left.len())
    }
    #[test]
    fn builds_the_north_town() {
        let only = std::env::var("STEP").ok().map(|s| s.split('-').map(|n| n.parse::<usize>().unwrap()).collect::<Vec<_>>());
        let todo: Vec<usize> = (0..north::ALL).filter(|n| only.as_ref().is_none_or(|a| (a[0]..=*a.last().unwrap()).contains(n))).collect();
        let (next, bad) = (std::sync::atomic::AtomicUsize::new(0), Mutex::new(vec![]));
        std::thread::scope(|s| for _ in 0..4 { s.spawn(|| while let Some(&n) = todo.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            let begin = std::time::Instant::now();
            match std::panic::catch_unwind(|| town(n)) {
                Ok((did, climbed, left)) => { println!("{n} {}：做了 {did} 件，墊了 {climbed} 格，剩 {left}，{:.0} 秒", north::name(n), begin.elapsed().as_secs_f32()); if left > 0 || did == 0 { bad.lock().unwrap().push(north::name(n)); } }
                Err(_) => bad.lock().unwrap().push(north::name(n)),
            }
        }); });
        assert!(bad.lock().unwrap().is_empty(), "{:?}", bad.lock().unwrap());
    }
    /// 在模擬裡把設計圖蓋完，跟 work 一樣做不到的先跳過，有進展再回頭試，卡住就傳送回 me 開始的地方。
    /// 回傳做了幾件事、墊了幾格、剩下做不到的
    /// 照遊戲的規則，站在 eye 對著 wall 的 point 放 want，出來的方向對不對
    fn lands(want: &str, at: BlockPos, wall: BlockPos, point: Vec3, eye: Vec3) -> bool {
        let (k, d, n) = (kind(want), point - eye, at - wall);
        let look = if d.x.abs() > d.z.abs() { if d.x > 0. { "east" } else { "west" } } else if d.z > 0. { "south" } else { "north" };
        let back = match look { "south" => "north", "north" => "south", "east" => "west", _ => "east" };
        let up = if n.y > 0 { false } else if n.y < 0 { true } else { point.y - point.y.floor() > 0.5 };
        let face = match (n.x, n.y, n.z) { (1, _, _) => "east", (-1, _, _) => "west", (_, _, 1) => "south", (_, _, -1) => "north", _ => "" };
        let is = |key: &str, v: &str| prop(want, key).is_none_or(|w| w == v);
        if k.ends_with("_stairs") { is("facing", look) && is("half", if up { "top" } else { "bottom" }) }
        else if k.ends_with("_slab") { is("type", if up { "top" } else { "bottom" }) }
        else if k.ends_with("_log") || k == "hay_block" { is("axis", if n.x != 0 { "x" } else if n.y != 0 { "y" } else { "z" }) }
        else if k.ends_with("_door") { is("facing", look) }
        else if k.ends_with("_gate") { prop(want, "facing").is_none_or(|w| ["north", "south"].contains(&w) == ["north", "south"].contains(&look)) }
        else if ["chest", "furnace", "carved_pumpkin"].contains(&k) { is("facing", back) }
        else if k == "barrel" { is("facing", if d.y.abs() > d.x.abs().max(d.z.abs()) { "up" } else { back }) }
        else if k == "ladder" { is("facing", face) }
        else { true }
    }
    fn erect(chunks: &ChunkStorage, plan: &Draft, from: BlockPos, me: &mut BlockPos) -> (i32, i32, Vec<(BlockPos, Need)>) {
        let (mut did, mut climbed, mut since, mut lost, mut cuts, home) = (0, 0, usize::MAX, false, 0, *me);
        let bad = HashSet::new();
        let mut seal = false;
        let (mut wide, mut roamed) = (false, None);
        let mut torn: HashSet<BlockPos> = HashSet::new(); // 換外觀拆掉、還沒補上的
        let mut spot = None; // 上次在第幾座角樓
        let mut later: HashSet<BlockPos> = HashSet::new();
        let mut all = queue(|p| chunks.get_block_state(p), plan, from);
        for _ in 0..50_000 {
            let wait = if seal { HashSet::new() } else { floors(plan, from, &all) };
            let able: Vec<_> = all.iter().filter(|a| !later.contains(&a.1) && !wait.contains(&a.1)).copied().collect();
            let mut left = if MIXED.get() { stage(able) } else { aims(&able, &HashSet::new(), from, spot) };
            if !MIXED.get() && left.iter().all(|a| kind(wanted(plan, from, a.0)) == "torch") { nearest(plan, from, *me, &mut left); }
            if left.is_empty() {
                // 門拆了又裝不算有進展
                let more = all.iter().filter(|a| !gateway(wanted(plan, from, a.1))).count();
                let stuck = more >= since;
                if stuck && !wide && roamed != Some(did) && later.iter().any(|&p| aside(from, p) != 0) { (wide, roamed) = (true, Some(did)); later.clear(); continue; }
                wide = false;
                if !seal && (later.is_empty() || stuck && cuts >= 12) && !wait.is_empty() { (seal, since) = (true, usize::MAX); later.clear(); continue; }
                if later.is_empty() || stuck && cuts >= 12 { return (did, climbed, all.into_iter().map(|a| (a.1, a.2)).collect()); }
                since = more;
                later.clear();
                // 家裡的門跟 work 一樣不拆，只剩外面的時候才是
                let out = all.iter().all(|a| aside(from, a.1) != 0);
                for p in doors(|p| chunks.get_block_state(p), plan, from).into_iter().filter(|&p| !out || aside(from, p) != 0) { let tall = chunks.get_block_state(p).is_some_and(|s| BlockKind::from(s).to_str().ends_with("_door")); chunks.set_block_state(p, BlockKind::Air.into()); if tall { chunks.set_block_state(p.up(1), BlockKind::Air.into()); } }
                if stuck {
                    cuts += 1;
                    let Some((base, cut)) = hatch(chunks, plan, from, *me, &all.iter().map(|a| (a.1, a.2)).collect::<Vec<_>>(), 4.5 - SLACK) else { (cuts, all) = (12, queue(|p| chunks.get_block_state(p), plan, from)); continue };
                    println!("   站 {:?} 拆 {:?}", base - from, cut.iter().map(|&p| p - from).collect::<Vec<_>>());
                    for &p in &cut { assert!((0..=(p.y - base.y)).any(|h| act::sight(chunks, Perch { base, high: h }.eye(), 4.5 - SLACK, p, false).is_some()), "看不到樓板"); chunks.set_block_state(p, BlockKind::Air.into()); }
                    (*me, since) = (base, usize::MAX);
                }
                all = queue(|p| chunks.get_block_state(p), plan, from);
                continue;
            }
            // 深的湖從岸邊往外鋪
            if left[0].0.y < from.y && let Some((base, p)) = brink(chunks, plan, from, *me, &all.iter().filter(|a| !later.contains(&a.1)).map(|a| (a.1, a.2)).collect::<Vec<_>>(), 4.5 - SLACK) {
                let want = wanted(plan, from, p);
                chunks.set_block_state(p, estate::state(want).unwrap());
                refresh(&mut all, |p| chunks.get_block_state(p), plan, from, p);
                (*me, did, lost) = (base, did + 1, false);
                continue;
            }
            let perch = match next_in(if wide { ROUND } else { 8 }, chunks, plan, from, *me, &left, 4.5 - SLACK, &bad) { Ok(p) => p, Err(seen) => {
                if !wide && !lost && *me != home { (*me, lost) = (home, true); continue; }
                lost = false;
                later.extend(seen);
                continue;
            } };
            (lost, wide) = (false, false);
            let (far, hops, _) = WALKED.get();
            let gap = perch.base - *me;
            let mut aim: HashSet<BlockPos> = left.iter().map(|a| a.0).collect();
            WALKED.set((far + ((gap.x * gap.x + gap.z * gap.z) as f64).sqrt(), hops + (turret(from, left[0].0).is_some_and(|c| spot.replace(c) != Some(c))) as i32, WALKED.get().2));
            let (here, there) = (loft::on(from, *me), loft::on(from, perch.base));
            let y = |a: Option<(usize, i32)>| a.map_or(0, |a| a.1);
            RUNGS.set(RUNGS.get() + if here.map(|a| a.0) == there.map(|a| a.0) { (y(here) - y(there)).abs() } else { y(here) + y(there) });
            *me = perch.base;
            climbed += perch.high;
            // 墊腳的方塊真的放上去，才知道會不會擋到或被當成要清的
            for n in 0..perch.high { chunks.set_block_state(perch.base.up(n), BlockKind::Dirt.into()); }
            let (mut any, mut perch, mut rising) = (false, perch, true);
            // 站在同一根柱子上，做得到的一直做：先往上，再一格一格下來
            loop {
                let wait = if seal { HashSet::new() } else { floors(plan, from, &all) };
                let ok = |p: BlockPos, _: Need, _: &str| !later.contains(&p) && !wait.contains(&p);
                let Some((p, need, wall, point)) = (if MIXED.get() { job(chunks, plan, from, &all, perch, 4.5 - SLACK, ok) } else { task(chunks, plan, from, &all, perch, 4.5 - SLACK, &aim, ok) }) else {
                    if perch.high == 0 { break; }
                    if !roofy(plan, from, &all, perch, |p| !later.contains(&p)) { for n in 0..perch.high { chunks.set_block_state(perch.base.up(n), BlockKind::Air.into()); } break; }
                    if rising && let Some(high) = taller(chunks, plan, from, &all, perch, 4.5 - SLACK, |_, p, _, _| !later.contains(&p) && !wait.contains(&p)) {
                        for n in perch.high..high { chunks.set_block_state(perch.base.up(n), BlockKind::Dirt.into()); }
                        climbed += high - perch.high;
                        perch.high = high;
                        continue;
                    }
                    rising = false;
                    perch.high -= 1;
                    chunks.set_block_state(perch.base.up(perch.high), BlockKind::Air.into());
                    continue;
                };
                let want = wanted(plan, from, p);
                aim.insert(p);
                if need == Need::Put {
                    assert!(lands(want, p, wall, point, perch.eye()), "{want} 會放歪");
                    // 人站偏的話照眼睛的位置再算一次：放得準，或換個地方站，不會放歪
                    if turns(want) { for (a, b) in [(0.3, 0.3), (-0.3, 0.3), (0.3, -0.3), (-0.3, -0.3)] {
                        let eye = perch.eye() + Vec3::new(a, 0., b);
                        assert!(put(chunks, eye, 4.5, p, want).is_none_or(|(w, q)| lands(want, p, w, q, eye)), "站偏了 {want} 會放歪");
                    } }
                }
                if need == Need::Swap { torn.insert(p); } else { torn.remove(&p); }
                assert!(torn.len() <= 1, "同時拆了 {} 個洞：{torn:?}", torn.len());
                chunks.set_block_state(p, if need != Need::Put { BlockKind::Air.into() } else { estate::state(want).unwrap() });
                // 底下的土挖掉，上面的草和落葉會跟著掉
                if need == Need::Clear && chunks.get_block_state(p.up(1)).is_some_and(|s| ["leaf_litter", "short_grass", "tall_grass", "wheat", "cornflower", "dandelion", "poppy"].contains(&BlockKind::from(s).to_str().trim_start_matches("minecraft:"))) { chunks.set_block_state(p.up(1), BlockKind::Air.into()); }
                if need == Need::Put && kind(want).ends_with("_door") { chunks.set_block_state(p.up(1), estate::state(&want.replace("half=lower", "half=upper")).unwrap()); }
                refresh(&mut all, |p| chunks.get_block_state(p), plan, from, p);
                if need == Need::Put && roof(want, p.y - from.y) { beside(&mut later, p); }
                did += 1;
                if did == TRIP { let (far, hops, _) = WALKED.get(); WALKED.set((far, hops, far)); }
                any = true;
            }
            assert!(any, "選了 {perch:?} 卻什麼都做不了");
            assert!(loft::hung(|p| chunks.get_block_state(p), from, *me).is_none(), "站在梯子上 {:?}", *me - from);
            // 站在角樓樓上的時候，都要爬得下來、走得出去，不會把自己關在裡面
            if let Some((n, _)) = loft::on(from, *me) {
                let at = |p: BlockPos| chunks.get_block_state(p);
                let mut walk = flood(plan.unlocked(at, from), *me, |p| crate::nether::apart(p, *me) <= 10);
                upstairs(at, plan, from, &mut walk, |p| crate::nether::apart(p, *me) <= 10);
                assert!(walk.keys().any(|&p| p.y <= from.y + 1 && turret(from, p) != Some(n)), "關在 {:?} 裡面了", *me - from);
            }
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
        // 正下方很深的地底可以放
        assert!(land.close(BlockPos::new(-300, 52, -40)) && !land.close(BlockPos::new(-300, 34, -40)));
    }
    /// 門底下是洞就不走那扇門
    #[test]
    fn needs_a_floor_under_the_gate() {
        let (gate, hole) = (BlockPos::new(5, 64, 5), std::cell::Cell::new(true));
        let at = |p: BlockPos| Some(if p == gate.down(1) && hole.get() { BlockState::AIR } else if p.y < 64 { BlockKind::Dirt.into() } else { BlockState::AIR });
        let ends = (gate.west(1), gate.east(1));
        assert!(!usable(at, ends) && crate::go::floored(at, &[gate]).is_empty());
        hole.set(false);
        assert!(usable(at, ends) && crate::go::floored(at, &[gate]) == [gate]);
    }
    /// 身上有土也要先把這裡的坡挖完，不能只想著填別的地方的洞
    #[test]
    fn keeps_the_roof_until_the_stuff_is_ready() {
        let mut site = Site { from: BlockPos::new(0, 64, 0), seed: 2, east: true, done: vec![Part::House], flat: true, ..Default::default() };
        assert!(!roofing(&site, &Default::default()).is_empty());
        assert!(roofing(&site, &[("oak_log".to_string(), 2000), ("cobblestone".to_string(), 2000)].into()).is_empty());
        site.done.push(Part::Upper);
        assert!(roofing(&site, &Default::default()).is_empty());
    }
    #[test]
    fn digs_here_with_dirt_in_the_bag() {
        assert!(turn(true, Need::Clear, false) && !turn(true, Need::Put, false));
        assert!(turn(true, Need::Put, true) && !turn(true, Need::Clear, true));
        assert!(turn(false, Need::Put, false) && turn(false, Need::Clear, true));
        // 莊園的洞排在城鎮的坡前面，不先挑掉的話，坡就輪不到
        let all = [(-1, BlockPos::new(0, 63, 0), Need::Put), (TOWN - 1001, BlockPos::new(90, 65, 0), Need::Clear)];
        assert!(!together(all[0].0, all[1].0));
        let first = all.iter().find(|a| turn(true, a.2, false)).unwrap();
        assert_eq!(first.2, Need::Clear);
    }
    #[test]
    fn finishes_this_side_first() {
        let (a, b) = ((BlockPos::new(1, 0, 0), Need::Clear), (BlockPos::new(9, 0, 0), Need::Clear));
        let near = |p: BlockPos| p.x < 5;
        let mut left = vec![b, a];
        here(&mut left, near);
        assert_eq!(left, [a]);
        let mut left = vec![b];
        here(&mut left, near);
        assert_eq!(left, [b], "這邊沒有就都留著，才知道要過門");
    }
    /// 拿著地圖的時候不能再問 bot：它要等遊戲主程式，主程式又在等地圖，就永遠卡住。
    /// 真的發生過：數身上有幾塊土寫在裡面，十幾分鐘內鎖死四次，一直斷線重連
    #[test]
    fn never_asks_the_bot_while_holding_the_map() {
        let mut bad = vec![];
        for f in std::fs::read_dir("src").unwrap().map(|f| f.unwrap().path()).filter(|f| f.extension().is_some_and(|e| e == "rs")) {
            let s = std::fs::read_to_string(&f).unwrap();
            for (i, m) in s.match_indices(concat!("let world = world", ".read();")) {
                let (mut deep, from) = (0, i + m.len());
                let end = s[from..].find(|c| { deep += (c == '{') as i32 - (c == '}') as i32; deep < 0 }).map_or(s.len(), |n| from + n);
                let held = s[from..end].split("drop(").next().unwrap();
                if held.lines().any(|l| { let l = l.split("//").next().unwrap(); l.contains("bot.") || l.contains("(bot,") || l.contains("(bot)") }) { bad.push(format!("{}:{}", f.display(), s[..i].lines().count())); }
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }
    #[test]
    fn hauls_dirt_in_loads() {
        // 撿到一塊不急著填；挖夠一批、背包滿了、沒得挖了才填，填到一塊不剩
        assert!(!hauling(false, 1, true, true, false) && !hauling(false, LOAD - 1, true, true, false));
        assert!(!hauling(true, 29, true, false, false) && hauling(true, 29, false, false, false), "洞都填不到就回去挖");
        assert!(hauling(false, LOAD, true, true, false) && hauling(true, 1, true, true, false) && !hauling(true, 0, true, true, false));
        assert!(hauling(false, 5, true, true, true) && hauling(false, 5, false, true, false) && !hauling(false, 0, false, true, true));
    }
    /// 整個帝國的地都要一樣高：買下來的地裡，坡要挖、洞要填，連沒蓋東西的地方；沒買的不動；離建築遠的湖留著
    #[test]
    fn levels_the_whole_empire() {
        let from = BlockPos::new(-342, 64, -80);
        let site = Site { from, seed: 2, east: true, done: vec![Part::House], flat: true, ..Default::default() };
        let whole = whole(2, true);
        let [x0, z0, x1, z1] = whole.0;
        assert!((x1 - x0) > 80 && (z1 - z0) > 80);
        // 西半邊是自己的
        let half = from.x + (x0 + x1) / 2;
        OWNED.with(|o| *o.borrow_mut() = vec![[from.x + x0, 60, from.z + z0, half, 90, from.z + z1]]);
        let plan = site.draft();
        assert!((x0..=half - from.x).all(|x| (z0..=z1).all(|z| plan.level.contains(&(x, z)))));
        let core = |c: &(i32, i32)| (-1..=estate::SIZE).contains(&(c.0 - estate::CORE.0)) && (-1..=estate::SIZE).contains(&(c.1 - estate::CORE.1));
        assert!(plan.level.iter().filter(|c| !core(c)).all(|c| c.0 + from.x <= half), "動到沒買的地");
        let mut open = (x0..half - from.x).flat_map(|x| (z0..z1).map(move |z| (x, z))).filter(|c| !whole.1.contains(c) && !core(c));
        let (hill, pit, lake) = (open.next().unwrap(), open.nth(200).unwrap(), open.last().unwrap());
        let on = |c: (i32, i32), y| from + BlockPos::new(c.0, y, c.1);
        let at = |p: BlockPos| Some(if p == on(hill, 0) { BlockKind::GrassBlock.into() } else if p == on(pit, -1) { BlockState::AIR } else if p == on(lake, -1) { BlockKind::Water.into() } else if p.y < 64 { BlockKind::Dirt.into() } else { BlockState::AIR });
        let all = queue(at, &plan, from);
        let earth: Vec<_> = all.iter().filter(|a| !plan.contains_key(&{ let d = a.1 - from; (d.x, d.y, d.z) })).map(|a| (a.1, a.2)).collect();
        assert_eq!(earth.len(), 2, "{earth:?}");
        assert!(earth.contains(&(on(hill, 0), Need::Clear)) && earth.contains(&(on(pit, -1), Need::Put)));
        assert_eq!(grading(&all, &plan, from), (1, 1));
        OWNED.with(|o| o.borrow_mut().clear());
    }
    /// 洞裡有落葉堆也要填，拆剩的柵欄要收；籬笆照整平後的高度，四邊都有門，門朝外
    #[test]
    fn fills_littered_holes() {
        let from = BlockPos::new(-342, 64, -80);
        let site = Site { from, seed: 2, east: true, done: vec![Part::House], flat: true, ..Default::default() };
        let plan = site.draft();
        let (cx, cz) = estate::CORE;
        // 找莊園裡兩格空地：一格是有落葉的洞，一格上面立著柵欄
        let mut bare = (1..estate::SIZE - 1).flat_map(|a| (1..estate::SIZE - 1).map(move |c| (a + cx, c + cz))).filter(|&(x, z)| (-2..3).all(|y| !plan.contains_key(&(x, y, z))));
        let (hole, post) = (bare.next().unwrap(), bare.last().unwrap());
        let (pit, stick) = (from + BlockPos::new(hole.0, -1, hole.1), from + BlockPos::new(post.0, 0, post.1));
        let at = |litter: bool| move |p: BlockPos| Some(if p == pit { if litter { BlockKind::LeafLitter.into() } else { BlockState::AIR } } else if p == stick { BlockKind::OakFence.into() } else if p.y < 64 { BlockKind::GrassBlock.into() } else { BlockState::AIR });
        let has = |all: Vec<(i32, BlockPos, Need)>, p, n| all.iter().any(|a| a.1 == p && a.2 == n);
        assert!(has(queue(at(true), &plan, from), pit, Need::Clear) && has(queue(at(false), &plan, from), pit, Need::Put));
        assert!(has(queue(at(true), &plan, from), stick, Need::Clear));
        assert!(undone(at(true), &plan, from).contains(&pit));
        let all = ring(at(true), &site, &plan.ponds).unwrap();
        let gates: Vec<_> = all.iter().filter(|a| kind(a.1) == "oak_fence_gate").collect();
        assert!(all.keys().all(|c| c.1 >= 0));
        for way in ["north", "south", "west", "east"] { assert!(gates.iter().any(|g| prop(g.1, "facing") == Some(way)), "{way} 沒有門"); }
        for (&(x, _, z), w) in gates { let d = match prop(w, "facing") { Some("north") => (0, -1), Some("south") => (0, 1), Some("west") => (-1, 0), _ => (1, 0) }; assert!(estate::enclosed((x - d.0, 0, z - d.1)) && !estate::enclosed((x + d.0, 0, z + d.1))); }
    }
    /// 一直差很多的話，重連三次就相信，同一趟再看幾次也不會又從頭懷疑；記下新的數字以後才清掉
    #[test]
    fn stops_doubting() {
        let mut seen = 0;
        for n in 1..=3 { assert!(!believe(Some(14), 492, seen)); seen = doubts(Some(14), 492, seen); assert_eq!(seen, n); }
        for _ in 0..3 { assert!(believe(Some(14), 492, seen)); seen = doubts(Some(14), 492, seen); }
        assert_eq!(doubts(Some(492), 492, seen), 0);
    }
    /// 記下來的件數跟全部看得到時數的一樣
    #[test]
    fn counts_the_same_as_seen() {
        let site = Site { from: BlockPos::new(-342, 64, -80), seed: 2, east: true, done: vec![Part::House, Part::Field], ..Default::default() };
        let plan: Draft = site.plan().into();
        let at = |p: BlockPos| Some(if p.y < 64 { BlockState::from(BlockKind::GrassBlock) } else { BlockState::AIR });
        let n: i32 = short(at, &plan, site.from).values().sum();
        assert!(n > 200);
        assert_eq!(tally(&undone(at, &plan, site.from), &plan, site.from), n);
    }
    /// 圖上的大田要認得是自己的；同一個地方改蓋房子就不算
    #[test]
    fn remembers_the_big_fields() {
        let site = Site { from: BlockPos::new(-342, 64, -80), seed: 2, east: true, done: vec![Part::House, Part::Field, Part::Field2], ..Default::default() };
        let plan: Draft = site.plan().into();
        let waters: Vec<BlockPos> = plan.iter().filter(|(_, w)| kind(w) == "water").map(|(&(x, y, z), _)| site.from + BlockPos::new(x, y, z)).collect();
        let farms: Vec<_> = waters.iter().flat_map(|&w| crate::farm::big(w)).collect();
        assert_eq!(farms.len(), 18);
        assert!(farms.iter().all(|f| !buried(&plan, site.from, f)));
        let house = Draft::from(plan.iter().map(|(&at, w)| (at, if kind(w) == "wheat" { "oak_planks".into() } else { w.clone() })).collect::<Plan>());
        assert!(farms.iter().all(|f| buried(&house, site.from, f)));
    }
    #[test]
    fn stays_in_the_claim() {
        let site = Site { from: BlockPos::new(-342, 64, -80), seed: 2, east: true, done: vec![Part::House, Part::Path, Part::Pen, Part::Chimney], ..Default::default() };
        let claim = [[-314, 57, -55, -274, 75, -15]];
        assert!([Part::Lamps, Part::Garden, Part::Portal, Part::Field, Part::Shelves].iter().all(|&p| within(&site, p, &claim)));
        assert!(!within(&site, Part::Upper, &claim) && !within(&site, Part::Avenue, &claim));
    }
    #[test]
    fn no_walls_means_no_inside() {
        assert_eq!(split(false, false, true, true), split(false, false, false, false), "房子和籬笆都拆了，到處都通");
        assert_ne!(split(true, false, true, true), split(true, false, false, true));
        assert_ne!(split(false, true, true, true), split(false, true, false, false));
    }
    /// 牆腳沒有材料，上面的就貼不上去；牆腳有了，整面都貼得到
    #[test]
    fn brings_only_what_can_stick() {
        let (_near, chunks) = act::tests::flat(&[]);
        let from = BlockPos::new(8, 70, 8);
        let plan: Plan = (0..4).flat_map(|x| (0..5).map(move |y| ((x, y, 0), if y < 2 { "cobbled_deepslate" } else { "cobblestone" }.to_string()))).collect();
        let all = |low: i32| (0..4).flat_map(|x| (low..5).map(move |y| from + BlockPos::new(x, y, 0))).collect::<Vec<_>>();
        let see = |all: Vec<BlockPos>| sticks(|p| chunks.get_block_state(p), &plan, from, all).len();
        assert_eq!(see(all(2)), 0, "只有上面幾排的材料");
        assert_eq!(see(all(0)), 20);
        assert_eq!(see([all(2), vec![from, from.up(1)]].concat()), 14, "有一根柱子就從那裡接過去");
        assert_eq!(see(vec![]), 0);
        // 火把底下那塊沒有材料，旁邊有也沒用
        let plan: Plan = [((0, 0, 0), "cobblestone"), ((0, 1, 0), "cobblestone"), ((1, 0, 0), "glass"), ((1, 1, 0), "torch")].map(|(c, k)| (c, k.to_string())).into();
        let see = |all: &[(i32, i32)]| { let all = all.iter().map(|&(x, y)| from + BlockPos::new(x, y, 0)).collect(); sticks(|p| chunks.get_block_state(p), &plan, from, all).len() };
        assert_eq!((see(&[(0, 0), (0, 1), (1, 1)]), see(&[(0, 0), (0, 1), (1, 0), (1, 1)])), (2, 4));
    }
    /// 小屋裡面缺一塊、門關著：走進去放，不站在門口，也不用拆門
    #[test]
    fn works_inside_a_closed_hut() {
        let from = BlockPos::new(8, 70, 8);
        let mut plan = Plan::new();
        for x in 0..5 { for z in 0..5 { for y in 0..4 { if y == 3 || x % 4 == 0 || z % 4 == 0 { plan.insert((x, y, z), "cobblestone".into()); } } } }
        for (y, half) in [(0, "lower"), (1, "upper")] { plan.insert((2, y, 4), format!("oak_door facing=north,half={half},hinge=left,open=false,powered=false")); }
        let (_near, chunks) = act::tests::flat(&[]);
        for (&(x, y, z), w) in &plan { chunks.set_block_state(from + BlockPos::new(x, y, z), estate::state(w).unwrap()); }
        plan.insert((2, 0, 1), "cobblestone".into());
        let mut plan: Draft = plan.into();
        let left = [(from + BlockPos::new(2, 0, 1), Need::Put)];
        let go = |plan: &Draft| next(&chunks, plan, from, from + BlockPos::new(2, 0, 8), &left, 4.35, &HashSet::new());
        assert!(go(&plan).is_err(), "不認得這扇門");
        plan.lodges = vec![(2, 0, 4)];
        let d = go(&plan).expect("走得進去").base - from;
        assert!((1..4).contains(&d.x) && (1..4).contains(&d.z), "站在 {d:?}");
        // 做完要走出來：在裡面才算關著，在外面不算
        let p = |x, z| from + BlockPos::new(x, 0, z);
        let shut = |me| shut_in(|p| chunks.get_block_state(p), &[(p(2, 4), Some(p(2, 5)))], me);
        assert_eq!((shut(p(1, 2)), shut(p(2, 6)), shut(p(40, 40))), (Some(p(2, 5)), None, None));
    }
    /// 城牆、角樓、城門不管先蓋好哪幾樣，從家門口都走得到帝國外面
    #[test]
    fn never_walls_itself_in() {
        let castle = [Part::WallNorth, Part::WallEast, Part::WallSouth, Part::WallWest, Part::Towers, Part::Gate];
        let before: Vec<Part> = PARTS.into_iter().filter(|p| p.era() < 2 && *p != Part::Fence).collect();
        let shut = act::tests::share(1 << castle.len(), |mask| {
            let some: Vec<Part> = castle.into_iter().enumerate().filter(|(n, _)| mask >> n & 1 == 1).map(|a| a.1).collect();
            let plan = estate::design(&Taste::new(2, true), &[before.clone(), some.clone()].concat());
            let at = |p: BlockPos| match plan.get(&(p.x, p.y, p.z)) {
                Some(w) if kind(w).ends_with("_door") || kind(w).ends_with("_gate") => Some(BlockState::AIR),
                Some(w) => estate::state(w),
                None => Some(if p.y < 0 { BlockKind::Stone } else { BlockKind::Air }.into()),
            };
            let (x, _, z) = estate::entry(&Taste::new(2, true));
            let seen = flood(at, BlockPos::new(x, 0, z + 2), |p| (-2..estate::LAND + 2).contains(&p.x) && (-2..estate::LAND + 2).contains(&p.z) && (0..3).contains(&p.y));
            let out = seen.keys().any(|p| p.x < 0 || p.z < 0 || p.x >= estate::LAND || p.z >= estate::LAND);
            (!out).then(|| some.iter().map(|p| p.name()).collect::<Vec<_>>().join("、"))
        });
        let shut: Vec<String> = shut.into_iter().flatten().collect();
        assert!(shut.is_empty(), "這樣蓋會走不出去：{shut:?}");
    }
    /// 存下來的真地形：走得進小屋，站得到每個舊木桶前面。NOW=檔案 cargo test recorded_land_opens_the_huts
    #[test]
    fn recorded_land_opens_the_huts() {
        let Some((_near, chunks, by)) = recorded() else { return };
        let (site, at) = (Site::load().unwrap(), |p| chunks.get_block_state(p));
        let start = door().unwrap().south(2) - by;
        let casks: Vec<BlockPos> = site.draft().iter().filter(|(_, w)| kind(w) == "chest").map(|(&(x, y, z), _)| site.from + BlockPos::new(x, y, z) - by).filter(|&p| at(p).is_some_and(|s| BlockKind::from(s) == BlockKind::Barrel)).collect();
        let near = |all: Vec<BlockPos>| all.into_iter().map(|p| p - by).collect::<Vec<_>>();
        let (doors, gates) = (near(wickets()), near(posterns()));
        // 跟 boxes::front 一樣，疊在上面的也是站在地板上開
        let open = |p: BlockPos| at(p).is_some_and(|s| s.is_collision_shape_empty());
        let way = |c: BlockPos, doors: &[BlockPos]| [c.south(1), c.north(1), c.east(1), c.west(1)].into_iter().flat_map(|p| (0..estate::LAYERS).map(move |n| p.down(n))).filter(|&p| open(p) && open(p.up(1)) && !open(p.down(1))).find_map(|p| crate::go::route(at, &Fence::default(), doors, start, p, 0));
        println!("{} 扇門，{} 個舊木桶，只認得籬笆的門就有 {} 個到不了", doors.len(), casks.len(), casks.iter().filter(|c| way(**c, &gates).is_none()).count());
        let all: Vec<_> = casks.iter().map(|&c| (c + by, way(c, &doors).map(|w| w.len()))).collect();
        for (p, n) in all.iter().filter_map(|a| Some((a.0, a.1?))) { println!("{} {} {}：走 {n} 步", p.x, p.y, p.z); }
        let lost: Vec<_> = all.iter().filter(|a| a.1.is_none()).map(|a| (a.0.x, a.0.y, a.0.z)).collect();
        assert!(lost.is_empty(), "走不到 {lost:?}");
    }
    /// 把現在的圖和整個帝國的圖寫成檔案，給外面的腳本看：PLAN=檔案 cargo test writes_the_plan
    #[test]
    fn writes_the_plan() {
        let Ok(file) = std::env::var("PLAN") else { return };
        let site = Site::load().unwrap();
        let list = |b: &mut dyn Iterator<Item = (&(i32, i32, i32), &String)>| b.map(|(p, w)| serde_json::json!([p.0 + site.from.x, p.1 + site.from.y, p.2 + site.from.z, w])).collect::<Vec<_>>();
        let (all, now) = (estate::design(&Taste::new(site.seed, site.east), &PARTS), site.draft());
        let free: Vec<_> = (1..=4).map(vacant).collect();
        std::fs::write(file, serde_json::json!({ "all": list(&mut all.iter()), "now": list(&mut now.iter()), "free": free }).to_string()).unwrap();
    }
    /// 用畫面存下來的方塊看整地剩的為什麼做不到：BLOCKS=檔案 cargo test levels_the_real_estate
    #[test]
    fn levels_the_real_estate() {
        let Ok(file) = std::env::var("BLOCKS") else { return };
        let raw = std::fs::read(file).unwrap();
        let cut = raw.iter().position(|&b| b == 10).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&raw[..cut]).unwrap();
        let n = |x: &serde_json::Value| x.as_i64().unwrap() as i32;
        let (x0, y0, z0, w, h) = (n(&v["at"][0]), n(&v["at"][1]), n(&v["at"][2]), n(&v["w"]), n(&v["h"]));
        let kinds: Vec<BlockState> = v["names"].as_array().unwrap().iter().map(|s| estate::state(s.as_str().unwrap().trim()).unwrap_or(BlockKind::Stone.into())).collect();
        let (mut near, mut chunks) = (PartialChunkStorage::new(8), ChunkStorage::default());
        for x in 0..7 { for z in 0..7 { near.set(&ChunkPos::new(x, z), Some(Chunk::default()), &mut chunks); } }
        let to = |x: i32, y: i32, z: i32| BlockPos::new(x - x0, y, z - z0);
        for (i, k) in raw[cut + 1..].chunks(2).enumerate() { let i = i as i32; chunks.set_block_state(to(x0 + i % w, y0 + i / (w * w), z0 + i / w % w), kinds[u16::from_le_bytes([k[0], k[1]]) as usize]); }
        let _ = h;
        let at = |p| chunks.get_block_state(p);
        let from = to(-342, 64, -80);
        let old: Vec<Part> = std::env::var("OLD").unwrap_or_default().split_whitespace().filter_map(Part::named).collect();
        let done: Vec<Part> = std::env::var("DONE").map_or(old.clone(), |d| d.split_whitespace().filter_map(Part::named).collect());
        let site = Site { from, seed: 2, east: true, flat: true, done, old, ..Default::default() };
        let plan = site.draft();
        let mut me = to(-294, 64, std::env::var("FROM_Z").map_or(-45, |z| z.parse().unwrap()));
        let all = queue(at, &plan, from);
        let walk = flood(at, me, |p| (p - me).length_squared() < 90 * 90);
        println!("要做 {} 件，從 {:?} 走得到 {} 格", all.len(), me, walk.len());
        let soil: Vec<_> = all.iter().filter(|a| a.2 == Need::Put && wanted(&plan, from, a.1) == "dirt").map(|a| (a.1.x + x0, a.1.y, a.1.z + z0)).collect();
        println!("還要填土 {} 格：{soil:?}", soil.len());
        for (r, p, need) in all.iter().step_by(12) {
            let by = walk.keys().filter(|b| (b.x - p.x).abs() <= 4 && (b.z - p.z).abs() <= 4).count();
            println!("  {r} {need:?} {} {} {} 現在 {:?} 要 {}　旁邊走得到 {by} 格 held {}", p.x + x0, p.y, p.z + z0, at(*p).map(BlockKind::from), wanted(&plan, from, *p), held(at, *p, wanted(&plan, from, *p)));
        }
        let (did, climbed, left) = erect(&chunks, &plan, from, &mut me);
        let mut by: HashMap<String, i32> = HashMap::new();
        for (p, n) in &left { *by.entry(format!("{n:?} {} y{}", kind(wanted(&plan, from, *p)), p.y)).or_default() += 1; }
        println!("人在 {} {} {}，走得到 {} 格，剩的：{by:?}", me.x + x0, me.y, me.z + z0, flood(at, me, |p| (p - me).length_squared() < 90 * 90).len());
        println!("模擬做了 {did} 件，墊 {climbed} 格，剩 {} 件：{:?}", left.len(), left.iter().take(12).map(|(p, n)| (p.x + x0, p.y, p.z + z0, *n)).collect::<Vec<_>>());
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
        let mut site = Site { from, seed: 2, east: true, done: vec![Part::House, Part::Pen, Part::Path, Part::Lamps, Part::Garden, Part::Chimney, Part::Portal, Part::Field], ..Default::default() };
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
    /// 外城整地在真地形上算得夠快：NOW 是快照，ME 是人在哪裡。照真的那樣挑地方、挖、跳過，數一共算了幾輪、花多久
    #[test]
    fn levels_without_freezing() {
        let (Some((_near, chunks, off)), Ok(me)) = (recorded(), std::env::var("ME")) else { return };
        let n: Vec<i32> = me.split_whitespace().map(|n| n.parse().unwrap()).collect();
        let mut site = Site::load().unwrap();
        site.from = BlockPos::new(site.from.x - off.x, site.from.y, site.from.z - off.z);
        let (from, plan) = (site.from, site.draft());
        let mut me = BlockPos::new(n[0] - off.x, n[1], n[2] - off.z);
        let (mut later, mut bad, mut dug, mut skips, mut longest) = (HashSet::new(), HashSet::new(), 0, 0, 0);
        let (mut list, mut pick) = (0, 0);
        let begun = std::time::Instant::now();
        for round in 0..600 {
            let t = std::time::Instant::now();
            let at = |p| chunks.get_block_state(p);
            let mut left: Vec<(BlockPos, Need)> = queue(at, &plan, from).into_iter().filter(|a| a.2 == Need::Clear && beyond(from, a.1) && !later.contains(&a.1) && at(a.1).is_some()).map(|a| (a.1, a.2)).collect();
            if left.is_empty() || dug >= 400 { println!("第 {round} 輪做完"); break; }
            nearest(&plan, from, me, &mut left);
            left.truncate(CLOSE);
            list += t.elapsed().as_millis();
            let t2 = std::time::Instant::now();
            let got = next_in(8, &chunks, &plan, from, me, &left, 4.35, &bad);
            pick += t2.elapsed().as_millis();
            longest = longest.max(t.elapsed().as_millis());
            match got {
                Ok(p) => {
                    let can_do: Vec<BlockPos> = left.iter().map(|a| a.0).filter(|&t| can(&chunks, p, 4.35, t, Need::Clear, "air").is_some()).collect();
                    if can_do.is_empty() { bad.insert(lost(p.base)); continue; }
                    (me, dug) = (p.base, dug + can_do.len());
                    for t in can_do { chunks.set_block_state(t, BlockState::AIR); }
                }
                Err(seen) => { skips += 1; later.extend(seen); }
            }
        }
        println!("挖了 {dug} 格，跳過 {skips} 輪共 {} 格，花 {} 毫秒（列清單 {list}、挑地方 {pick}），最久一輪 {longest} 毫秒", later.len(), begun.elapsed().as_millis());
        assert!(dug >= 200, "一直在跳過，沒有挖到");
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
        println!("要放的：{kinds:?}，其中會擋住往下蓋的：{:?}", kinds.keys().filter(|k| !rare(k)).collect::<Vec<_>>());
        println!("要清的：{:?}", queue(at, &plan, from).iter().filter(|a| a.2 == Need::Clear).map(|a| (real(a.1), a.0, at(a.1).map(|s| BlockKind::from(s).to_str().to_string()))).collect::<Vec<_>>());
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
        let site = Site { from: BlockPos::new(-342, 64, -80), seed: 2, east: true, done: vec![Part::House, Part::Pen], ..Default::default() };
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
    /// 三層全是箱子，最高那格是空的；木桶、放歪的和最高那格的要換掉
    #[test]
    fn stacks_only_chests() {
        for (seed, east) in [(2, true), (5, false)] {
            let t = Taste::new(seed, east);
            let plan = estate::design(&t, &[Part::House, Part::Shelves]);
            for (x, _, z) in estate::boxes(&t) { for h in 0..=estate::LAYERS { assert_eq!(plan[&(x + estate::CORE.0, h, z + estate::CORE.1)].trim_end(), if h < estate::LAYERS { estate::CASE } else { "air" }); } }
            // 梯子旁邊的也是箱子，不重複，也不擋到梯子
            let all = estate::shelves(&t);
            assert!(all.len() <= crate::boxes::ALL && all.iter().collect::<HashSet<_>>().len() == all.len(), "{all:?}");
            assert!(all.iter().all(|&(x, h, z)| plan[&(x + estate::CORE.0, h, z + estate::CORE.1)].trim_end() == estate::CASE), "{all:?}");
            let plan = estate::design(&t, &estate::PARTS);
            assert!(all.iter().all(|&(x, h, z)| kind(&plan[&(x + estate::CORE.0, h, z + estate::CORE.1)]) == "chest"), "全部蓋好以後箱子還在");
            let last = all[all.len() - 1];
            assert!((0..5).all(|h| kind(&plan[&(last.0 + 1 + estate::CORE.0, h, last.2 + estate::CORE.1)]) == "ladder"), "梯子還在");
        }
        let all = estate::design(&Taste::new(2, true), &estate::PARTS);
        assert!(all.values().all(|w| kind(w) != "barrel"), "木桶全部換成箱子");
        let s = |w: &str| estate::state(w).unwrap();
        assert!(!relic(s(estate::CASE), 0) && relic(s(estate::CASE), 3) && relic(s("barrel facing=south,open=false"), 1));
        assert!(relic(s("chest facing=east,type=single,waterlogged=false"), 0) && !relic(BlockKind::Air.into(), 3));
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
    fn grows_an_empire() { grow(meadow, 80); }
    /// 有坡、有深湖的地也蓋得完
    #[test]
    fn grows_on_hills() { grow(hills, 41); }
    fn grow(land: fn() -> (PartialChunkStorage, ChunkStorage), z: i32) {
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
            let mut me = from + BlockPos::new(48, 0, z);
            let old = Draft::from(estate::design(&t, &order[..i]));
            for (_, p, need) in queue(|p| chunks.get_block_state(p), &old, from) { chunks.set_block_state(p, if need == Need::Clear { BlockKind::Air } else { BlockKind::Dirt }.into()); }
            for (&(x, y, z), w) in &old.plan { if let Some(s) = estate::state(w) { chunks.set_block_state(from + BlockPos::new(x, y, z), s); } }
            let plan = Draft::from(estate::design(&t, &order[..=i]));
            let begin = std::time::Instant::now();
            let (did, climbed, left) = erect(&chunks, &plan, from, &mut me);
            println!("{}：{did} 件，墊 {climbed} 格，剩 {}，{:.1} 秒，人在 {:?}", p.name(), left.len(), begin.elapsed().as_secs_f32(), me - from);
            for (p, need) in left.iter().take(40) { let d = *p - from; println!("   {need:?} {d:?} {}", wanted(&plan, from, *p)); }
            if !left.is_empty() { bad.lock().unwrap().push(p.name()); }
        }); });
        assert!(bad.lock().unwrap().is_empty(), "有放不到的：{:?}", bad.lock().unwrap());
    }
    /// 蓋好的深色石牆換成淺色的：拆一塊補一塊，牆上最多只有一個洞，缺的先補，最後全部換完
    #[test]
    fn swaps_the_walls_one_block_at_a_time() {
        let t = Taste::new(2, true);
        let done: Vec<Part> = PARTS.into_iter().filter(|p| p.era() < 2 && *p != Part::Fence || [Part::WallNorth, Part::WallEast, Part::WallSouth, Part::WallWest, Part::Towers].contains(p)).collect();
        let (old, new) = (estate::plan(&t, &done, 0), estate::plan(&t, &done, 1));
        let (_near, chunks) = meadow();
        let from = BlockPos::new(4, 70, 4);
        let at = |p| chunks.get_block_state(p);
        for (&(x, y, z), w) in &old { chunks.set_block_state(from + BlockPos::new(x, y, z), estate::state(w).unwrap()); }
        let was = Worn::new(worn(&old, &new));
        let mut plan: Draft = new.into();
        assert!(queue(at, &Draft::from(old.clone()), from).iter().all(|a| !old.contains_key(&{ let d = a.1 - from; (d.x, d.y, d.z) })), "舊的都蓋好了");
        plan.restyle(was);
        let what = |have: BlockKind| { let c = plan.was.0.iter().find(|(c, w)| c.1 == 3 && kind(w) == "cobblestone" && kind(&plan[*c]) == "stone_bricks").unwrap().0; cell(|_| Some(have.into()), &plan, from, *c, &plan[c]).map(|a| a.2) };
        assert_eq!([BlockKind::Cobblestone, BlockKind::Dirt, BlockKind::Air, BlockKind::StoneBricks].map(what), [Some(Need::Swap), Some(Need::Clear), Some(Need::Put), None], "原本那塊才是換，別的東西照樣清掉");
        assert!(plan.was.0.iter().all(|(c, w)| !foreign(at(from + BlockPos::new(c.0, c.1, c.2)).unwrap(), &plan[c], &plan.ours) || sealed(at, from + BlockPos::new(c.0, c.1, c.2), c.1, w)), "舊的石頭不能當成別人的");
        // 少了幾塊的先補
        let gone: Vec<BlockPos> = { let mut all: Vec<_> = plan.was.0.keys().filter(|c| c.1 > 0).copied().collect(); all.sort(); all.into_iter().step_by(97).map(|c| from + BlockPos::new(c.0, c.1, c.2)).collect() };
        for &p in &gone { chunks.set_block_state(p, BlockState::AIR); }
        // 不換外觀、只補這幾塊的話，哪幾塊本來就補不到：角樓封頂以後，裡面的從外面看不到
        let before: HashSet<BlockPos> = {
            let (_near, chunks) = meadow();
            for (&(x, y, z), w) in &old { chunks.set_block_state(from + BlockPos::new(x, y, z), estate::state(w).unwrap()); }
            for &p in &gone { chunks.set_block_state(p, BlockState::AIR); }
            erect(&chunks, &Draft::from(old.clone()), from, &mut (from + BlockPos::new(48, 0, 80))).2.into_iter().map(|a| a.0).collect()
        };
        println!("不換外觀也補不到的 {} 塊：{:?}", before.len(), before.iter().map(|&p| p - from).collect::<Vec<_>>());
        assert!(before.iter().all(|p| !plan.was.1.contains(&{ let d = *p - from; (d.x, d.y, d.z) })), "補不到的只能是外面看不到的");
        let all = queue(at, &plan, from);
        let first = all.iter().position(|a| a.2 == Need::Swap).unwrap();
        assert!(gone.iter().all(|p| all[..first].iter().any(|a| a.1 == *p)), "缺的排在換的前面");
        let swaps = all.len() - first;
        assert!(all[first..].iter().all(|a| a.2 == Need::Swap));
        let mut me = from + BlockPos::new(48, 0, 80);
        let begin = std::time::Instant::now();
        let (did, climbed, left) = erect(&chunks, &plan, from, &mut me);
        println!("要換 {swaps} 塊、先補 {} 塊；做了 {did} 件，墊 {climbed} 格，剩 {} 件，{:.1} 秒", gone.len(), left.len(), begin.elapsed().as_secs_f32());
        let mut need = BTreeMap::new();
        for (c, _) in &plan.was.0 { if !sealed(at, from + BlockPos::new(c.0, c.1, c.2), c.1, &plan[c]) && fits(at(from + BlockPos::new(c.0, c.1, c.2)).unwrap(), &plan[c]) { *need.entry(kind(&plan[c]).to_string()).or_insert(0) += 1; } }
        println!("要用 {need:?}");
        for (p, need) in left.iter().take(30) { let d = *p - from; println!("   {need:?} {d:?} {}", wanted(&plan, from, *p)); }
        assert!(left.iter().all(|a| before.contains(&a.0)), "有換不到的");
    }
    /// 城牆一邊有精英怪，就去另一邊蓋；被嚇跑過的那一段這趟都不去，只是看到的話，別的做完還是會去
    #[test]
    fn builds_away_from_elites() {
        let p = |x: i32, z: i32| BlockPos::new(x, 64, z);
        let all: Vec<_> = [p(3, 3), p(92, 3), p(92, 92), p(3, 92)].map(|q| (0, q, Need::Swap)).into();
        let left = |live: &[BlockPos], shun: &[BlockPos]| steer(all.clone(), live, shun).into_iter().map(|a| a.1).collect::<Vec<_>>();
        assert_eq!(left(&[], &[]).len(), 4);
        assert_eq!(left(&[], &[p(88, 90)]), [p(3, 3), p(92, 3), p(3, 92)], "剛才在東南角被嚇跑");
        assert_eq!(left(&[p(5, 5)], &[p(88, 90)]), [p(92, 3), p(3, 92)], "西北角又看到一隻");
        assert_eq!(left(&[p(3, 3), p(92, 3), p(92, 92), p(3, 92)], &[]).len(), 4, "每一邊都有的話照平常，靠近了再躲");
        assert!(left(&[], &[p(3, 3), p(92, 3), p(92, 92), p(3, 92)]).is_empty(), "每一邊都嚇跑過就不去了");
        // 整圈城牆不管在哪裡遇到，都還有一半以上的地方可以去
        let ring: Vec<_> = estate::rim(3, 3, 90, 90).map(|(x, z)| (0, p(x, z), Need::Swap)).collect();
        for a in ring.iter().step_by(7) { let n = steer(ring.clone(), &[], &[a.1]).len(); assert!(n * 2 > ring.len(), "{:?} 旁邊有的話只剩 {n}", a.1); }
    }
    /// 蓋好一層樓板和梯子就站上去蓋上面的，墊的柱子少很多，也一樣蓋得完。每一步都下得來（檢查寫在 erect 裡）。
    /// 真的發生過：在角樓 279 秒，爬上爬下就用掉 251 秒，只放了 26 塊
    #[test]
    fn builds_towers_from_their_own_floors() {
        let t = Taste::new(2, true);
        let done: Vec<Part> = PARTS.into_iter().take_while(|p| *p != Part::Gate).collect();
        let from = BlockPos::new(4, 70, 4);
        let plan: Draft = estate::design(&t, &done).into();
        let tries = act::tests::share(2, |n| {
            loft::GROUNDED.set(n == 0);
            (WALKED.set((0., 0, 0.)), RUNGS.set(0));
            let (_near, chunks) = meadow();
            // 牆蓋到一格高，上面的全部還沒有，門也還沒裝，跟現在剩的三座差不多
            let gap = |p: BlockPos, y: i32, w: &str| turret(from, p).is_some() && (y >= 1 || gateway(w));
            for (&(x, y, z), w) in plan.iter() { let p = from + BlockPos::new(x, y, z); if !gap(p, y, w) && let Some(s) = estate::state(w) { chunks.set_block_state(p, s); } }
            let gone = queue(|p| chunks.get_block_state(p), &plan, from).iter().filter(|a| a.2 == Need::Put).count();
            let mut me = from + BlockPos::new(48, 0, 60);
            let (did, climbed, left) = erect(&chunks, &plan, from, &mut me);
            // 墊一格上去再拆下來約 2.5 秒，爬一格梯子 0.4 秒，走一格 0.23 秒
            let (walked, rungs) = (WALKED.get().0, RUNGS.get());
            let secs = climbed as f64 * 2.5 + rungs as f64 * 0.4 + walked * 0.23;
            println!("{}：缺 {gone} 塊，做了 {did} 件，墊 {climbed} 格，爬梯子 {rungs} 格，走 {walked:.0} 格，路上約 {:.0} 分鐘，剩 {} 件", if n == 0 { "從地面" } else { "站樓上" }, secs / 60., left.len());
            for (p, need) in left.iter().take(8) { println!("   {need:?} {:?} {}", *p - from, wanted(&plan, from, *p)); }
            (secs, left.len())
        });
        let [old, new] = tries[..] else { unreachable!() };
        assert!(new.1 <= old.1, "站樓上蓋反而多剩 {} 件", new.1 as i32 - old.1 as i32);
        assert!(new.0 < old.0 * 0.7, "沒有快多少：{:.0} 秒和 {:.0} 秒", old.0, new.0);
    }
    /// 梯子那一格不是站的地方。
    /// 真的發生過：西北角樓只差上面兩格梯子，她選了梯子那格要站上去，一直滑下來，6 秒後放棄
    #[test]
    fn never_stands_on_a_ladder() {
        let t = Taste::new(2, true);
        let done: Vec<Part> = PARTS.into_iter().take_while(|p| *p != Part::Gate).collect();
        let from = BlockPos::new(4, 70, 4);
        let plan: Draft = estate::design(&t, &done).into();
        let (_near, chunks) = meadow();
        for (&(x, y, z), w) in plan.iter() { if !(turret(from, from + BlockPos::new(x, y, z)).is_some() && gateway(w)) && let Some(s) = estate::state(w) { chunks.set_block_state(from + BlockPos::new(x, y, z), s); } }
        let at = |p| chunks.get_block_state(p);
        let rung = estate::state("ladder facing=south,waterlogged=false").unwrap();
        for n in 0..4 { for top in 6..13 {
            let shaft = loft::landing(from, n, 0).north(1);
            for h in 0..13 { chunks.set_block_state(shaft.up(h), if h < top { rung } else { BlockState::AIR }); }
            let left: Vec<(BlockPos, Need)> = (top..13).map(|h| (shaft.up(h), Need::Put)).collect();
            // 從門外、從樓上，和人掛在梯子上的時候
            for me in [loft::landing(from, n, 0), loft::landing(from, n, 6), shaft.up(6), shaft.up(top)] {
                // 掛在梯子上會先站回樓板，見 work
                let me = loft::hung(at, from, me).unwrap_or(me);
                let perch = next_in(8, &chunks, &plan, from, me, &left, 4.5 - SLACK, &HashSet::new()).unwrap_or_else(|e| panic!("{n} 梯子到 {top}，人在 {:?}，{} 件都做不到", me - from, e.len()));
                assert_ne!((perch.base.x, perch.base.z), (shaft.x, shaft.z), "{n} 梯子到 {top}，人在 {:?}", me - from);
                // 就算還沒站回去，也不選梯子那一格
                let perch = next_in(8, &chunks, &plan, from, shaft.up(6), &left, 4.5 - SLACK, &HashSet::new());
                assert!(perch.is_err() || perch.is_ok_and(|p| (p.base.x, p.base.z) != (shaft.x, shaft.z)));
            }
        } }
    }
    /// 角樓一座補完才補下一座，不會在四個角落之間一直跑，也補得跟一起蓋一樣完整。
    /// 真的發生過：四座照高低一起蓋，一趟 5 分鐘走了 633 格，只做了 45 件
    #[test]
    fn finishes_one_tower_at_a_time() {
        let t = Taste::new(2, true);
        let done: Vec<Part> = PARTS.into_iter().take_while(|p| *p != Part::Gate).collect();
        let from = BlockPos::new(4, 70, 4);
        let plan: Draft = estate::design(&t, &done).into();
        let tries = [true, false].map(|mixed| {
            MIXED.set(mixed);
            WALKED.set((0., 0, 0.));
            let (_near, chunks) = meadow();
            // 四座的牆都蓋到 6 格高，城牆上的火把和角樓裡的樓板、梯子、門還沒有，跟她現在一樣
            let gap = |p: BlockPos, y: i32, w: &str| if turret(from, p).is_some() { y >= 6 || gateway(w) || y >= 0 && ["oak_planks", "ladder"].contains(&kind(w)) } else { aside(from, p) != 0 && y == 6 && kind(w) == "torch" };
            for (&(x, y, z), w) in plan.iter() { let p = from + BlockPos::new(x, y, z); if !gap(p, y, w) && let Some(s) = estate::state(w) { chunks.set_block_state(p, s); } }
            let all = queue(|p| chunks.get_block_state(p), &plan, from);
            let gone = all.iter().filter(|a| a.2 == Need::Put).count();
            assert!(gone > 1500, "只缺 {gone} 塊");
            if !mixed {
                let order: Vec<_> = all.iter().filter(|a| a.2 == Need::Put && a.0 >= TOWN).filter_map(|a| turret(from, a.1)).collect();
                assert!(order.is_sorted(), "一座一座來");
                let none = HashSet::new();
                let spots = |post| aims(&all, &none, from, post).iter().map(|a| turret(from, a.0)).collect::<HashSet<_>>();
                assert_eq!(spots(None), HashSet::from([Some(0)]), "先補角樓，火把最後");
                assert_eq!(spots(Some(2)), HashSet::from([Some(2)]), "正在補第三座就留在那裡");
                // 西北角有精英怪就換東北角；牠走開以後不跑回來
                let nw = from + BlockPos::new(6, 0, 6);
                let away = steer(all.clone(), &[nw], &[]);
                assert_eq!(aims(&away, &none, from, Some(0)).iter().map(|a| turret(from, a.0)).collect::<HashSet<_>>(), HashSet::from([Some(1)]));
                // 前面還有別的沒做，到了現場也要做專程來做的。以前會白爬一趟
                let left = aims(&all, &none, from, Some(2));
                let me = from + BlockPos::new(89, 0, 80);
                let perch = next_in(ROUND, &chunks, &plan, from, me, &left, 4.5 - SLACK, &HashSet::new()).expect("走得到東南角樓");
                let aim = left.iter().map(|a| a.0).collect();
                for n in 0..perch.high { chunks.set_block_state(perch.base.up(n), BlockKind::Dirt.into()); }
                assert!(job(&chunks, &plan, from, &all, perch, 4.5 - SLACK, |_, _, _| true).is_none());
                assert!(task(&chunks, &plan, from, &all, perch, 4.5 - SLACK, &aim, |_, _, _| true).is_some());
                for n in 0..perch.high { chunks.set_block_state(perch.base.up(n), BlockKind::Air.into()); }
            }
            let mut me = from + BlockPos::new(48, 0, 60);
            let (did, _, left) = erect(&chunks, &plan, from, &mut me);
            let (far, turns, trip) = WALKED.get();
            println!("{}：缺 {gone} 塊，做了 {did} 件，走 {far:.0} 格，前 {TRIP} 件走 {trip:.0} 格，換 {turns} 次角落，剩 {} 件", if mixed { "一起蓋" } else { "一座一座" }, left.len());
            for (p, need) in left.iter().take(6) { println!("   {need:?} {:?} {}", *p - from, wanted(&plan, from, *p)); }
            (far, turns, left.len(), trip)
        });
        MIXED.set(false);
        let [old, new] = tries;
        assert!(new.2 <= old.2, "一座一座蓋反而多剩 {} 件", new.2 as i32 - old.2 as i32);
        assert!(new.1 * 2 < old.1 && new.0 * 1.5 < old.0 && new.3 * 2. < old.3, "沒有少走多少");
    }
    /// 照她現在真的蓋到的樣子換：UNDONE=runs/undone.txt cargo test swaps_what_stands。還沒蓋的先拿掉，再看蓋不蓋得完、換不換得完
    #[test]
    fn swaps_what_stands_there_now() {
        let (Ok(file), Some(site)) = (std::env::var("UNDONE"), Site::load()) else { return };
        let t = Taste::new(site.seed, site.east);
        let (old, from) = (estate::plan(&t, &site.done, 0), BlockPos::new(4, 70, 4));
        let (_near, chunks) = meadow();
        for (&(x, y, z), w) in &old { if let Some(s) = estate::state(w) { chunks.set_block_state(from + BlockPos::new(x, y, z), s); } }
        for p in cells(&file).unwrap() { let d = p - site.from; if d.y >= 0 && old.contains_key(&(d.x, d.y, d.z)) { chunks.set_block_state(from + d, BlockState::AIR); } }
        let new = estate::design(&t, &site.done);
        let was = Worn::new(worn(&old, &new));
        let mut plan: Draft = new.into();
        plan.restyle(was);
        let all = queue(|p| chunks.get_block_state(p), &plan, from);
        println!("要換 {} 塊，要放 {} 塊", all.iter().filter(|a| a.2 == Need::Swap).count(), all.iter().filter(|a| a.2 == Need::Put).count());
        let mut me = from + BlockPos::new(48, 0, 60);
        let (did, climbed, left) = erect(&chunks, &plan, from, &mut me);
        println!("做了 {did} 件，墊 {climbed} 格，剩 {} 件", left.len());
        for (p, need) in left.iter().take(40) { let d = *p - from; println!("   {need:?} {d:?} {}", wanted(&plan, from, *p)); }
        assert!(left.iter().all(|a| a.1 != Need::Put), "有補不回去的洞");
    }
    /// 真的發生過：拆完重蓋，鎮上的小屋排在主屋前面
    #[test]
    fn builds_the_home_before_the_town() {
        let from = BlockPos::new(4, 70, 4);
        let at = |p: BlockPos| Some(if p.y < 70 { BlockKind::Dirt } else { BlockKind::Air }.into());
        for flat in [false, true] {
            let plan = Site { from, seed: 2, east: true, done: vec![Part::House, Part::Huts, Part::Granary, Part::WallWest], flat, ..Default::default() }.draft();
            let all = queue(at, &plan, from);
            let home = all.iter().filter(|a| aside(from, a.1) == 0).count();
            println!("整平 {flat}：莊園 {home} 件，外面 {} 件", all.len() - home);
            assert!(home > 500 && all.len() - home > 1000);
            assert!(all[..home].iter().all(|a| aside(from, a.1) == 0), "先蓋完莊園");
            // 同一個階段不會把兩邊混在一起，莊園蓋完以後外面照原本的順序
            for i in [0, home / 2, home - 1] { assert!(stage(all[i..].to_vec()).iter().all(|a| aside(from, a.0) == 0)); }
            let rest: Vec<i32> = all[home..].iter().map(|a| a.0 - TOWN).collect();
            assert!(rest.is_sorted() && rest.iter().all(|r| r.abs() < TOWN / 2));
        }
        assert_eq!([together(-1000, -1), together(-1, -1), together(5, 6), together(5, 7), together(5, TOWN), together(TOWN - 1000, TOWN - 5), together(TOWN - 1000, TOWN), together(TOWN + 5, TOWN + 6)], [false, true, true, false, false, true, false, true]);
    }
    /// 二樓的牆好了，把整個屋頂蓋上去要墊幾格。墊一格要放一塊再挖一塊，是蓋屋頂最花時間、最耗鎬的
    #[test]
    fn roofs_with_few_climbs() {
        let all = act::tests::share(8, |n| {
            let t = Taste::new(n as u32 / 2, n % 2 == 0);
            let (_near, chunks) = meadow();
            let from = BlockPos::new(4, 70, 4);
            let plan = Draft::from(estate::design(&t, &estate::manor()));
            for (&(x, y, z), w) in &plan.plan { if let Some(s) = estate::state(w) { chunks.set_block_state(from + BlockPos::new(x, y, z), s); } }
            let mut n = 0;
            for (&(x, y, z), w) in &plan.plan {
                if roof(w, y) { n += 1; } else if !(inner(&plan, (x, y, z)) || y > 0 && ["torch", "ladder"].contains(&kind(w))) { continue; }
                chunks.set_block_state(from + BlockPos::new(x, y, z), BlockKind::Air.into());
            }
            let mut me = from + BlockPos::new(48, 0, 80);
            let (did, climbed, _) = erect(&chunks, &plan, from, &mut me);
            // 跟真的一樣，蓋完再看一次，差的再補
            let (more, high, left) = erect(&chunks, &plan, from, &mut me);
            for (p, need) in &left { let d = *p - from; println!("   沒做：{need:?} {d:?} {}", wanted(&plan, from, *p)); }
            let bare = left.iter().filter(|a| roof(wanted(&plan, from, a.0), a.0.y - from.y)).count();
            (n, did + more, climbed + high, bare)
        });
        for (n, did, climbed, left) in &all { println!("屋頂 {n} 塊，一共做 {did} 件，墊 {climbed} 格，剩 {left} 件"); }
        let each = all.iter().map(|a| a.2).sum::<i32>() as f64 / all.iter().map(|a| a.0).sum::<i32>() as f64;
        println!("平均放一塊屋頂墊 {each:.2} 格");
        assert!(all.iter().all(|a| a.3 == 0) && each < 2.8, "以前是 3.56 格");
    }
    #[test]
    fn moves_on_when_a_few_spots_stay() {
        let mut s = (usize::MAX, 0);
        assert_eq!([9, 9, 9, 9].map(|n| weary(&mut s, n, true)), [false, false, true, true]);
        assert!(!weary(&mut s, 4, true) && !weary(&mut s, 4, false) && !weary(&mut s, 400, true) && !weary(&mut s, 400, true) && !weary(&mut s, 400, true), "有變少就再等，還很多就一直整");
        let mut s = (usize::MAX, 0);
        assert_eq!((0..9).filter(|_| weary(&mut s, 65, true)).count(), 7, "多一格也不會永遠等");
    }
    #[test]
    fn floating_leaves_are_not_ground() {
        let from = BlockPos::new(4, 70, 4);
        let all = [(0, 0, Need::Clear), (0, 3, Need::Clear), (0, 6, Need::Clear), (1, -1, Need::Put), (2, 0, Need::Clear)].map(|(x, y, n)| (0, from + BlockPos::new(x + 900, y, 900), n));
        assert_eq!(grading(&all, &Plan::from([((902, 0, 900), "oak_fence".to_string())]), from), (2, 1));
    }
    /// 樹葉包住的樹幹也清得掉
    #[test]
    fn clears_leaves_around_a_hidden_trunk() {
        let (_near, chunks) = meadow();
        let from = BlockPos::new(4, 70, 4);
        let mut plan = Draft::from(Plan::new());
        plan.level = (20..30).flat_map(|x| (20..30).map(move |z| (x, z))).collect();
        let top = from + BlockPos::new(25, 6, 25);
        for x in -2..=2 { for y in -1..=1 { for z in -2..=2 { chunks.set_block_state(top + BlockPos::new(x, y, z), BlockKind::OakLeaves.into()); } } }
        for y in 0..2 { chunks.set_block_state(top.up(y), BlockKind::OakLog.into()); }
        // 底下要有東西，整地才會看到這棵樹：真的那棵站在土上
        chunks.set_block_state(from + BlockPos::new(25, 0, 25), BlockKind::Dirt.into());
        let mut me = from + BlockPos::new(10, 0, 10);
        let left = erect(&chunks, &plan, from, &mut me).2;
        assert!(left.is_empty() && chunks.get_block_state(top).is_some_and(|s| s.is_air()), "{left:?}");
    }
    /// 洞的最上面那層可以用鵝卵石，圖上有寫的和要種東西的不行，填好以後也不會再挖掉
    #[test]
    fn fills_the_top_with_cobble_too() {
        let from = BlockPos::new(4, 70, 4);
        let plan = Plan::from([((0, -1, 0), "dirt".to_string()), ((1, 0, 0), "cornflower".to_string()), ((3, 0, 0), "oak_fence".to_string())]);
        let beds = planted(&plan);
        let ok = |x: i32, y: i32| paved(&plan, from, from + BlockPos::new(x, y, 0), &beds);
        assert!(ok(2, -1) && ok(3, -1) && !ok(0, -1) && !ok(1, -1) && !ok(2, 0) && !ok(2, -2));
        assert!(!soil(BlockKind::Cobblestone.into()) && !litter(BlockKind::Cobblestone.into(), true), "填好的不能又當成要挖的");
    }
    /// 屋頂上放歪的兩塊會拆掉，屋頂本身不動
    #[test]
    fn takes_off_what_sticks_out_of_the_roof() {
        let t = Taste::new(2, true);
        let (_near, chunks) = meadow();
        let from = BlockPos::new(4, 70, 4);
        let plan = Draft::from(estate::design(&t, &estate::manor()));
        for (&(x, y, z), w) in &plan.plan { if let Some(s) = estate::state(w) { chunks.set_block_state(from + BlockPos::new(x, y, z), s); } }
        assert!(warts(|p| chunks.get_block_state(p), &plan, from).is_empty());
        let free = |c: &(i32, i32, i32)| !plan.contains_key(c);
        let mut tops: Vec<_> = plan.iter().filter(|(c, w)| c.1 >= 6 && roof(w, c.1) && aside(from, from + BlockPos::new(c.0, c.1, c.2)) == 0).map(|(c, _)| (c.0, c.1 + 1, c.2)).filter(free).collect();
        tops.sort();
        // 一塊在屋脊上，一塊在屋簷上面兩格。屋脊上的旁邊沒有地方墊柱子，搆不到就留著，不能為了它拆屋頂
        let (west, low) = (tops.iter().map(|c| c.0).min().unwrap() + 1, tops.iter().map(|c| c.1).min().unwrap());
        let peak = *tops.iter().filter(|c| c.0 == west).max_by_key(|c| c.1).unwrap();
        let eave = *tops.iter().filter(|c| c.1 == low + 1 && c.0 > west + 3).min_by_key(|c| c.0).unwrap();
        let odd = [peak, eave].map(|c| from + BlockPos::new(c.0, c.1, c.2));
        chunks.set_block_state(odd[0], BlockKind::OakPlanks.into());
        chunks.set_block_state(odd[1], BlockKind::CobblestoneStairs.into());
        assert_eq!(warts(|p| chunks.get_block_state(p), &plan, from), odd.into_iter().collect());
        let mut me = from + BlockPos::new(48, 0, 80);
        let left = erect(&chunks, &plan, from, &mut me).2;
        assert!(chunks.get_block_state(odd[1]).is_some_and(|s| s.is_air()), "沒拆掉 {odd:?}");
        assert!(!left.iter().any(|a| roof(wanted(&plan, from, a.0), a.0.y - from.y)), "屋頂被拆了");
    }
    /// 屋頂破了大洞也補得回來，屋脊中間也是
    #[test]
    fn mends_the_roof() {
        let t = Taste::new(2, true);
        let (_near, chunks) = meadow();
        let from = BlockPos::new(4, 70, 4);
        let plan = Draft::from(estate::design(&t, &estate::manor()));
        for (&(x, y, z), w) in &plan.plan { if let Some(s) = estate::state(w) { chunks.set_block_state(from + BlockPos::new(x, y, z), s); } }
        let base = queue(|p| chunks.get_block_state(p), &plan, from).len();
        let top: Vec<_> = plan.keys().filter(|&&(x, y, z)| { let w = &plan[&(x, y, z)]; w != "air" && (6..30).contains(&y) && !kind(w).starts_with("cobblestone")  }).copied().collect();
        println!("屋頂 {} 塊，本來就差 {base}", top.len());
        for &(x, y, z) in &top { chunks.set_block_state(from + BlockPos::new(x, y, z), BlockKind::Air.into()); }
        let mut me = from + BlockPos::new(48, 0, 80);
        let (did, climbed, left) = erect(&chunks, &plan, from, &mut me);
        println!("補了 {did} 件，墊 {climbed} 格，剩 {}", left.len());
        for (p, need) in left.iter().take(40) { let d = *p - from; println!("   {need:?} {d:?} {}", wanted(&plan, from, *p)); }
        assert!(left.is_empty());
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
        assert!(odd.iter().all(|k| ["_leaves", "glass", "torch", "wool", "hay_block", "pumpkin", "gold_block", "bookshelf", "enchanting_table", "brewing_stand", "obsidian", "andesite", "short_grass", "dirt", "cornflower", "oxeye_daisy"].iter().any(|w| k.contains(w))), "{odd:?}");
    }
    /// 莊園的每一樣都照順序蓋上去，每一塊都放得到，方向也對
    #[test]
    fn builds_the_whole_estate() {
        let all = act::tests::share(12, |n| {
            let t = Taste::new(n as u32 / 2, n % 2 == 0);
            let (_near, chunks) = meadow();
            let from = BlockPos::new(4, 70, 4);
            let mut me = from + BlockPos::new(48, 0, 80);
            let (mut done, mut pieces): (Vec<Part>, i32) = (vec![], 0);
            while let Some((p, _)) = estate::wish(&t, &done, estate::Life { food: 20, ..Default::default() }) {
                if p.era() > 0 { break; }
                done.push(p);
                let plan: Draft = estate::design(&t, &done).into();
                // 跟真的一樣，蓋完再看一次，差的再補
                let (did, more, left) = (erect(&chunks, &plan, from, &mut me).0, erect(&chunks, &plan, from, &mut me).0, queue(|p| chunks.get_block_state(p), &plan, from));
                assert!(more <= 2, "第一次就該差不多蓋完，還做了 {more} 件");
                let check = audit(|p| chunks.get_block_state(p), &plan, from);
                assert!(left.is_empty() && check.lack.len() + check.wrong.len() + check.askew.len() + check.chests.len() == 0, "第 {n} 種的{}沒蓋好：{}", p.name(), check.told());
                pieces += did;
            }
            (done.len(), pieces)
        });
        println!("12 種莊園各 {} 樣，共放 {} 件，一格不差也沒有歪的", all[0].0, all.iter().map(|a| a.1).sum::<i32>());
    }

    /// 坡很多的莊園：西邊高、東邊低，有湖、有洞、坡上有樹
    fn slopes() -> (PartialChunkStorage, ChunkStorage) {
        let (near, chunks) = meadow();
        let high = |x: i32, z: i32| (((36 - x) / 5).clamp(-3, 4) + ((z as f64 / 6.).sin() * 1.5).round() as i32).clamp(-4, 5);
        for x in 0..112 { for z in 0..112 {
            let top = 69 + high(x, z);
            for y in 58..=76 { chunks.set_block_state(BlockPos::new(x, y, z), if y > top { BlockKind::Air } else if y == top { BlockKind::GrassBlock } else { BlockKind::Dirt }.into()); }
        } }
        // 湖在莊園東南角的空地，另一個小坑只有空氣
        for x in 60..67 { for z in 63..69 { for y in 66..=76 { chunks.set_block_state(BlockPos::new(x, y, z), if y <= 69 { BlockKind::Water } else { BlockKind::Air }.into()); } } }
        for (x, z) in [(36, 36), (39, 62), (50, 34)] {
            let top = 69 + high(x, z);
            for y in 1..6 { chunks.set_block_state(BlockPos::new(x, top + y, z), BlockKind::OakLog.into()); }
            for a in -2..=2 { for b in -2..=2 { for y in 4..7 { let p = BlockPos::new(x + a, top + y, z + b); if chunks.get_block_state(p).is_some_and(|s| s.is_air()) { chunks.set_block_state(p, BlockKind::OakLeaves.into()); } } } }
        }
        (near, chunks)
    }
    /// 以前照地形蓋的莊園：拆得掉、整得平、箱子和田和傳送門都還在，再一樣一樣蓋回來，籬笆一樣高、走不出去
    #[test]
    fn razes_and_rebuilds_on_level_ground() {
        let (_near, chunks) = slopes();
        let at = |p| chunks.get_block_state(p);
        let from = BlockPos::new(4, 70, 4);
        let t = Taste::new(2, true);
        let old = vec![Part::House, Part::Field, Part::Path, Part::Pen, Part::Lamps, Part::Chimney, Part::Garden, Part::Portal, Part::Upper, Part::Shelves, Part::Enchant, Part::Fence];
        // 以前蓋房子的地方是清空的，其他照原本的坡
        let before = Site { from, seed: 2, east: true, done: old.iter().copied().filter(|p| *p != Part::Fence).collect(), ..Default::default() }.plan();
        for (&(x, y, z), w) in &before { if let Some(s) = estate::state(w) { chunks.set_block_state(from + BlockPos::new(x, y, z), s); } }
        let ring = || estate::rails(&t, |x, z| ground(at, from.x + x, from.z + z, from.y).map(|(a, b)| (a - from.y, b - from.y))).unwrap();
        let tall = || RAILED.with(|r| r.borrow().iter().filter(|(k, w)| kind(w) == "oak_fence" && r.borrow().contains_key(&(k.0, k.1 - 1, k.2))).count());
        let rails = ring();
        for (&(x, y, z), w) in &rails { chunks.set_block_state(from + BlockPos::new(x, y, z), estate::state(w).unwrap()); }
        RAILED.with(|r| *r.borrow_mut() = rails);
        println!("以前的籬笆疊高的 {} 格", tall());
        let mut me = from + BlockPos::new(48, 0, 41);
        let mut site = Site { from, seed: 2, east: true, done: vec![Part::House, Part::Field, Part::Portal, Part::Shelves], old, flat: true, ..Default::default() };
        let furniture: Vec<BlockPos> = estate::shelves(&t).into_iter().map(|(x, y, z)| from + BlockPos::new(x + estate::CORE.0, y, z + estate::CORE.1)).collect();
        let count = |k: BlockKind| (0..112).flat_map(|x| (0..112).flat_map(move |z| (60..90).map(move |y| BlockPos::new(x, y, z)))).filter(|&p| at(p).is_some_and(|s| BlockKind::from(s) == k)).count();
        let begin = std::time::Instant::now();
        let plan = site.draft();
        let (dig, fill) = { let q = queue(at, &plan, from); (q.iter().filter(|a| a.2 == Need::Clear).count(), q.iter().filter(|a| a.2 == Need::Put).count()) };
        let (did, climbed, left) = erect(&chunks, &plan, from, &mut me);
        println!("拆和整地：一開始要挖 {dig} 格、填 {fill} 格，做了 {did} 件，墊 {climbed} 格，剩 {}，{:.1} 秒", left.len(), begin.elapsed().as_secs_f32());
        for (p, n) in left.iter().take(20) { println!("   {n:?} {:?} {}", *p - from, BlockKind::from(at(*p).unwrap()).to_str()); }
        assert!(left.len() <= FEW as usize);
        assert!(furniture.iter().all(|&p| matches!(at(p).map(BlockKind::from), Some(BlockKind::Chest | BlockKind::Barrel))), "箱子不見了");
        assert_eq!((count(BlockKind::Obsidian), count(BlockKind::OakDoor), count(BlockKind::OakFence)), (10, 0, 0));
        // 整塊一樣高，只有湖可以不是
        let bumps: Vec<_> = (0..estate::SIZE).flat_map(|x| (0..estate::SIZE).map(move |z| (x + estate::CORE.0, z + estate::CORE.1))).filter(|&(x, z)| { let up = at(from + BlockPos::new(x, 0, z)).unwrap(); let down = at(from + BlockPos::new(x, -1, z)).unwrap(); soil(up) || down.is_air() }).collect();
        assert!(bumps.len() <= FEW as usize, "還不平：{bumps:?}");
        let lake = count(BlockKind::Water);
        println!("湖還有 {lake} 格水");
        assert!(lake > 20, "湖被填掉了，沒地方打水");
        site.old.clear();
        while let Some((p, _)) = estate::wish_from(&t, &site.done, estate::Life { food: 20, ..Default::default() }, |p| p.era() == 0) {
            if p.era() > 0 { break; }
            // 籬笆照現在的地形重算
            if p == Part::Fence { let all = ring(); RAILED.with(|r| *r.borrow_mut() = all); }
            site.done.push(p);
            let plan = site.draft();
            let begin = std::time::Instant::now();
            let (did, climbed, left) = erect(&chunks, &plan, from, &mut me);
            println!("{}：{did} 件，墊 {climbed} 格，剩 {}，{:.1} 秒", p.name(), left.len(), begin.elapsed().as_secs_f32());
            for (q, n) in left.iter().take(8) { println!("   {n:?} {:?} {}", *q - from, wanted(&plan, from, *q)); }
            assert!(left.len() <= FEW as usize, "{} 有放不到的", p.name());
        }
        println!("重蓋的籬笆疊高的 {} 格", tall());
        assert_eq!(tall(), 0, "整平了就不用疊高");
        let start = from + BlockPos::new(48, 0, 41);
        let seen = flood(at, start, |p| (p.x - start.x).abs() < 34 && (p.z - start.z).abs() < 34);
        assert!(seen.len() > 800, "裡面只走得到 {} 格", seen.len());
        let out = seen.keys().map(|p| *p - from).filter(|p| !(0..estate::SIZE).contains(&(p.x - estate::CORE.0)) || !(0..estate::SIZE).contains(&(p.z - estate::CORE.1))).count();
        assert_eq!(out, 0, "漏到籬笆外面");
    }
    thread_local! { pub static OWNED: std::cell::RefCell<Vec<Area>> = const { std::cell::RefCell::new(vec![]) }; pub static RAILED: std::cell::RefCell<Build> = const { std::cell::RefCell::new(Build::new()) }; }
    /// 蓋好的每一格都對得上設計圖；少一塊、放錯、轉歪都抓得到，修得回來。沒修好不蓋下一樣，修不動的三趟後才放過
    #[test]
    fn inspects_every_block() {
        let (_near, chunks) = meadow();
        let at = |p| chunks.get_block_state(p);
        let from = BlockPos::new(4, 70, 4);
        let site = Site { from, seed: 2, east: true, done: vec![Part::House, Part::Pen, Part::Upper, Part::Porch], flat: true, ..Default::default() };
        let plan = site.draft();
        for (&(x, y, z), w) in plan.iter() { if let Some(s) = estate::state(w) { chunks.set_block_state(from + BlockPos::new(x, y, z), s); } }
        let good = audit(at, &plan, from);
        assert!(good.lack.is_empty() && good.wrong.is_empty() && good.askew.is_empty() && good.chests.is_empty() && good.right > 500, "{}", good.told());
        // 每一種會歪的方塊，轉成每一個別的方向，都要抓得到
        let (mut n, mut kinds) = (0, HashSet::new());
        for (&(x, y, z), w) in plan.iter().filter(|(_, w)| strict(w)) {
            let (p, have) = (from + BlockPos::new(x, y, z), estate::state(w).unwrap());
            if !kinds.insert(w.clone()) { continue; }
            let k = BlockKind::from(have);
            for other in (0..=BlockState::MAX_ID).filter_map(|id| BlockState::try_from(id).ok()).filter(|&s| BlockKind::from(s) == k) {
                // 柵欄門南北算一樣
                let look = |s: BlockState, key: &str| s.to_trait().property_map().iter().find(|a| **a.0 == *key).map(|a| if kind(w).ends_with("_fence_gate") { matches!(a.1.to_string().as_str(), "north" | "south").to_string() } else { a.1.to_string() });
                let same = ["axis", "facing", "half", "type"].iter().filter(|key| prop(w, key).is_some()).all(|key| look(have, key) == look(other, key));
                chunks.set_block_state(p, other);
                assert_eq!(audit(at, &plan, from).askew, if same { vec![] } else { vec![p] }, "{w} 變成 {other:?}");
                n += 1;
            }
            chunks.set_block_state(p, have);
        }
        println!("{} 種方塊轉了 {n} 種樣子都抓得到", kinds.len());
        // 爬高墊的石頭忘了收，也算沒做完
        let junk = from + BlockPos::new(estate::CORE.0 + 20, 0, estate::CORE.1 + 38);
        assert!(!plan.contains_key(&{ let d = junk - from; (d.x, 0, d.z) }));
        for y in 0..4 { chunks.set_block_state(junk.up(y), BlockKind::Cobblestone.into()); }
        assert_eq!(queue(at, &plan, from).iter().filter(|a| a.2 == Need::Clear && a.1.x == junk.x && a.1.z == junk.z).count(), 4);
        // 拿掉一塊
        let (&(x, y, z), _) = plan.iter().find(|(_, w)| kind(w).ends_with("_planks")).unwrap();
        chunks.set_block_state(from + BlockPos::new(x, y, z), BlockState::AIR);
        assert_eq!(audit(at, &plan, from).lack, [from + BlockPos::new(x, y, z)]);
        let mut s = (0, 0, 0);
        assert!(!patient(&mut s, 4, 3, true) && !patient(&mut s, 4, 3, false) && !patient(&mut s, 4, 3, true) && !patient(&mut s, 4, 3, false) && patient(&mut s, 4, 3, true), "三趟都沒變少就先往下，同一趟看兩次只算一次");
        assert!(!patient(&mut s, 4, 2, true) && !patient(&mut s, 5, 2, true), "有變少、換了一樣就重新數");
        s = (0, 0, 0);
        assert!((0..9).all(|_| !patient(&mut s, 4, FEW as usize + 1, true)), "差很多就不往下蓋");
    }
    /// 真的發生過：開始拆以後就當成沒有籬笆，其實還站著，10 分鐘都走不出莊園。
    /// 拆的時候照樣算圍著：門還在就走門，拆出缺口就走缺口
    #[test]
    fn leaves_through_the_fence_while_razing() {
        let (_near, chunks) = meadow();
        let at = |p| chunks.get_block_state(p);
        let from = BlockPos::new(4, 70, 4);
        let site = |done: &[Part], old: &[Part]| Site { from, seed: 2, east: true, done: done.to_vec(), old: old.to_vec(), flat: true, ..Default::default() };
        assert!(site(&[Part::House, Part::Fence], &[]).fenced() && site(&[Part::House], &[Part::House, Part::Fence]).fenced(), "拆的時候籬笆還在");
        assert!(!site(&[Part::House], &[]).fenced() && !site(&[Part::House], &[Part::House]).fenced(), "拆完還沒重圍、從來沒圍過的不算");
        let t = Taste::new(2, true);
        let all = estate::rails(&t, |x, z| ground(at, from.x + x, from.z + z, from.y).map(|(a, b)| (a - from.y, b - from.y))).unwrap();
        for (&(x, y, z), w) in &all { chunks.set_block_state(from + BlockPos::new(x, y, z), estate::state(w).unwrap()); }
        assert_eq!(gaps(at, from), [], "籬笆整圈都在就沒有缺口");
        let me = from + BlockPos::new(estate::CORE.0 + 20, 0, estate::CORE.1 + 30);
        let fence = Fence::default();
        let out = |to: BlockPos, doors: &[BlockPos]| crate::go::route(at, &fence, doors, me, to, 0).is_some();
        let gates: Vec<BlockPos> = all.iter().filter(|(_, w)| kind(w) == "oak_fence_gate").map(|(&(x, y, z), _)| from + BlockPos::new(x, y, z)).collect();
        let south = *gates.iter().max_by_key(|p| p.z).unwrap();
        assert!(!out(south.south(1), &[]), "不會開門就困在裡面");
        assert!(out(south.south(1), &gates), "知道有門就走得出去");
        // 門和旁邊兩格拆掉了
        for p in all.keys().map(|&(x, y, z)| from + BlockPos::new(x, y, z)).filter(|p| p.z == south.z && (p.x - south.x).abs() <= 1) { chunks.set_block_state(p, BlockState::AIR); }
        let open = gaps(at, from);
        assert!(open.contains(&south) && open.len() <= 5, "{open:?}");
        assert!(out(south.south(1), &[]), "從缺口走得出去");
    }
    /// 有坡的莊園才值得拆；本來就平的、剛整平的都不用。沒準備好就不開始
    #[test]
    fn razes_only_rough_ground() {
        let site = |flat| Site { from: BlockPos::new(4, 70, 4), seed: 2, east: true, done: vec![Part::House, Part::Field, Part::Path], flat, ..Default::default() };
        let build = |chunks: &ChunkStorage, flat| for (&(x, y, z), w) in &site(flat).draft().plan { if let Some(s) = estate::state(w) { chunks.set_block_state(site(flat).from + BlockPos::new(x, y, z), s); } };
        let (_a, hills) = slopes();
        build(&hills, false);
        let (_b, plain) = meadow();
        build(&plain, false);
        let got = [&hills, &plain].map(|c| rough(|p| c.get_block_state(p), &site(false)));
        println!("要多動幾格：有坡 {}，平地 {}", got[0], got[1]);
        assert!(got[0] >= ROUGH * 5 && got[1] < ROUGH / 5, "{got:?}");
        assert_eq!(unready(true, 10, false, false), None);
        assert!([unready(false, 10, false, false), unready(true, 9, false, false), unready(true, 10, true, false), unready(true, 10, false, true)].iter().all(|w| w.is_some()));
    }
    /// 還沒決定要拆的舊莊園，設計圖照舊，不會先挖
    #[test]
    fn leaves_the_old_manor_alone() {
        let site = Site { from: BlockPos::new(4, 70, 4), seed: 2, east: true, done: vec![Part::House, Part::Path], ..Default::default() };
        let home = |c: &(i32, i32)| (0..estate::SIZE).contains(&(c.0 - estate::CORE.0)) && (0..estate::SIZE).contains(&(c.1 - estate::CORE.1));
        assert!(!site.draft().level.iter().any(home));
        assert_eq!(Site { flat: true, ..site }.draft().level.iter().filter(|c| home(c)).count(), (estate::SIZE * estate::SIZE) as usize);
    }
    /// 遠處被射也要停手；沒有怪物就不是被打
    #[test]
    fn shot_while_building() {
        assert!(beset(37.5, 33.4, true));
        assert!(!beset(37.5, 35.4, true) && !beset(37.5, 20., false));
    }
    /// 血 41／71 就去蓋角樓，後來不再發生
    #[test]
    fn heals_before_going_far() {
        assert!(faint(41., 71.) && faint(56., 71.) && !faint(57., 71.) && !faint(20., 20.));
    }
    /// 牆被拆了、被換成別的、地上被炸出洞，都看得出來；本來就還沒蓋的、修好的不算
    #[test]
    fn finds_what_was_broken() {
        let (_near, chunks) = meadow();
        let at = |p| chunks.get_block_state(p);
        let site = Site { from: BlockPos::new(4, 70, 4), seed: 2, east: true, done: vec![Part::House, Part::Lamps], flat: true, ..Default::default() };
        let (plan, from) = (site.draft(), site.from);
        for (&(x, y, z), w) in &Draft::from(estate::design(&Taste::new(2, true), &[Part::House])).plan { if let Some(s) = estate::state(w) { chunks.set_block_state(from + BlockPos::new(x, y, z), s); } }
        let last = undone(at, &plan, from);
        assert!(!last.is_empty(), "路燈還沒蓋");
        // 同一張圖的指紋一樣，多蓋一樣就不一樣
        assert_eq!(stamp(&plan), stamp(&site.draft()));
        assert_ne!(stamp(&plan), stamp(&Site { done: vec![Part::House], ..site }.draft()));
        let now = || undone(at, &plan, from);
        assert!(harmed(&now(), Some(&last), &Cells::new()).is_empty() && harmed(&now(), None, &Cells::new()).is_empty());
        let wall: Vec<BlockPos> = plan.iter().filter(|(k, w)| k.1 == 3 && kind(w) == "oak_planks").map(|(k, _)| from + BlockPos::new(k.0, k.1, k.2)).take(2).collect();
        let hole = from + BlockPos::new(estate::CORE.0 + 3, -1, estate::CORE.1 + 3);
        chunks.set_block_state(wall[0], BlockState::AIR);
        chunks.set_block_state(wall[1], BlockKind::OakFence.into());
        chunks.set_block_state(hole, BlockState::AIR);
        let bad = harmed(&now(), Some(&last), &Cells::new());
        assert_eq!(bad, Cells::from([wall[0], wall[1], hole]));
        chunks.set_block_state(wall[0], BlockKind::OakPlanks.into());
        // 回家記過一次以後，還沒修好的不能忘掉
        assert_eq!(harmed(&now(), Some(&now()), &bad), Cells::from([wall[1], hole]));
    }
}
