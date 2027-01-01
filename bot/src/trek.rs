//! 在地獄走路：離岩漿和懸崖遠一點，寧可在地獄岩裡挖路，真的過不去才搭橋。
//! 家那邊走路用 go.rs。地獄到處是岩漿，挖開一格可能就噴出來，所以規矩不一樣
use crate::{act::{self, Try}, see};
use azalea::block::{BlockState, fluid_state::{FluidKind, FluidState}};
use azalea::physics::collision::BlockWithShape;
use azalea::prelude::*;
use azalea::registry::builtin::{BlockKind, ItemKind};
use azalea::{BlockPos, WalkDirection};
use mc_self_learn::world::Block;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::time::Duration;

/// 走一步：先挖掉 dig（照順序），腳下是空的就先在 put 放一塊，再走到 to。up 是原地跳起來墊一格
#[derive(Clone, Debug, PartialEq)]
pub struct Step { pub to: BlockPos, pub dig: Vec<BlockPos>, pub put: Option<BlockPos>, pub up: bool }

const SIDES: [(i32, i32); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];
const AROUND: [(i32, i32); 8] = [(0, -1), (0, 1), (-1, 0), (1, 0), (-1, -1), (-1, 1), (1, -1), (1, 1)];
/// 一次找路最多看幾格，才不會卡住
const MOST: usize = 40_000;
/// 只走到這麼高，再上去是地獄的基岩頂
pub const HIGH: i32 = 118;

pub fn lava(s: BlockState) -> bool { FluidState::from(s).kind == FluidKind::Lava }
fn next_to(p: BlockPos) -> [BlockPos; 6] { [p.up(1), p.down(1), p.north(1), p.south(1), p.east(1), p.west(1)] }
/// 地獄裡挖得動、又是天然的。礦不挖：挖金礦豬布林會生氣。地獄磚也不挖，可能是別人蓋的
pub fn soft(s: BlockState) -> bool {
    use BlockKind::*;
    matches!(s.into(), Netherrack | CrimsonNylium | WarpedNylium | Basalt | SmoothBasalt | Blackstone | SoulSoil | SoulSand | Cobblestone | Dirt)
}
/// 終界要塞裡挖得動的：石頭、石磚、門和鐵欄杆。箱子、書櫃和傳送門框不挖
pub fn brick(s: BlockState) -> bool {
    use BlockKind::*;
    matches!(s.into(), Stone | Deepslate | CobbledDeepslate | Tuff | Andesite | Diorite | Granite | Cobblestone | Dirt | StoneBricks | MossyStoneBricks | CrackedStoneBricks | ChiseledStoneBricks | StoneBrickStairs | StoneBrickSlab
        | InfestedStone | InfestedStoneBricks | InfestedMossyStoneBricks | InfestedCrackedStoneBricks | OakDoor | IronDoor | IronBars)
}

/// 身體過得去
pub fn free(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos) -> bool { at(p).is_some_and(|s| see::solid(s).is_none()) }
/// 站得住，而且不燙
pub fn firm(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos) -> bool { at(p).is_some_and(|s| see::solid(s).is_some_and(|b| b != Block::Water)) }
/// 站在 p 行不行：腳下穩、身體過得去、旁邊和頭上沒有岩漿
pub fn stands(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, p: BlockPos) -> bool { firm(at, p.down(1)) && free(at, p) && free(at, p.up(1)) && !scalds(at, p) }
/// 站在 p 會碰到岩漿：四邊的腳和頭，還有頭上兩格。沒載入的也算
fn scalds(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos) -> bool {
    let bad = |q| at(q).is_none_or(lava);
    SIDES.iter().any(|&(x, z)| [0, 1].iter().any(|&y| bad(p + BlockPos::new(x, y, z)))) || bad(p.up(2)) || bad(p.up(3))
}
/// 挖掉 p 安不安全：六面都沒有岩漿，上面也沒有會掉下來的
fn digs(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos, rules: &Rules) -> bool {
    at(p).is_some_and(rules.soft) && !(rules.keep)(p) && next_to(p).iter().all(|&n| at(n).is_some_and(|s| !lava(s)))
        && at(p.up(1)).is_some_and(|s| !matches!(s.into(), BlockKind::Gravel | BlockKind::Sand | BlockKind::RedSand))
}
/// 放得下方塊：空的、岩漿，或草這種會被蓋掉的
fn hollow(s: BlockState) -> bool { s.is_collision_shape_empty() && (s.is_air() || lava(s) || act::replaceable(s)) }
/// 站在 p 有多危險：旁邊掉下去是岩漿最糟，掉很深也不好。被怪物推一下就下去了
pub fn risk(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos) -> u32 {
    AROUND.iter().map(|&(x, z)| {
        let q = p + BlockPos::new(x, 0, z);
        for y in 0..=4 {
            let Some(s) = at(q.down(y)) else { return 4 };
            if lava(s) { return 5; }
            if !s.is_collision_shape_empty() { return 0; }
        }
        2
    }).sum()
}
/// 頭上很高都是空的，惡魂和豬布林看得到
fn bare(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos) -> bool { (2..=7).all(|y| at(p.up(y)).is_some_and(|s| s.is_collision_shape_empty())) }

