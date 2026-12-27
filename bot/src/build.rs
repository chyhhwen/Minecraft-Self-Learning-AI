//! 照設計圖蓋東西：算出站在哪裡、要墊多高、點哪一面，一塊一塊放。墊腳的鵝卵石用完就拆掉。
//! 種的東西和水不歸這裡管，田用 farm.rs 的方法種。
use crate::act::{self, Try};
use crate::estate::{self, Build, Life, Part, Taste};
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
/// 樓上的地板。先鋪好的話，就沒辦法從屋裡墊上去封屋頂了，所以最後才鋪
fn inner(plan: &Plan, (x, y, z): (i32, i32, i32)) -> bool {
    let hollow = |y| plan.get(&(x, y, z)).is_some_and(|w| ["air", "torch"].contains(&kind(w)));
    y > 0 && hollow(y - 1) && hollow(y + 1) && plan.get(&(x, y, z)).is_some_and(|w| kind(w).ends_with("_planks"))
}
/// 還差哪些：要清掉的和要放的，照順序。先拆，再從下往上放；屋頂從西往東一排一排封，才有地方站；
/// 門最後裝，不然自己進不去。只給同一個階段的，前面的沒做完不能先做後面的
#[cfg(test)]
fn todo(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, plan: &Plan, from: BlockPos) -> Vec<(BlockPos, Need)> { stage(queue(at, plan, from)) }
fn stage(all: Vec<(i32, BlockPos, Need)>) -> Vec<(BlockPos, Need)> {
    let Some(first) = all.first().map(|a| a.0) else { return vec![] };
    all.into_iter().take_while(|a| if first < -1 { a.0 < -1 } else if first == -1 { a.0 == -1 } else { a.0 <= first + 1 }).map(|a| (a.1, a.2)).collect()
}
/// 別人放的，不拆：裝東西的箱子、設計圖上沒有的材料、拆不掉的方塊。屋裡空的地方多出來的擋路，要清掉
fn foreign(have: BlockState, want: &str, ours: &HashSet<&str>) -> bool {
    let k = BlockKind::from(have).to_str().trim_start_matches("minecraft:");
    if have.is_air() || k == kind(want) { return false; }
    act::solid(have) || ["chest", "barrel", "shulker_box", "hopper"].iter().any(|w| k.ends_with(w)) || kind(want) != "air" && see::made(have) && !ours.contains(k)
}
/// 自己會用到的材料。田是自己種的，蓋到上面的時候可以收掉
fn ours(plan: &Plan) -> HashSet<&str> { plan.values().map(|w| kind(w)).chain(["farmland", "wheat"]).collect() }
fn queue(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, plan: &Plan, from: BlockPos) -> Vec<(i32, BlockPos, Need)> {
    let ours = ours(plan);
    let mut all: Vec<(i32, BlockPos, Need)> = plan.iter().filter(|(_, w)| !skip(w) || kind(w) == "wheat").filter_map(|(&(x, y, z), want)| {
        let p = from + BlockPos::new(x, y, z);
        let have = at(p)?;
        // 要種東西的地方只要清空，種是 farm.rs 的事
        if kind(want) == "wheat" { return (see::solid(have).is_some() && !foreign(have, want, &ours)).then_some((-1000 - y, p, Need::Clear)); }
        if fits(have, want) || want == "air" && have.is_air() { return None; }
        if foreign(have, want, &ours) { return None; }
        // 上面有牆或土坡壓著的，看不到也碰不到，原本的土留著就好。真的發生過：石頭路埋在坡下的 37 塊一直算沒蓋好，就不蓋下一樣了
        if y == -1 && !kind(want).starts_with("oak_fence") && at(p.up(1)).is_some_and(|s| s.is_collision_shape_full()) { return None; }
        let need = if have.is_air() || crate::go::wet(have) { Need::Put } else { Need::Clear };
        // 要清的從上往下，要放的從下往上
        let rank = if want == "air" { -1000 - y } else if gateway(want) { 1000 } else if roof(want, y) { 500 + x } else if inner(plan, (x, y, z)) { 700 + y } else if kind(want) == "torch" { 850 + y } else if kind(want) == "ladder" { 900 + y } else { y };
        Some((rank, p, need))
    }).collect();
    // 籬笆的位置在矮樹葉底下的話，旁邊的樹葉會擋住視線，先清掉。真的發生過：樹底下留了 5 格寬的洞，還以為蓋好了
    let leafy: HashSet<BlockPos> = all.iter().filter(|(_, p, _)| kind(wanted(plan, from, *p)).starts_with("oak_fence"))
        .flat_map(|&(_, p, _)| (-1..=1).flat_map(move |x| (-1..=1).flat_map(move |z| (0..=1).map(move |y| p + BlockPos::new(x, y, z)))))
        .filter(|&p| { let c = p - from; !plan.contains_key(&(c.x, c.y, c.z)) && at(p).is_some_and(|s| BlockKind::from(s).to_str().ends_with("_leaves")) }).collect();
    all.extend(leafy.into_iter().map(|p| (-1000 - (p.y - from.y), p, Need::Clear)));
    all.extend(trees(at, plan, from));
    // 自己以前隨手放的工作台，壓在設計圖上的也收掉
    let spots: HashSet<(i32, i32)> = plan.keys().map(|&(x, _, z)| (x, z)).collect();
    all.extend(spots.into_iter().flat_map(|(x, z)| (0..3).map(move |y| (x, y, z))).filter(|c| !plan.contains_key(c)).map(|(x, y, z)| from + BlockPos::new(x, y, z))
        .filter(|&p| at(p).is_some_and(|s| BlockKind::from(s) == BlockKind::CraftingTable)).map(|p| (-1500, p, Need::Clear)));
    all.sort_by_key(|a| (a.0, a.1.y, a.1.x, a.1.z));
    all
}

/// 設計圖上那一格要是什麼。圖外面會列進來的只有要砍的樹，所以是空的
fn wanted(plan: &Plan, from: BlockPos, p: BlockPos) -> &str { let d = p - from; plan.get(&(d.x, d.y, d.z)).map_or("air", |w| w.as_str()) }
/// 貼著高的建築的樹：會擋住視線，也沒有地方可以墊。先砍樹幹再清葉子
fn trees(at: impl Fn(BlockPos) -> Option<BlockState>, plan: &Plan, from: BlockPos) -> Vec<(i32, BlockPos, Need)> {
    let near: HashSet<(i32, i32)> = plan.iter().filter(|((_, y, _), w)| *y >= 3 && *w != "air").flat_map(|(&(x, _, z), _)| (-3..=3).flat_map(move |a| (-3..=3).map(move |c| (x + a, z + c)))).collect();
    // 長在田裡的樹也砍掉。樹葉會自己消失，只清會撞到頭的
    let field: HashSet<(i32, i32)> = plan.iter().filter(|(_, w)| ["wheat", "water"].contains(&kind(w))).flat_map(|(&(x, _, z), _)| (-1..=1).flat_map(move |a| (-1..=1).map(move |c| (x + a, z + c)))).filter(|c| !near.contains(c)).collect();
    let all = near.into_iter().map(|c| (c, 14)).chain(field.into_iter().map(|c| (c, 2))).flat_map(|((x, z), low)| (0..14).map(move |y| ((x, y, z), low))).filter(|(c, _)| plan.get(c).is_none_or(|w| kind(w) == "wheat"));
    all.filter_map(|((x, y, z), low)| {
        let p = from + BlockPos::new(x, y, z);
        let k = BlockKind::from(at(p)?).to_str();
        if y >= low && !k.ends_with("_log") { return None; }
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
fn nearest(plan: &Plan, from: BlockPos, me: BlockPos, left: &mut [(BlockPos, Need)]) {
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

/// 下一次站哪裡最划算：先挑最前面做得到的那件事，再從站得到的地方選一次能做最多件的
fn next(chunks: &ChunkStorage, plan: &Plan, from: BlockPos, me: BlockPos, left: &[(BlockPos, Need)], reach: f64, bad: &HashSet<(Perch, BlockPos)>) -> Option<Perch> {
    let at = |p| chunks.get_block_state(p);
    let want = |p: BlockPos| wanted(plan, from, p);
    let (lo, hi) = left.iter().fold((left.first()?.0, left.first()?.0), |(a, b), (p, _)| (BlockPos::new(a.x.min(p.x), a.y.min(p.y), a.z.min(p.z)), BlockPos::new(b.x.max(p.x), b.y.max(p.y), b.z.max(p.z))));
    let near = |p: BlockPos| (lo.x.min(me.x) - 8..=hi.x.max(me.x) + 8).contains(&p.x) && (lo.z.min(me.z) - 8..=hi.z.max(me.z) + 8).contains(&p.z) && (lo.y.min(me.y) - 6..=hi.y.max(me.y) + 6).contains(&p.y);
    let walk = flood(at, me, near);
    let mut columns: HashMap<(i32, i32), Vec<(BlockPos, i32)>> = HashMap::new();
    // 只從地面開始墊。站到樹上或屋頂上的話，會下不來
    for (&p, &n) in walk.iter().filter(|(p, _)| p.y <= from.y + 2 || at(p.down(1)).is_some_and(earth)) { columns.entry((p.x, p.z)).or_default().push((p, n)); }
    let empty = |p| at(p).is_some_and(|s| see::solid(s).is_none());
    for &(target, need) in left {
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
        if let Some(best) = good.into_iter().map(|(c, p)| (gain(p) / (c as f32 + 15.), p)).max_by(|a, b| a.0.total_cmp(&b.0)) { return Some(best.1); }
    }
    None
}

/// 站在 perch 現在可以做的下一件。墊腳的方塊不算要清的，不然會一直墊高又挖掉
fn job(chunks: &ChunkStorage, plan: &Plan, from: BlockPos, perch: Perch, reach: f64, ok: impl Fn(BlockPos, Need, &str) -> bool) -> Option<(BlockPos, Need, BlockPos, Vec3)> {
    let want = |p: BlockPos| wanted(plan, from, p);
    let all = queue(|p| chunks.get_block_state(p), plan, from).into_iter().filter(|&(_, p, need)| !perch.fills(p) && ok(p, need, want(p))).collect();
    stage(all).into_iter().find_map(|(p, need)| can(chunks, perch, reach, p, need, want(p)).map(|(wall, point)| (p, need, wall, point)))
}

/// 差幾個什麼東西
pub fn short(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, plan: &Build, from: BlockPos) -> BTreeMap<String, i32> {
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
    fn save(&self) -> std::io::Result<()> { std::fs::write(SITE, format!("{} {} {} {} {} {}\n", self.from.x, self.from.y, self.from.z, self.seed, self.east as i32, self.done.iter().map(|p| p.name()).collect::<Vec<_>>().join(" "))) }
    /// 田的底土算泥土，翻土是 farm.rs 的事。籬笆照量好的地形圍，設計圖上那個是平的
    fn plan(&self) -> Build {
        let rails = if self.done.contains(&Part::Fence) { rails() } else { Build::new() };
        let done: Vec<Part> = self.done.iter().copied().filter(|p| rails.is_empty() || *p != Part::Fence).collect();
        let mut b = estate::design(&Taste::new(self.seed, self.east), &done);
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
    let me = see::block_at(bot.position()?);
    let mut all = posterns();
    if !enclosed(me) || all.is_empty() { return Ok(()); }
    all.sort_by_key(|p| (*p - me).length_squared());
    let mut why = Err("沒有門".into());
    for gate in all.into_iter().take(4) { why = reach(bot, fence, sides(gate).1).await; if why.is_ok() { break; } }
    why
}
/// 大田中間那格水的位置，決定要開田了才有
pub fn field() -> Option<BlockPos> {
    let site = Site::load().filter(|s| s.done.contains(&Part::Field))?;
    let (x, y, z) = estate::design(&Taste::new(site.seed, site.east), &[Part::Field]).into_iter().find(|(_, w)| kind(w) == "water")?.0;
    Some(site.from + BlockPos::new(x, y, z))
}
fn item(want: &str) -> Option<ItemKind> { kind(want).parse().ok() }
fn have(bot: &Client, k: ItemKind) -> azalea::Result<i32> { act::count(bot, &vec![k].into()) }

/// 新家的分類箱，還沒放好的是 None。離新家太遠，或一個都還沒有，就是沒有
pub fn boxes(bot: &Client) -> Try<Option<Vec<Option<BlockPos>>>> {
    let Some(site) = Site::load() else { return Ok(None) };
    let all: Vec<BlockPos> = estate::boxes(&Taste::new(site.seed, site.east)).into_iter().map(|(x, y, z)| site.from + BlockPos::new(x + estate::CORE.0, y, z + estate::CORE.1)).collect();
    let d = see::block_at(bot.position()?) - all[0];
    if d.x.abs().max(d.z.abs()) > 16 { return Ok(None); }
    let mut found = vec![];
    for p in all { let s = act::block(bot, p)?; let k = BlockKind::from(s); found.push((k == BlockKind::Chest || k == BlockKind::Barrel).then_some(p)); }
    Ok(found.iter().any(|p| p.is_some()).then_some(found))
}
/// 蓋到一半還缺的方塊名字，這些不能收進箱子
pub fn missing(bot: &Client) -> HashSet<String> {
    Site::load().map(|site| short(|p| bot.world().ok()?.read().get_block_state(p), &site.plan(), site.from).into_keys().collect()).unwrap_or_default()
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
/// 畫好的領地：西北角底下和東南角上面的 x y z
const CLAIM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/claim.txt");
/// 自己會蓋的。附魔區要黑曜石和書櫃，還不行
const AUTO: [Part; 8] = [Part::Path, Part::Pen, Part::Lamps, Part::Chimney, Part::Garden, Part::Portal, Part::Field, Part::Fence];
/// 平常拿不到或還不會做的，缺了也算蓋好，有了再補
fn rare(k: &str) -> bool { ["_leaves", "hay_block", "glass"].iter().any(|w| k.contains(w)) || ["poppy", "dandelion", "cornflower", "pink_tulip", "azure_bluet", "oxeye_daisy", "allium", "peony", "rose_bush", "lilac"].contains(&k) }
/// 差這麼多塊以內就可以蓋下一樣
const FEW: i32 = 8;
/// 加上 p 以後會動到的方塊，全部都在領地裡嗎
fn within(site: &Site, p: Part, claim: [i32; 6]) -> bool {
    let (t, old) = (Taste::new(site.seed, site.east), site.plan());
    let new = estate::design(&t, &site.done.iter().copied().chain([p]).collect::<Vec<_>>());
    new.iter().filter(|(k, v)| old.get(k) != Some(v)).all(|(&(x, y, z), _)| { let q = site.from + BlockPos::new(x, y, z); (claim[0]..=claim[3]).contains(&q.x) && (claim[1]..=claim[4]).contains(&q.y) && (claim[2]..=claim[5]).contains(&q.z) })
}
/// 自己的領地
pub struct Land {
    claim: [i32; 6],
    /// 自己蓋的東西，不算別人家
    pub mine: HashSet<BlockPos>,
    /// 蓋了東西或以後要蓋的地方，連旁邊一格，不拿來種田
    taken: HashSet<(i32, i32)>,
}
impl Land {
    fn new(site: &Site, claim: [i32; 6]) -> Land {
        let put = |b: Build| b.into_keys().map(|(x, y, z)| site.from + BlockPos::new(x, y, z)).collect::<Vec<_>>();
        let all = estate::design(&Taste::new(site.seed, site.east), &site.done.iter().copied().chain(AUTO).collect::<Vec<_>>());
        let taken = put(all).into_iter().flat_map(|p| (-1..=1).flat_map(move |a| (-1..=1).map(move |b| (p.x + a, p.z + b)))).collect();
        Land { claim, mine: put(site.plan()).into_iter().collect(), taken }
    }
    #[cfg(test)]
    pub fn plain(claim: [i32; 6]) -> Land { Land { claim, mine: HashSet::new(), taken: HashSet::new() } }
    /// 在領地裡，也沒有要蓋東西
    pub fn free(&self, p: BlockPos) -> bool {
        let c = self.claim;
        (c[0]..=c[3]).contains(&p.x) && (c[1] + 1..=c[4]).contains(&p.y) && (c[2]..=c[5]).contains(&p.z) && !self.taken.contains(&(p.x, p.z))
    }
    /// 在領地裡
    pub fn holds(&self, p: BlockPos) -> bool { let c = self.claim; (c[0]..=c[3]).contains(&p.x) && (c[1]..=c[4]).contains(&p.y) && (c[2]..=c[5]).contains(&p.z) }
    /// 領地裡，或離得太近：放在這裡的工作台和熔爐，離自己的籬笆不到 5 格，會被當成別人的不敢用。手再伸長一格
    pub fn close(&self, p: BlockPos) -> bool {
        let (c, r) = (self.claim, see::HOME + 2);
        (c[0] - r..=c[3] + r).contains(&p.x) && (c[2] - r..=c[5] + r).contains(&p.z)
    }
    /// 每隔 step 格挑一個點，y 是大門外面的高度，用來把整塊領地看一遍
    pub fn spots(&self, step: i32) -> Vec<BlockPos> {
        let (c, y) = (self.claim, if self.mine.is_empty() { None } else { door() }.map_or((self.claim[1] + self.claim[4]) / 2, |d| d.y - 1));
        let along = |a: i32, b: i32| (0..=(b - a) / step).map(move |n| (a + step / 2 + n * step).min(b));
        along(c[0], c[3]).flat_map(|x| along(c[2], c[5]).map(move |z| BlockPos::new(x, y, z))).collect()
    }
    pub fn far(&self, p: BlockPos) -> i32 { (p.x - (self.claim[0] + self.claim[3]) / 2).abs().max((p.z - (self.claim[2] + self.claim[5]) / 2).abs()) }
}
fn claim() -> Option<[i32; 6]> {
    let n: Vec<i32> = std::fs::read_to_string(CLAIM).ok()?.split_whitespace().filter_map(|n| n.parse().ok()).collect();
    n.try_into().ok()
}
pub fn land() -> Option<Land> { Some(Land::new(&Site::load()?, claim()?)) }
fn gone(bot: &Client, site: &Site) -> azalea::Result<BTreeMap<String, i32>> {
    let world = bot.world()?;
    let world = world.read();
    Ok(short(|p| world.get_block_state(p), &site.plan(), site.from))
}
/// 自己會蓋的還沒全部蓋完
pub fn more() -> bool {
    let left = std::fs::read_to_string(LEFT).ok().and_then(|s| s.trim().parse::<i32>().ok()).unwrap_or(0);
    left > FEW || Site::load().is_some_and(|s| AUTO.iter().any(|p| !s.done.contains(p)))
}
/// 上一樣蓋好了的話，挑下一樣記下來。回傳名字和為什麼
pub fn plan_next(bot: &Client) -> Try<Option<(&'static str, &'static str)>> {
    let Some(mut site) = Site::load() else { return Ok(None) };
    // 只差幾塊鋪不到的也算蓋好，以後每次回家還是會再試
    if gone(bot, &site)?.iter().filter(|(k, _)| !rare(k)).map(|(_, n)| n).sum::<i32>() > FEW { return Ok(None); }
    let Some(claim) = claim() else { return Err("不知道領地多大，不加蓋".into()) };
    let life = Life { food: act::count(bot, &act::food())?, gems: have(bot, ItemKind::Diamond)?, died: false };
    // 黑曜石夠做一整個門才開始蓋
    let rock = have(bot, ItemKind::Obsidian)? + crate::boxes::holds("obsidian") >= crate::nether::FRAME;
    let Some((p, why)) = estate::wish_from(&Taste::new(site.seed, site.east), &site.done, life, |p| AUTO.contains(&p) && within(&site, p, claim) && (p != Part::Portal || rock)) else { return Ok(None) };
    if p == Part::Fence && !fence_off(bot, &site)? { return Ok(None); } // 四周還沒全部看到，下次回家再說
    site.done.push(p);
    site.save()?;
    remember(bot)?;
    Ok(Some((p.name(), why)))
}
/// 扣掉身上有的，還缺什麼材料。平常拿不到的不算
pub fn lacking(bot: &Client) -> Try<BTreeMap<String, i32>> {
    let Some(site) = Site::load() else { return Ok(BTreeMap::new()) };
    let mut all = BTreeMap::new();
    for (k, n) in gone(bot, &site)? {
        let left = n - item(&k).map_or(Ok(0), |i| have(bot, i))?;
        if left > 0 && (!rare(&k) || crate::boxes::holds(&k) > 0) { all.insert(k, left); }
    }
    Ok(all)
}
/// 這種材料總共還要放幾個，不管身上有沒有
pub fn needing(bot: &Client, k: &str) -> Try<i32> { let Some(site) = Site::load() else { return Ok(0) }; Ok(gone(bot, &site)?.get(k).copied().unwrap_or(0)) }
/// 這一場試過做不到的，和試了幾趟。門的兩邊都站不到，或一趟試了 4 次還是不行才算；缺材料的不算
static GIVEN: Mutex<BTreeMap<(i32, i32, i32), u32>> = Mutex::new(BTreeMap::new());
/// 兩趟都做不到就先不再試。真的發生過：同樣四塊每次回家都試，一次白花半分鐘
fn given(p: BlockPos) -> bool { GIVEN.lock().unwrap().get(&(p.x, p.y, p.z)).is_some_and(|&n| n >= 2) }
fn give_up(all: HashSet<BlockPos>) { let mut g = GIVEN.lock().unwrap(); for p in all { *g.entry((p.x, p.y, p.z)).or_insert(0) += 1; } }
/// 有沒有現在就能做的：要清掉的，或身上有材料可以放的
pub fn ready(bot: &Client) -> Try<bool> {
    let Some(site) = Site::load() else { return Ok(false) };
    let plan = site.plan();
    let all = { let world = bot.world()?; let world = world.read(); queue(|p| world.get_block_state(p), &plan, site.from) };
    for (_, p, need) in all.into_iter().filter(|a| !given(a.1)) {
        if need == Need::Clear || item(wanted(&plan, site.from, p)).is_some_and(|i| have(bot, i).is_ok_and(|n| n > 0)) { return Ok(true); }
    }
    Ok(false)
}
/// 記下現在還差幾件，下次回家少得更多就是被弄壞了
pub fn remember(bot: &Client) -> Try { let Some(site) = Site::load() else { return Ok(()) }; let n: i32 = gone(bot, &site)?.values().sum(); Ok(std::fs::write(LEFT, format!("{n}\n"))?) }
/// 房子跟上次離開時一樣嗎，有變就講出來
pub async fn inspect(bot: &Client) -> Try {
    let Some(site) = Site::load() else { return Ok(()) };
    let last = std::fs::read_to_string(LEFT).ok().and_then(|s| s.trim().parse::<i32>().ok());
    let count = || Try::Ok(gone(bot, &site)?.values().sum::<i32>());
    let mut now = count()?;
    // 可能只是還沒收到，等 3 秒再看一次才算數
    if last.is_some_and(|l| now > l) { bot.wait_ticks(60).await; now = count()?; }
    let (taller, changed) = {
        let (plan, world) = (site.plan(), bot.world()?);
        let world = world.read();
        looks(|p| world.get_block_state(p), &plan, &Taste::new(site.seed, site.east), site.from)
    };
    crate::manor::react(bot, last.map_or(0, |l| (now - l).max(0)) as usize, taller, changed);
    remember(bot)
}
/// 主屋上面多蓋了幾格高，和有幾塊是別人放的。長出來的樹不算，煙囪在屋子外面也不算
fn looks(at: impl Fn(BlockPos) -> Option<BlockState>, plan: &Plan, t: &Taste, from: BlockPos) -> (i32, usize) {
    let mut roof: HashMap<(i32, i32), i32> = HashMap::new();
    for (&(x, y, z), w) in plan { if w != "air" && estate::indoors(t, (x, 0, z)) { let top = roof.entry((x, z)).or_insert(y); *top = y.max(*top); } }
    let there = |x: i32, y: i32, z: i32| at(from + BlockPos::new(x, y, z)).is_some_and(|s| !s.is_air() && !s.is_collision_shape_empty() && !BlockKind::from(s).to_str().ends_with("_log") && !BlockKind::from(s).to_str().ends_with("_leaves"));
    let taller = roof.iter().map(|(&(x, z), &y)| (1..=40).take_while(|&n| there(x, y + n, z)).count()).max().unwrap_or(0) as i32;
    let ours = ours(plan);
    (taller, plan.iter().filter(|(_, w)| !skip(w)).filter(|(k, w)| at(from + BlockPos::new(k.0, k.1, k.2)).is_some_and(|s| foreign(s, w, &ours))).count())
}

/// 接下來想加什麼，記下來，印出還缺什麼材料
pub fn choose(bot: &Client) -> Try {
    if let Some((what, why)) = plan_next(bot)? { println!("  想加：{what}。{why}"); }
    let site = Site::load().ok_or("還沒選地")?;
    let need = short(|p| bot.world().ok()?.read().get_block_state(p), &site.plan(), site.from);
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
/// 往下挖一條直井，每層把四面的石頭也挖下來，夠了再墊土上來。旁邊有水或岩漿就不碰
pub async fn quarry(bot: &Client, want: i32) -> Try {
    let top = see::block_at(bot.position()?);
    let wet = |p: BlockPos| act::block(bot, p).map(|s| BlockKind::from(s).to_str().ends_with("water") || BlockKind::from(s).to_str().ends_with("lava"));
    let safe = |p: BlockPos| -> azalea::Result<bool> { for (x, y, z) in [(0, 0, 0), (1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, 1, 0), (0, -1, 0)] { if wet(p + BlockPos::new(x, y, z))? { return Ok(false); } } Ok(true) };
    let stone = |s| matches!(BlockKind::from(s), BlockKind::Stone | BlockKind::Cobblestone);
    let mut why = String::new();
    while have(bot, ItemKind::Cobblestone)? < want {
        let me = see::block_at(bot.position()?);
        if top.y - me.y >= 40 { why = "挖太深了".into(); break; }
        crate::home::guard(bot).await?;
        if !safe(me.down(1))? || !safe(me.down(2))? { why = "下面有水或岩漿".into(); break; }
        act::down(bot).await?;
        let me = see::block_at(bot.position()?);
        for (x, z) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let p = me + BlockPos::new(x, 0, z);
            if stone(act::block(bot, p)?) && stone(act::block(bot, p.up(1))?) == stone(act::block(bot, p)?) && safe(p)? && let Err(e) = act::break_block(bot, p).await { println!("        {e}"); }
        }
        bot.wait_ticks(6).await;
    }
    let deep = top.y - see::block_at(bot.position()?).y;
    println!("  挖了 {deep} 格深，鵝卵石 {} 個{}", have(bot, ItemKind::Cobblestone)?, if why.is_empty() { String::new() } else { format!("，{why}") });
    for _ in 0..deep * 2 { if see::block_at(bot.position()?).y >= top.y { break; } act::up(bot).await?; }
    if have(bot, ItemKind::Cobblestone)? < want { return Err("沒挖夠".into()); }
    Ok(())
}

/// 走到定點最多差 0.11 格，所以算的時候手短一點。真的發生過：剛好搆不到，同一片樹葉每次回家都試 4 次
const SLACK: f64 = 0.15;
/// 照圖蓋，最多蓋 secs 秒。回傳還剩幾件事
pub async fn work(bot: &Client, secs: u64) -> Try<usize> {
    let site = Site::load().ok_or("還沒選地")?;
    let plan = site.plan();
    let from = site.from;
    let fence = Fence { lit: crate::light::load(), farms: crate::farm::load(), ..Default::default() };
    let begin = std::time::Instant::now();
    let want = |p: BlockPos| wanted(&plan, from, p).to_string();
    let (mut bad, mut fails): (HashSet<(Perch, BlockPos)>, HashMap<BlockPos, i32>) = Default::default();
    let (mut did, mut open, mut sides) = (0, false, 0);
    // 現在放不到、先跳過的。有進展以後再回頭試
    let (mut later, mut since): (HashSet<BlockPos>, i32) = (HashSet::new(), 0);
    loop {
        crate::home::guard(bot).await?;
        let me = see::block_at(bot.position()?);
        let reach = bot.attributes()?.block_interaction_range.calculate() - SLACK;
        // 沒有材料的先跳過，試了好幾次都不行的也跳過
        let own: HashSet<String> = { let mut all = HashSet::new(); for w in plan.values() { let k = kind(w).to_string(); if !all.contains(&k) && let Some(i) = item(w) && have(bot, i)? > 0 { all.insert(k); } } all };
        let (total, perch) = {
            let world = bot.world()?;
            let world = world.read();
            let at = |p: BlockPos| world.get_block_state(p);
            let all = queue(at, &plan, from);
            let mut left = stage(all.iter().filter(|(_, p, need)| !later.contains(p) && !given(*p) && fails.get(p).is_none_or(|&n| n < 4) && (*need == Need::Clear || own.contains(kind(&want(*p))))).copied().collect());
            nearest(&plan, from, me, &mut left);
            (all.len(), if left.is_empty() { Err(left) } else { match next(&world.chunks, &plan, from, me, &left, reach, &bad) { Some(p) => Ok((p, left)), None => Err(left) } })
        };
        if begin.elapsed().as_secs() >= secs { println!("        時間到，做了 {did} 件，還剩 {total} 件"); return Ok(total); }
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
            if !later.is_empty() && did > since { since = did; later.clear(); bad.clear(); continue; }
            // 剩的在門的另一邊，就走過去。兩邊都試過才算了
            if !later.is_empty() && sides < 2 && let Some(door) = door() && BlockKind::from(act::block(bot, door)?) == BlockKind::OakDoor {
                sides += 1;
                cross(bot, if indoors(me) { door.south(2) } else { door.north(2) }).await?;
                later.clear();
                bad.clear();
                continue;
            }
            // 大門還沒裝的時候，門擋住就先拆
            let shut = { let world = bot.world()?; let world = world.read(); doors(|p| world.get_block_state(p), &plan, from) };
            let walk = match door() { Some(d) => BlockKind::from(act::block(bot, d)?) == BlockKind::OakDoor, None => false };
            if !walk && !later.is_empty() && !open && !shut.is_empty() { open = true; later.clear(); for p in shut { if let Err(e) = act::break_block(bot, p).await { println!("        門拆不下來：{e}"); } } continue; }
            give_up(later.iter().copied().chain(fails.iter().filter(|f| *f.1 >= 4).map(|f| *f.0)).collect());
            println!("        能做的都做了，做了 {did} 件，還剩 {total} 件");
            for (p, need) in queue(|p| bot.world().ok()?.read().get_block_state(p), &plan, from).into_iter().take(8).map(|a| (a.1, a.2)) { println!("          還沒做：{need:?} {} {} {} {}，試了 {} 次", p.x, p.y, p.z, want(p), fails.get(&p).unwrap_or(&0)); }
            return Ok(total);
        } };
        let before = did;
        let went = async {
            crate::home::stand(bot, &fence, perch.base).await?;
            for _ in 0..perch.high { act::up(bot).await?; }
            Try::Ok(())
        }.await;
        if let Err(e) = &went { println!("        站不到 {:?}：{e}", perch.feet()); }
        // 站在同一個地方，做得到的一直做
        while went.is_ok() && see::block_at(bot.position()?) == perch.feet() {
            if act::close(bot)?.is_some() { break; }
            let own: HashSet<String> = own.iter().filter(|k| item(k).is_some_and(|i| have(bot, i).is_ok_and(|n| n > 0))).cloned().collect();
            let job = job(&bot.world()?.read().chunks, &plan, from, perch, reach, |p, need, w| !later.contains(&p) && !given(p) && !bad.contains(&(perch, p)) && fails.get(&p).is_none_or(|&n| n < 4) && (need == Need::Clear || own.contains(kind(w))));
            let Some((p, need, wall, point)) = job else { break };
            let what = want(p);
            if need == Need::Clear { if let Err(e) = act::break_block(bot, p).await { println!("        拆不掉 {p:?}：{e}"); *fails.entry(p).or_insert(0) += 1; bad.insert((perch, p)); } else { did += 1; } continue; }
            bot.hold(item(&what).ok_or("沒有這種東西")?)?;
            act::face(bot, point).await?;
            bot.block_interact(wall);
            let mut ok = false;
            for _ in 0..12 { bot.wait_ticks(1).await; if fits(act::block(bot, p)?, &what) { ok = true; break; } }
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
    /// 在模擬裡把設計圖蓋完。回傳做了幾件事、墊了幾格、剩下做不到的
    fn erect(chunks: &ChunkStorage, plan: &Plan, from: BlockPos, me: &mut BlockPos) -> (i32, i32, Vec<(BlockPos, Need)>) {
        let (mut did, mut climbed) = (0, 0);
        let bad = HashSet::new();
        for _ in 0..5000 {
            let left = todo(|p| chunks.get_block_state(p), plan, from);
            let Some(perch) = next(chunks, plan, from, *me, &left, 4.5 - SLACK, &bad) else {
                let shut = doors(|p| chunks.get_block_state(p), plan, from);
                if left.is_empty() || shut.is_empty() { return (did, climbed, left); }
                for p in shut { let tall = chunks.get_block_state(p).is_some_and(|s| BlockKind::from(s).to_str().ends_with("_door")); chunks.set_block_state(p, BlockKind::Air.into()); if tall { chunks.set_block_state(p.up(1), BlockKind::Air.into()); } }
                continue;
            };
            *me = perch.base;
            climbed += perch.high;
            // 墊腳的方塊真的放上去，才知道會不會擋到或被當成要清的
            for n in 0..perch.high { chunks.set_block_state(perch.base.up(n), BlockKind::Dirt.into()); }
            let mut any = false;
            // 站在同一個地方，做得到的一直做
            loop {
                let Some((p, need, ..)) = job(chunks, plan, from, perch, 4.5 - SLACK, |_, _, _| true) else { break };
                let want = wanted(plan, from, p);
                chunks.set_block_state(p, if need == Need::Clear { BlockKind::Air.into() } else { estate::state(want).unwrap() });
                // 底下的土挖掉，上面的草和落葉會跟著掉
                if need == Need::Clear && chunks.get_block_state(p.up(1)).is_some_and(|s| ["leaf_litter", "short_grass", "tall_grass", "wheat", "cornflower", "dandelion", "poppy"].contains(&BlockKind::from(s).to_str().trim_start_matches("minecraft:"))) { chunks.set_block_state(p.up(1), BlockKind::Air.into()); }
                if need == Need::Put && kind(want).ends_with("_door") { chunks.set_block_state(p.up(1), estate::state(&want.replace("half=lower", "half=upper")).unwrap()); }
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
        let land = Land { claim: [-314, 57, -55, -274, 75, -15], mine: HashSet::new(), taken: HashSet::new() };
        // 第 11 場在籬笆外放了又不敢用的地方
        for (x, z) in [(-273, -36), (-271, -37), (-297, -13), (-313, -9), (-318, -40), (-294, -30)] { assert!(land.close(BlockPos::new(x, 64, z)), "{x} {z}"); }
        // 這兩個地方放了用得到
        for (x, z) in [(-307, -68), (-325, -51)] { assert!(!land.close(BlockPos::new(x, 64, z)), "{x} {z}"); }
    }
    #[test]
    fn stays_in_the_claim() {
        let site = Site { from: BlockPos::new(-342, 64, -80), seed: 2, east: true, done: vec![Part::House, Part::Path, Part::Pen, Part::Chimney] };
        let claim = [-314, 57, -55, -274, 75, -15];
        assert!(AUTO.iter().all(|&p| within(&site, p, claim)));
        assert!(!within(&site, Part::Upper, claim) && !within(&site, Part::Avenue, claim));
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
        let plan = site.plan();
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
    /// 田只開在領地裡沒有要蓋東西的地方
    #[test]
    fn knows_free_land() {
        let site = Site { from: BlockPos::new(-342, 64, -80), seed: 2, east: true, done: vec![Part::House, Part::Pen] };
        let land = Land::new(&site, [-314, 57, -55, -274, 75, -15]);
        assert!(land.free(BlockPos::new(-279, 63, -40)), "水邊");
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
        let plan = estate::design(&t, &[Part::House]);
        for (&(x, y, z), w) in &plan { if let Some(s) = estate::state(w) { chunks.set_block_state(from + BlockPos::new(x, y, z), s); } }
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
        let plan: Plan = [((0, -1, 0), "cobblestone".to_string())].into();
        for on in [BlockKind::Air, BlockKind::LeafLitter, BlockKind::ShortGrass] {
            chunks.set_block_state(from, on.into());
            let left = todo(|p| chunks.get_block_state(p), &plan, from);
            assert_eq!(left, [(from.down(1), Need::Clear)]);
            assert!(next(&chunks, &plan, from, from + BlockPos::new(3, 0, 0), &left, 4.5, &HashSet::new()).is_some(), "上面是 {on:?}");
        }
    }
    /// 做不到的試兩趟就好，不要每次回家都試
    #[test]
    fn gives_up_after_two_trips() {
        let p = BlockPos::new(12345, 70, 0);
        for want in [false, false, true] { assert_eq!(given(p), want); give_up([p].into()); }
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
            let (did, climbed, left) = erect(&chunks, &estate::design(&t, &done), from, &mut me);
            println!("{}：{did} 件，墊 {climbed} 格，剩 {}，{:.1} 秒", p.name(), left.len(), begin.elapsed().as_secs_f32());
            for (p, need) in left.iter().take(8) { let d = *p - from; println!("   {need:?} {d:?} {}", estate::design(&t, &done)[&(d.x, d.y, d.z)]); }
            if !left.is_empty() { let d = me - from; println!("人在 {d:?}，走得到 {} 格", flood(|p| chunks.get_block_state(p), me, |p| (p - me).length_squared() < 400).len()); for y in [-2, -1, 0, 1] { for z in d.z - 3..=d.z + 3 { println!("  {y} {}", (d.x - 6..=d.x + 6).map(|x| chunks.get_block_state(from + BlockPos::new(x, y, z)).map_or("?".into(), |s| BlockKind::from(s).to_str()[10..13].to_string())).collect::<Vec<_>>().join(" ")); } } }
            assert!(left.is_empty(), "{} 有放不到的", p.name());
        }
    }
}