/// 找路的規矩
pub struct Rules<'a> {
    /// 身上能放的方塊有幾塊
    pub blocks: usize,
    /// 不能挖的地方，例如別人蓋的東西旁邊
    pub keep: &'a dyn Fn(BlockPos) -> bool,
    /// 不能走過去的地方，例如怪物旁邊
    pub shun: &'a dyn Fn(BlockPos) -> bool,
    /// 最低走到哪裡，地獄 6 以下是岩漿海底
    pub low: i32,
    /// 最高走到哪裡，地獄頂上是基岩
    pub high: i32,
    /// 挖得動、也可以挖的方塊
    pub soft: fn(BlockState) -> bool,
}

/// 從 from 找一條走到 done 說可以的地方的路。aim 只用來決定先往哪邊找，也只在 48 格的框裡找
pub fn plan(at: impl Fn(BlockPos) -> Option<BlockState>, from: BlockPos, aim: BlockPos, done: impl Fn(BlockPos) -> bool, rules: &Rules) -> Option<Vec<Step>> {
    // 先找最安全的。繞不過去就少怕一點，直直搭橋過去；方塊不夠就把橋算貴一點再找一次
    [(6, 1), (4, 6), (40, 1)].into_iter().find_map(|(bridge, dare)| seek(&at, from, aim, &done, rules, bridge, dare).filter(|p| p.iter().filter(|s| s.put.is_some() || s.up).count() <= rules.blocks))
}
fn seek(at: &impl Fn(BlockPos) -> Option<BlockState>, from: BlockPos, aim: BlockPos, done: &impl Fn(BlockPos) -> bool, rules: &Rules, bridge: u32, dare: u32) -> Option<Vec<Step>> {
    let memo = std::cell::RefCell::new(HashMap::<BlockPos, Option<BlockState>>::new());
    let at = |p: BlockPos| *memo.borrow_mut().entry(p).or_insert_with(|| at(p));
    let left = |p: BlockPos| ((p.x - aim.x).abs() + (p.z - aim.z).abs()) as u32 * 2 + (p.y - aim.y).unsigned_abs();
    let near = |v: i32, a: i32, b: i32| (a.min(b) - 48..=a.max(b) + 48).contains(&v);
    // 這些格子要清空，得挖掉哪些
    let open = |cells: &[BlockPos]| {
        let dig: Vec<BlockPos> = cells.iter().copied().filter(|&p| !free(at, p)).collect();
        dig.iter().all(|&p| digs(at, p, rules)).then_some(dig)
    };
    let mut best: HashMap<BlockPos, (u32, Option<(BlockPos, Step)>)> = HashMap::from([(from, (0, None))]);
    let mut todo = BinaryHeap::from([Reverse((left(from), 0u32, (from.x, from.y, from.z)))]);
    let mut looked = 0;
    while let Some(Reverse((_, cost, (x, y, z)))) = todo.pop() {
        let me = BlockPos::new(x, y, z);
        if best[&me].0 < cost { continue; }
        if done(me) {
            let (mut path, mut p) = (vec![], me);
            while let Some((before, s)) = best[&p].1.clone() { path.push(s); p = before; }
            path.reverse();
            return Some(path);
        }
        looked += 1;
        if looked > MOST { return None; }
        // 腳下那塊可能是上一步才放的，世界裡還看不到
        let held = firm(at, me.down(1)) || best[&me].1.as_ref().is_some_and(|(_, s)| s.up || s.put.is_some());
        let mut ways: Vec<(u32, Step)> = vec![];
        for (dx, dz) in SIDES {
            for up in [0, 1, -1] {
                let to = me + BlockPos::new(dx, up, dz);
                let ground = firm(at, to.down(1));
                // 橋只搭平的：貼著腳下那塊往外放
                let put = !ground && up == 0 && at(to.down(1)).is_some_and(hollow) && held;
                if !ground && !put { continue; }
                let cells = match up { 1 => vec![me.up(2), to.up(1), to], 0 => vec![to.up(1), to], _ => vec![to.up(2), to.up(1), to] };
                let Some(dig) = open(&cells) else { continue };
                ways.push((if put { bridge } else { 1 }, Step { to, dig, put: put.then(|| to.down(1)), up: false }));
            }
        }
        // 墊高：頭上挖開，腳下放一塊
        if let Some(dig) = open(&[me.up(2)]) { ways.push((8, Step { to: me.up(1), dig, put: None, up: true })); }
        for (c, s) in ways {
            let to = s.to;
            if !(rules.low..=rules.high).contains(&to.y) || !near(to.x, from.x, aim.x) || !near(to.z, from.z, aim.z) || scalds(at, to) || (rules.shun)(to) { continue; }
            let c = cost + c + s.dig.len() as u32 + risk(at, to) / dare + if bare(at, to) { 2 } else { 0 };
            if best.get(&to).is_some_and(|b| b.0 <= c) { continue; }
            best.insert(to, (c, Some((me, s))));
            todo.push(Reverse((c + left(to), c, (to.x, to.y, to.z))));
        }
    }
    None
}

/// 身上能拿來搭橋和圍牆的有幾塊
pub fn blocks(bot: &Client) -> azalea::Result<usize> { Ok(act::count(bot, &act::filler())? as usize) }

/// 照 path 走。每一步之前先問 watch 有沒有危險，也再看一次那格還安不安全：岩漿會流，地會被炸掉
pub async fn follow(bot: &Client, path: &[Step], watch: &(dyn Fn() -> Try + Send + Sync)) -> Try {
    let did = async {
        for (i, s) in path.iter().enumerate() {
            watch()?;
            let now = |p| bot.world().ok().and_then(|w| w.read().get_block_state(p));
            if scalds(now, s.to) { return Err("前面有岩漿流過來".into()); }
            tokio::time::timeout(Duration::from_secs(20), step(bot, s)).await.map_err(|_| "這一步 20 秒沒做完")??;
            // 停好才走下一步，不會滑下去
            if path.get(i + 1).is_none_or(|n| n.put.is_some()) { act::halt(bot, s.to).await?; }
        }
        Ok(())
    }.await;
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    bot.set_crouching(false);
    did
}
async fn step(bot: &Client, s: &Step) -> Try {
    if !s.dig.is_empty() || s.up { bot.walk(WalkDirection::None); }
    for &p in &s.dig { act::break_block(bot, p).await?; }
    if s.up { return act::up(bot).await; }
    let now = |p| bot.world().ok().and_then(|w| w.read().get_block_state(p));
    if let Some(p) = s.put && !firm(now, p) { span(bot, s.to).await?; }
    // 挖開以後再看一次，真的站得住才走過去
    if !stands(now, s.to) { bot.set_crouching(false); return Err("前面站不住，重新找路".into()); }
    let did = act::walk(bot, s.to).await;
    bot.set_crouching(false);
    did
}
/// 蹲著走到腳下這塊的邊邊，在 to 底下放一塊。蹲著不會掉下去，放好才走過去
async fn span(bot: &Client, to: BlockPos) -> Try {
    let me = see::block_at(bot.position()?);
    let way = to - me;
    if way.y != 0 || way.x.abs() + way.z.abs() != 1 { return Err("離要搭橋的地方太遠".into()); }
    act::halt(bot, me).await?;
    bot.set_crouching(true);
    bot.wait_ticks(3).await; // 等伺服器知道蹲下了
    for _ in 0..3 {
        lean(bot, me, way).await?;
        if act::stuff(bot, to.down(1)).await? { return Ok(()); }
    }
    Err("橋搭不上去".into())
}
/// 往 way 走到半個身體在外面。離邊緣多遠要看得到腳下那塊的側面
pub const EDGE: f64 = 0.62;
pub async fn lean(bot: &Client, me: BlockPos, way: BlockPos) -> Try {
    let mid = me.center_bottom();
    let yaw = azalea::bot::direction_looking_at(mid, (me + way).center_bottom()).y_rot();
    for _ in 0..40 {
        let d = bot.position()? - mid;
        if d.x * way.x as f64 + d.z * way.z as f64 >= EDGE { break; }
        bot.set_direction(yaw, 40.);
        bot.walk(WalkDirection::Forward);
        bot.wait_ticks(1).await;
    }
    bot.walk(WalkDirection::None);
    bot.wait_ticks(3).await;
    Ok(())
}

/// 出遠門帶幾根木棒。一把石鎬要 3 個鵝卵石、2 根木棒
pub const STICKS: i32 = 64;
/// 石鎬剩這麼少就先做新的
const LAST: i32 = 1;
/// 材料還能做幾把石鎬：鵝卵石、木棒，和有沒有工作台
fn makes(cobble: i32, stick: i32, table: bool) -> i32 { if table { (cobble / 3).min(stick / 2) } else { 0 } }
/// 身上的材料路上還能做幾把石鎬
pub fn spare(bot: &Client) -> azalea::Result<i32> {
    let of = |k: ItemKind| act::count(bot, &vec![k].into());
    Ok(makes(of(ItemKind::Cobblestone)?.max(of(ItemKind::CobbledDeepslate)?), of(ItemKind::Stick)?, of(ItemKind::CraftingTable)? > 0))
}
/// 家裡和身上的材料不夠出遠門，還要去挖、去砍幾個
pub fn short(have: &crate::stock::Pile) -> Vec<(&'static str, i32)> {
    let of = |k: &str| have.get(k).copied().unwrap_or(0);
    // 一根原木做 8 根木棒，工作台再加一根
    let wood = of("oak_log") * 8 + of("oak_planks") * 2 + of("stick");
    [("cobblestone", if of("cobblestone") < 128 { 128 } else { 0 }), ("oak_log", if wood < STICKS + 8 { 12 } else { 0 })].into_iter().filter(|a| a.1 > 0).collect()
}
/// 石鎬快用完了就放下工作台當場做，做完收回來。一把都沒有、也做不出來才算錯
pub async fn picks(bot: &Client, me: BlockPos) -> Try {
    let left = || act::count(bot, &vec![ItemKind::StonePickaxe, ItemKind::IronPickaxe].into());
    if left()? > LAST { return Ok(()); }
    let n = spare(bot)?.min(3);
    let mut why = "鎬都挖斷了".to_string();
    if n > 0 && act::room(bot)? > 0 && act::close(bot)?.is_none() {
        let did = async {
            let at = act::bench(bot, me).await?;
            let did = crate::stock::make(bot, "stone_pickaxe", n).await;
            // 沒做成也要收回來
            act::break_block(bot, at).await?;
            bot.wait_ticks(15).await;
            did
        }.await;
        match did { Ok(()) => println!("        當場做了 {n} 把石鎬"), Err(e) => why = format!("鎬快用完，當場做不了：{e}") }
    }
    if left()? > 0 { Ok(()) } else { Err(why.into()) }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use BlockKind::*;
    /// 材料不夠出遠門就先去挖、去砍；路上能做幾把看最少的那樣
    #[test]
    fn packs_material_for_tools() {
        assert_eq!((makes(64, 32, true), makes(128, 32, true), makes(2, 32, true), makes(64, 1, true), makes(64, 32, false)), (16, 16, 0, 0, 0));
        let pile = |all: &[(&str, i32)]| all.iter().map(|&(k, n)| (k.to_string(), n)).collect();
        assert_eq!(short(&pile(&[])), [("cobblestone", 128), ("oak_log", 12)]);
        assert_eq!(short(&pile(&[("cobblestone", 128), ("oak_log", 9)])), []);
        assert_eq!(short(&pile(&[("cobblestone", 500), ("stick", 71)])), [("oak_log", 12)]);
        assert_eq!(short(&pile(&[("cobblestone", 127), ("stick", 72)])), [("cobblestone", 128)]);
    }

    /// 假的地獄：地獄岩裡有大大小小的洞，31 以下空的地方都是岩漿，牆裡也藏著一格一格的岩漿
    pub fn nether(seed: i32) -> impl Fn(BlockPos) -> Option<BlockState> + Copy + Send + Sync {
        let hash = move |x: i32, y: i32, z: i32| { let mut h = (x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263) ^ z.wrapping_mul(1274126177) ^ seed.wrapping_mul(974634777)) as u32; h = (h ^ h >> 13).wrapping_mul(1274126177); (h ^ h >> 16) as f64 / u32::MAX as f64 };
        let noise = move |p: BlockPos, n: i32| {
            let (c, f) = ([p.x.div_euclid(n), p.y.div_euclid(n), p.z.div_euclid(n)], [p.x.rem_euclid(n), p.y.rem_euclid(n), p.z.rem_euclid(n)].map(|v| v as f64 / n as f64));
            (0..8).map(|i| { let b = [i & 1, i >> 1 & 1, i >> 2 & 1]; (0..3).map(|k| if b[k] == 1 { f[k] } else { 1. - f[k] }).product::<f64>() * hash(c[0] + b[0], c[1] + b[1], c[2] + b[2]) }).sum::<f64>()
        };
        move |p| {
            let open = noise(p, 24) * 0.65 + noise(BlockPos::new(p.x + 999, p.y * 2, p.z), 11) * 0.35 > 0.5;
            Some(if !(1..127).contains(&p.y) { Bedrock } else if open { if p.y <= 31 { Lava } else { Air } } else if hash(p.x, p.y, p.z) < 0.004 { Lava } else { Netherrack }.into())
        }
    }
    pub fn start(at: impl Fn(BlockPos) -> Option<BlockState> + Copy) -> BlockPos {
        (0..40).flat_map(|r| (-r..=r).flat_map(move |x| (40..90).map(move |y| BlockPos::new(x, y, r)))).find(|&p| stands(at, p) && risk(at, p) == 0).unwrap()
    }
    const OPEN: Rules = Rules { blocks: 128, keep: &|_| false, shun: &|_| false, low: 6, high: HIGH, soft };

    /// 照路一步一步做，每一步都檢查：不挖到岩漿、不碰岩漿。路上挖掉了自己後來要踩的地，就停在那裡，跟真的走一樣。
    /// now 是改過的方塊。回傳走到哪裡、有沒有走完
    pub fn act_out(at: impl Fn(BlockPos) -> Option<BlockState>, now: &mut HashMap<BlockPos, BlockState>, from: BlockPos, path: &[Step]) -> (BlockPos, bool) {
        let mut me = from;
        for s in path {
            for &p in &s.dig {
                let see = |p: BlockPos| now.get(&p).copied().or_else(|| at(p));
                assert!(next_to(p).iter().all(|&n| see(n).is_some_and(|s| !lava(s))), "挖 {p:?} 會噴岩漿");
                now.insert(p, BlockState::AIR);
            }
            if s.up { now.insert(me, Cobblestone.into()); }
            if let Some(p) = s.put { assert_eq!((p.y, (p.x - me.x).abs() + (p.z - me.z).abs()), (me.y - 1, 1)); now.insert(p, Cobblestone.into()); }
            let see = |p: BlockPos| now.get(&p).copied().or_else(|| at(p));
            let d = s.to - me;
            assert!(if s.up { d == BlockPos::new(0, 1, 0) } else { d.x.abs() + d.z.abs() == 1 && d.y.abs() <= 1 });
            assert!(!scalds(see, s.to), "{:?} 會碰到岩漿", s.to);
            if !stands(see, s.to) || d.y == 1 && !s.up && !free(see, me.up(2)) { return (me, false); }
            me = s.to;
        }
        (me, true)
    }

    /// 很多個假的地獄，每個往四邊各走 32 格
    #[test]
    fn crosses_the_nether_without_touching_lava() {
        let all = crate::act::tests::share(24, |seed| {
            let at = nether(seed as i32);
            let from = start(at);
            SIDES.iter().map(|&(x, z)| {
                let aim = from + BlockPos::new(x * 32, 0, z * 32);
                let begin = std::time::Instant::now();
                let (mut now, mut me, mut steps, mut put, mut again) = (HashMap::new(), from, 0, 0, 0);
                loop {
                    let path = { let now = &now; plan(|p| now.get(&p).copied().or_else(|| at(p)), me, aim, |p| (p.x - aim.x).abs().max((p.z - aim.z).abs()) <= 4, &OPEN)? };
                    let (to, done) = act_out(at, &mut now, me, &path);
                    (me, steps, put) = (to, steps + path.len(), put + path.iter().filter(|s| s.put.is_some()).count());
                    if done { break; }
                    again += 1;
                    assert!(again < 6, "一直重找");
                }
                Some((steps, put, begin.elapsed().as_millis()))
            }).collect::<Vec<_>>()
        }).concat();
        let ok: Vec<_> = all.iter().flatten().collect();
        println!("{} 條裡走得到 {} 條，平均 {} 步，搭橋 {} 格，最久找 {} 毫秒", all.len(), ok.len(), ok.iter().map(|p| p.0).sum::<usize>() / ok.len(), ok.iter().map(|p| p.1).sum::<usize>(), ok.iter().map(|p| p.2).max().unwrap());
        assert!(ok.len() * 10 >= all.len() * 9, "{} / {}", ok.len(), all.len());
    }
    /// 四面都是岩漿湖，只能搭橋；方塊不夠就說沒有路
    #[test]
    fn bridges_a_lake() {
        let at = |p: BlockPos| Some(if p.y >= 40 { Air } else if p.x <= 0 || p.x >= 9 { Netherrack } else { Lava }.into());
        let from = BlockPos::new(-3, 40, 0);
        let go = |blocks| plan(at, from, BlockPos::new(12, 40, 0), |p| p.x >= 12, &Rules { blocks, ..OPEN });
        let path = go(20).unwrap();
        assert_eq!(path.iter().filter(|s| s.put.is_some()).count(), 8);
        assert!(act_out(at, &mut HashMap::new(), from, &path).1);
        assert!(go(5).is_none());
    }
    /// 牆裡面藏著岩漿就繞開；別人的東西旁邊不挖
    #[test]
    fn never_digs_into_lava() {
        let pocket = BlockPos::new(4, 41, 0);
        let at = move |p: BlockPos| Some(if p == pocket { Lava } else if p.x <= 0 && (40..43).contains(&p.y) { Air } else { Netherrack }.into());
        let from = BlockPos::new(-2, 40, 0);
        let path = plan(at, from, BlockPos::new(9, 40, 0), |p| p.x >= 9, &OPEN).unwrap();
        assert!(act_out(at, &mut HashMap::new(), from, &path).1);
        assert!(path.iter().all(|s| (s.to - pocket).length_squared() > 1));
        assert!(plan(at, from, BlockPos::new(9, 40, 0), |p| p.x >= 9, &Rules { keep: &|p| p.x > 2, blocks: 0, ..OPEN }).is_none());
    }

    /// 用物理引擎搭 5 格橋：蹲著走到邊邊不會掉下去，看得到腳下那塊的側面，放好走過去
    #[test]
    fn builds_a_bridge_for_real() {
        use azalea::entity::{LookDirection, Physics};
        use azalea::pathfinder::simulation::{SimulatedPlayerBundle, Simulation};
        use azalea::ClientMovementState;
        for (dx, dz) in SIDES {
            let (_keep, chunks) = act::tests::flat(&[]);
            for x in 0..16 { for z in 0..16 { if (x, z) != (8, 8) { chunks.set_block_state(BlockPos::new(x, 69, z), Air.into()); } } }
            let mut me = BlockPos::new(8, 70, 8);
            let mut sim = Simulation::new(chunks.clone(), SimulatedPlayerBundle::new(me.center_bottom()));
            let mut tick = |yaw: f32, go: bool| {
                let mut e = sim.app.world_mut().entity_mut(sim.entity);
                e.insert(LookDirection::new(yaw, 40.));
                let mut m = e.get_mut::<ClientMovementState>().unwrap();
                m.trying_to_crouch = true;
                m.move_direction = if go { WalkDirection::Forward } else { WalkDirection::None };
                sim.tick();
                let b = sim.component::<Physics>();
                (sim.position(), b.velocity)
            };
            for _ in 0..5 { tick(0., false); }
            for n in 0..5 {
                let way = BlockPos::new(dx, 0, dz);
                let yaw = azalea::bot::direction_looking_at(me.center_bottom(), (me + way).center_bottom()).y_rot();
                let mut at = me.center_bottom();
                for _ in 0..40 { let d = at - me.center_bottom(); if d.x * dx as f64 + d.z * dz as f64 >= EDGE { break; } at = tick(yaw, true).0; }
                for _ in 0..3 { at = tick(yaw, false).0; }
                for _ in 0..20 { at = tick(yaw, false).0; }
                assert!((at.y - 70.).abs() < 0.01, "第 {n} 格掉下去了 {at:?}");
                let put = (me + way).down(1);
                let (wall, _) = act::grip(&chunks, at.up(1.27), 4.5, put).unwrap_or_else(|| panic!("第 {n} 格看不到側面，人在 {at:?}"));
                assert_eq!(wall, me.down(1));
                chunks.set_block_state(put, Cobblestone.into());
                me = me + way;
                for t in 0.. {
                    let d = me.center_bottom() - at;
                    if d.horizontal_distance() < 0.15 { break; }
                    assert!(t < 60);
                    at = tick(azalea::bot::direction_looking_at(at, me.center_bottom()).y_rot(), true).0;
                }
                for _ in 0..8 { tick(yaw, false); }
            }
        }
    }
}
