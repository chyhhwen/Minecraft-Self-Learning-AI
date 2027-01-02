//! 蓋一間自己的家：5×5 的石屋，裡面有箱子、工作台和熔爐。用不到的東西放箱子，死了才不會全掉。
use crate::act::{self, Try};
use crate::grove::Crop;
use crate::mood::{self, Mood};
use crate::see::{self, Fence};
use azalea::block::{BlockState, fluid_state::{FluidKind, FluidState}};
use azalea::physics::collision::BlockWithShape;
use azalea::prelude::*;
use azalea::registry::builtin::{BlockKind, ItemKind};
use azalea::BlockPos;

/// 上次離開時箱子裡有什麼
const CHEST: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/chest.txt");
const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/home.txt");
/// 找地方時往四周看幾格
const LOOK: i32 = 20;
/// 牆高幾格，屋頂在這上面
const TALL: i32 = 3;
/// 牆和屋頂最多要幾個鵝卵石，再加熔爐 8 個
const STONE: i32 = 71 + 8;

/// 屋子正中央腳站的那格。門在南邊（z 加 2）
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Home(pub BlockPos);
impl Home {
    fn at(&self, x: i32, y: i32, z: i32) -> BlockPos { self.0 + BlockPos::new(x, y, z) }
    fn door(&self) -> BlockPos { self.at(0, 0, 2) }
    pub fn chest(&self) -> BlockPos { self.at(-1, 0, -1) }
    fn table(&self) -> BlockPos { self.at(1, 0, -1) }
    fn furnace(&self) -> BlockPos { self.at(0, 0, -1) }
    /// 屋裡的工作台和熔爐，要留著
    pub fn stations(&self) -> [BlockPos; 2] { [self.table(), self.furnace()] }
    fn torch(&self) -> BlockPos { self.at(1, 0, 1) }
    /// 第 y 層的牆，門的位置空著。先放牆角，不然會被旁邊的擋住看不到
    fn wall(&self, y: i32) -> Vec<BlockPos> {
        let mut all: Vec<(i32, i32)> = ring().filter(|&(x, z)| (x, z) != (0, 2) || y > 1).collect();
        all.sort_by_key(|(x, z)| -(x.abs() + z.abs()));
        all.into_iter().map(|(x, z)| self.at(x, y, z)).collect()
    }
    /// 屋頂，從牆上往中間蓋，正中央另外補
    fn roof(&self) -> Vec<BlockPos> {
        let mut all: Vec<(i32, i32)> = square().filter(|&c| c != (0, 0)).collect();
        all.sort_by_key(|(x, z)| (-x.abs().max(z.abs()), -(x.abs() + z.abs())));
        all.into_iter().map(|(x, z)| self.at(x, TALL, z)).collect()
    }
}
fn square() -> impl Iterator<Item = (i32, i32)> { (-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z))) }
fn ring() -> impl Iterator<Item = (i32, i32)> { square().filter(|(x, z)| x.abs().max(z.abs()) == 2) }

pub fn load() -> Option<Home> {
    let n: Vec<i32> = std::fs::read_to_string(FILE).ok()?.split_whitespace().filter_map(|n| n.parse().ok()).collect();
    let [x, y, z] = n[..] else { return None };
    Some(Home(BlockPos::new(x, y, z)))
}

fn hard(s: BlockState) -> bool { s.is_collision_shape_full() }
/// 可以清掉的：草、花、樹葉、土。原木和其他的都不動
fn soft(s: BlockState) -> bool {
    let k = BlockKind::from(s);
    act::replaceable(s) && FluidState::from(s).kind == FluidKind::Empty || matches!(k, BlockKind::Dirt | BlockKind::GrassBlock) || { let k = k.to_str(); k.ends_with("_leaves") || k.contains("flower") || k.ends_with("_tulip") || k.ends_with("_sapling") || ["poppy", "dandelion", "daisy", "orchid", "allium", "bluet", "leaf_litter", "bush", "mushroom"].iter().any(|w| k.ends_with(w)) }
}

/// 找一塊平地：地板 5×5 都是實心的，上面清得乾淨，門口走得出去，離別人蓋的東西 5 格以上
fn site(at: impl Fn(BlockPos) -> Option<BlockState>, fence: &Fence, me: BlockPos) -> Option<Home> {
    let built = see::theirs(see::buildings(&at, me, LOOK + 3, &fence.farms), fence);
    let mut best: Option<(i32, Home)> = None;
    for x in -LOOK..=LOOK { for z in -LOOK..=LOOK { for y in -4..=4 {
        let h = Home(me + BlockPos::new(x, y, z));
        if see::close(h.0, &built) || see::close(h.door(), &built) || fence.farms.iter().any(|f| square().any(|(a, b)| f.has(h.at(a, 0, b)))) { continue; }
        // 門口外面兩格也要能走
        let floor = square().chain([(0, 3), (0, 4)]).all(|(a, b)| at(h.at(a, -1, b)).is_some_and(hard));
        let sky = (TALL + 1..=12).all(|n| at(h.at(0, n, 0)).is_some_and(|s| !hard(s) || soft(s)));
        if !floor || !sky { continue; }
        let mut cost = x.abs() + z.abs();
        let ok = square().flat_map(|(a, b)| (0..=TALL).map(move |y| (a, y, b))).chain([(0, 0, 3), (0, 1, 3), (0, 0, 4), (0, 1, 4)]).all(|(a, y, b)| at(h.at(a, y, b)).is_some_and(|s| {
            if !s.is_air() { cost += 3; }
            s.is_air() || soft(s)
        }));
        if ok && best.is_none_or(|(c, _)| cost < c) { best = Some((cost, h)); }
    } } }
    best.map(|b| b.1)
}

/// 餓到剩這麼多就先吃
const PECKISH: u32 = 14;
/// 該吃了嗎。飽食 18 以上才會回血，所以血不到八成就早點吃。
/// 真的發生過：飽食 17 不吃，血停在一半蓋了十幾分鐘，被射死
fn peckish(hp: f32, most: f32, food: u32) -> bool { hp <= act::HURT || food <= PECKISH || hp < most * 0.8 && food < 18 }
/// 身邊有怪物就先打，最多打 5 回合。血少或餓了，身上有吃的就吃。
/// 真的發生過：整地的時候帶著 14 個麵包，飽食掉到 6 都沒吃，血也一直回不來
pub async fn guard(bot: &Client) -> Try {
    for _ in 0..5 {
        // 打不贏的先跑，手上的事不做了。跑到別的地方了，所以一定要回報，不能接著做
        if !crate::brawl::dread(bot, act::CLOSE)?.is_empty() { bolt(bot).await?; return Err("打不贏的精英怪來了，先跑了".into()); }
        let Some(at) = act::close(bot)? else { break };
        if let Err(e) = act::fight(bot, at).await { println!("        {e}"); }
    }
    let most = *crate::MOST.lock().unwrap();
    if peckish(bot.health()?, most, bot.hunger()?.food) { while act::eat(bot).await.unwrap_or(false) {} }
    Ok(())
}
/// 最近從哪幾隻精英怪旁邊跑掉的，牠們那時候站在哪裡。蓋房子的時候拿來避開，見 build::work
pub static FLED: std::sync::Mutex<Vec<BlockPos>> = std::sync::Mutex::new(vec![]);
/// 打不贏就真的跑：先試傳送，戰鬥中傳不了就往反方向衝刺，停下來再試；沒有路可以跑才打。回傳有沒有甩掉。
/// 真的發生過：說了不打，還是站在原地打完 5 回合，再站著等傳送，被打死
pub async fn bolt(bot: &Client) -> Try<bool> {
    let fence = Fence { lit: crate::light::load(), farms: crate::farm::load(), ..Default::default() };
    println!("        打不贏，先跑，血 {:.1}", bot.health()?);
    for _ in 0..8 {
        let bad = crate::brawl::dread(bot, act::WARY)?;
        if bad.is_empty() { println!("        甩掉了，血 {:.1}", bot.health()?); return Ok(true); }
        *FLED.lock().unwrap() = bad.clone();
        if crate::go::retreat(bot).await? { println!("        傳送回家躲開了，血 {:.1}", bot.health()?); return Ok(true); }
        if let Err(e) = crate::go::flee(bot, &fence, &bad, 24.).await {
            println!("        沒跑掉：{e}");
            match act::close(bot)? { Some(at) => if let Err(e) = act::fight(bot, at).await { println!("        {e}"); }, None => bot.wait_ticks(5).await }
        }
    }
    Ok(false)
}
/// 站回 to。被打退或還沒走到都會重試
pub async fn stand(bot: &Client, fence: &Fence, to: BlockPos) -> Try {
    for _ in 0..4 {
        if see::block_at(bot.position()?) == to { return act::walk(bot, to).await; }
        if let Err(e) = crate::go::hop(bot, fence, to, 200).await { println!("        走不回去：{e}"); }
        guard(bot).await?;
    }
    if see::block_at(bot.position()?) == to { Ok(()) } else { Err("站不到該站的位置".into()) }
}
/// 在 at 放一個 item。已經有實心方塊就不用放
pub async fn lay(bot: &Client, fence: &Fence, from: BlockPos, at: BlockPos, item: ItemKind, done: impl Fn(BlockState) -> bool) -> Try {
    let mut why = String::new();
    for _ in 0..4 {
        if done(act::block(bot, at)?) { return Ok(()); }
        guard(bot).await?;
        stand(bot, fence, from).await?;
        if !act::block(bot, at)?.is_air() { act::break_block(bot, at).await?; }
        let (eye, reach) = (bot.eye_position()?, bot.attributes()?.block_interaction_range.calculate());
        let Some((wall, point)) = act::grip(&bot.world()?.read().chunks, eye, reach, at) else { why = "旁邊沒有東西可以貼".into(); bot.wait_ticks(5).await; continue };
        bot.hold(item)?;
        act::face(bot, point).await?;
        bot.block_interact(wall);
        for _ in 0..15 {
            bot.wait_ticks(1).await;
            if done(act::block(bot, at)?) { return Ok(()); }
        }
        why = "伺服器沒讓它放".into();
    }
    Err(format!("{} {} {} 放不了 {}：{why}", at.x, at.y, at.z, item.to_str()).into())
}
fn reachable(bot: &Client, at: BlockPos) -> azalea::Result<bool> {
    let (eye, reach) = (bot.eye_position()?, bot.attributes()?.block_interaction_range.calculate());
    Ok(act::grip(&bot.world()?.read().chunks, eye, reach, at).is_some())
}
fn is(k: BlockKind) -> impl Fn(BlockState) -> bool { move |s| BlockKind::from(s) == k }

/// 蓋房子要的木頭不夠就去砍，只砍沒靠近別人家的橡木
async fn wood(bot: &Client, fence: &Fence, want: i32) -> Try { gather(bot, fence, BlockKind::OakLog, ItemKind::OakLog, want).await }
/// 往哪個方向找（度），下一趟接著用。真的發生過：每次都從同一個角度繞著家轉一圈，樹早就砍完了，只帶回 0 到 8 根
/// 存在檔案裡，斷線重連也記得
const WAY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/way.txt");
fn way() -> f64 { std::fs::read_to_string(WAY).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0.) }
/// 砍不到的，這場不再試。真的發生過：每次出門都先去試同樣那五棵
static NOPE: std::sync::Mutex<Vec<BlockPos>> = std::sync::Mutex::new(vec![]);
/// 站在坑裡：四面都跨不出去，跳一格也上不去。只有這樣才墊高爬出來。
/// 真的發生過：在平地上看到怪物停下來也墊高，站在柱子上哪裡都去不了，每失敗一次再墊 2 格，墊到 11 格高
fn pit(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos) -> bool {
    let open = |p: BlockPos| at(p).is_some_and(|s| see::solid(s).is_none());
    !mc_self_learn::world::DIRS.iter().any(|&(x, z)| { let p = me + BlockPos::new(x, 0, z); open(p.up(1)) && (open(p) || open(p.up(2)) && open(me.up(2))) })
}
/// 走不過去就偏 50 度；整趟都沒找到就轉 130 度，換一邊
fn turn(way: f64, empty: bool) -> f64 { (way + if empty { 130. } else { 50. }) % 360. }
/// 去附近挖 block，直到身上有 want 個 item。附近沒有了就往同一個方向再走遠一點。沙子只挖旁邊沒有水的
pub async fn gather(bot: &Client, fence: &Fence, block: BlockKind, item: ItemKind, want: i32) -> Try {
    let logs = || act::count(bot, &vec![item].into());
    let mut bad: Vec<BlockPos> = NOPE.lock().unwrap().clone();
    let mut moved = 0;
    for _ in 0..want * 2 + 40 {
        if logs()? >= want { return Ok(()); }
        if !crate::brawl::dread(bot, act::WARY)?.is_empty() { return Err("有精英怪，先不找了".into()); }
        guard(bot).await?;
        let me = see::block_at(bot.position()?);
        let next = {
            let world = bot.world()?;
            let world = world.read();
            let at = |p| world.get_block_state(p);
            let built = see::theirs(see::buildings(at, me, LOOK + 3, &fence.farms), fence);
            let mut all: Vec<BlockPos> = (-LOOK..=LOOK).flat_map(|x| (-5..=6).flat_map(move |y| (-LOOK..=LOOK).map(move |z| me + BlockPos::new(x, y, z))))
                .filter(|&p| at(p).is_some_and(is(block)) && !bad.contains(&p) && !see::close(p, &built))
                .filter(|&p| block == BlockKind::OakLog || at(p.up(1)).is_some_and(|s| s.is_air()) && [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().all(|&(x, z)| at(p + BlockPos::new(x, 0, z)).is_some_and(|s| FluidState::from(s).kind == FluidKind::Empty))).collect();
            all.sort_by_key(|p| { let d = *p - me; d.x * d.x + d.z * d.z + 3 * d.y * d.y });
            // 站在旁邊、地面上，原木在腳到頭上兩格之間
            all.into_iter().take(40).find_map(|p| mc_self_learn::world::DIRS.iter().flat_map(|&(x, z)| (-3..=1).map(move |y| p + BlockPos::new(x, y, z)))
                .find(|&s| at(s.down(1)).is_some_and(hard) && [0, 1].iter().all(|&n| at(s.up(n)).is_some_and(|s| s.is_collision_shape_empty()))).map(|s| (p, s)))
        };
        let Some((log, by)) = next else {
            moved += 1;
            if moved > 8 { crate::trial::save(WAY, turn(way(), true).to_string())?; return Err(format!("附近找不到 {}", block.to_str()).into()); }
            println!("        這附近沒有 {}，換個地方找", block.to_str());
            let way = way();
            if let Err(e) = crate::go::detour(bot, fence, way, 40.).await {
                println!("        {e}");
                crate::trial::save(WAY, turn(way, false).to_string())?;
                let me = see::block_at(bot.position()?);
                let stuck = { let world = bot.world()?; let world = world.read(); pit(|p| world.get_block_state(p), me) };
                if stuck { for _ in 0..2 { let _ = act::up(bot).await; } }
                // 不是坑，就是被水或別人的地圍住，回家從別邊出去
                else if e.to_string() == crate::go::BOXED && warp(bot).await.unwrap_or(false) { println!("        換個方向重新出門"); leave(bot).await?; }
            }
            continue;
        };
        let had = logs()?;
        let did = async { if me != by { crate::go::hop(bot, fence, by, 200).await?; } if block == BlockKind::OakLog { crate::fell::whole(bot, fence, log).await } else { act::break_block(bot, log).await } }.await;
        if let Err(e) = did { println!("        砍不到 {} {} {}：{e}", log.x, log.y, log.z); bad.push(log); NOPE.lock().unwrap().push(log); continue; }
        moved = 0;
        for _ in 0..12 {
            if logs()? > had { break; }
            act::fetch(bot, fence, |k| k == item)?;
            bot.wait_ticks(5).await;
        }
        let _ = act::halt(bot, see::block_at(bot.position()?)).await; // 斜坡上停不穩沒關係
        println!("        {} 現在 {} 個", item.to_str(), logs()?);
    }
    Err("試了很多次還不夠".into())
}

/// 找地方蓋家，蓋好把用不到的東西放進箱子
pub async fn build(bot: &Client) -> Try {
    let fence = Fence { lit: crate::light::load(), farms: crate::farm::load(), ..Default::default() };
    let have = act::count(bot, &vec![ItemKind::Cobblestone].into())?;
    let h = match load() { Some(h) => h, None => {
        if have < STONE { return Err(format!("鵝卵石不夠：要 {STONE} 個，只有 {have} 個").into()); }
        wood(bot, &fence, 4).await?;
        let me = see::block_at(bot.position()?);
        let h = { let world = bot.world()?; let world = world.read(); site(|p| world.get_block_state(p), &fence, me).ok_or("附近沒有適合蓋房子的平地")? };
        crate::trial::save(FILE, format!("{} {} {}\n", h.0.x, h.0.y, h.0.z))?; // 蓋到一半斷線，下次可以接著蓋
        h
    } };
    println!("家蓋在 {} {} {}", h.0.x, h.0.y, h.0.z);
    // 還沒走近的地方可能沒載入，先走過去
    stand(bot, &fence, h.0).await?;
    for y in (0..=TALL).rev() { for (x, z) in square() {
        let p = h.at(x, y, z);
        let s = act::block(bot, p)?;
        if s.is_air() || !soft(s) || (hard(s) && x.abs().max(z.abs()) == 2) { continue; }
        guard(bot).await?;
        stand(bot, &fence, h.0).await?;
        if let Err(e) = act::break_block(bot, p).await { println!("        清不掉 {} {} {}：{e}", p.x, p.y, p.z); }
    } }
    raise(bot, &fence, h).await?;
    furnish(bot, &fence, h).await?;
    store(bot).await
}

/// 地板、牆和屋頂少了哪幾塊。at 是那一格現在是什麼，沒載入的不算少
fn missing(at: impl Fn(BlockPos) -> Option<BlockState>, h: Home) -> Vec<BlockPos> {
    let floor = square().map(|(x, z)| h.at(x, -1, z));
    let all = floor.chain((0..TALL).flat_map(|y| h.wall(y))).chain(h.roof()).chain([h.at(0, TALL, 0)]);
    all.filter(|&p| at(p).is_some_and(|s| !hard(s))).collect()
}
/// 牆角和屋頂最外圈從屋裡看不到，要先拆掉擋在前面的這幾塊
fn screens(h: Home, p: BlockPos) -> Vec<BlockPos> {
    let d = p - h.0;
    if d.x.abs().max(d.z.abs()) < 2 || d.y < 0 { return vec![]; }
    let mut all = if d.y == TALL { square().filter(|(x, z)| x.abs().max(z.abs()) == 1 && x * d.x + z * d.z > 0).map(|(x, z)| h.at(x, TALL, z)).collect() } else { vec![] };
    if d.x.abs() == 2 && d.z.abs() == 2 { all.extend([h.at(d.x / 2, d.y, d.z), h.at(d.x, d.y, d.z / 2)]); }
    all
}
/// 站在屋子中間，把少的地板、牆和屋頂補上
async fn raise(bot: &Client, fence: &Fence, h: Home) -> Try {
    let mut gone = { let world = bot.world()?; let world = world.read(); missing(|p| world.get_block_state(p), h) };
    if gone.is_empty() { return Ok(()); }
    let n = gone.len();
    let stone = ItemKind::Cobblestone;
    stand(bot, fence, h.0).await?;
    for p in gone.clone().into_iter().flat_map(|p| screens(h, p)) {
        if gone.contains(&p) { continue; }
        act::break_block(bot, p).await?;
        gone.push(p);
    }
    let lost = |p: &BlockPos| gone.contains(p);
    for (x, z) in square() { let p = h.at(x, -1, z); if lost(&p) { lay(bot, fence, h.0, p, stone, hard).await?; } }
    for y in 0..2 { for p in h.wall(y).into_iter().filter(lost) { lay(bot, fence, h.0, p, stone, hard).await?; } }
    let mut left: Vec<BlockPos> = h.wall(2).into_iter().chain(h.roof()).filter(lost).collect();
    // 有看不到的就要墊高，從最外圈補進來。剩下的下來以後，從下面貼著旁邊的補
    if left.iter().any(|&p| !screens(h, p).is_empty()) {
        let did = climb(bot, fence, h, &mut left).await;
        // 出錯也要先下來，不然下次站不回去
        for _ in 0..3 { if see::block_at(bot.position()?).y > h.0.y { act::down(bot).await?; } }
        did?;
    }
    loop {
        stand(bot, fence, h.0).await?;
        let Some(n) = left.iter().position(|&p| reachable(bot, p).unwrap_or(false)) else { break };
        lay(bot, fence, h.0, left.remove(n), stone, hard).await?;
    }
    lay(bot, fence, h.0, h.at(0, TALL, 0), stone, hard).await?;
    if !left.is_empty() { return Err(format!("還有 {} 塊補不到", left.len()).into()); }
    println!("        補好 {n} 塊");
    Ok(())
}
/// 墊高一格補第三層牆，再墊高一格補屋頂。這裡看不到的留在 left
async fn climb(bot: &Client, fence: &Fence, h: Home, left: &mut Vec<BlockPos>) -> Try {
    // 屋頂還在的話頭會頂到
    let top = h.at(0, TALL, 0);
    for n in 1..=2 {
        if !left.iter().any(|p| p.y > h.0.y + n) { break; }
        if n == 2 && hard(act::block(bot, top)?) { act::break_block(bot, top).await?; }
        act::up(bot).await?;
        for p in left.clone().into_iter().filter(|p| p.y == h.0.y + 1 + n) {
            if !reachable(bot, p)? { continue; }
            lay(bot, fence, h.0.up(n), p, ItemKind::Cobblestone, hard).await?;
            left.retain(|&q| q != p);
        }
    }
    Ok(())
}

fn old(p: BlockPos) -> bool { load().is_some_and(|h| { let d = p - h.0; d.x.abs().max(d.z.abs()) <= 1 && (-1..=1).contains(&d.y) }) }
fn inside(p: BlockPos) -> bool { old(p) || crate::build::indoors(p) }
/// 用 /home 傳送回家裡。戰鬥中傳不了。回傳現在在不在家裡
pub async fn warp(bot: &Client) -> Try<bool> {
    if inside(see::block_at(bot.position()?)) { return Ok(true); }
    act::halt(bot, see::block_at(bot.position()?)).await?;
    crate::ticket::run(bot, if crate::build::door().is_some() { "/home estate" } else { "/home" }); // 新家在伺服器上的名字是 estate
    let mut hp = bot.health()?;
    for t in 0..160 {
        bot.wait_ticks(1).await;
        if inside(see::block_at(bot.position()?)) { bot.wait_ticks(40).await; return Ok(true); } // 等四周載入
        // 正在被打就傳不走，不要站著等。真的發生過：剩 14 滴血站著等，被打死
        let now = bot.health()?;
        if act::struck(hp, now) || t >= 20 && act::close(bot)?.is_some() { println!("        旁邊有怪物，傳不走"); return Ok(false); }
        hp = now;
    }
    Ok(false)
}
/// 回家：壞掉的修好、血補好、用不到的放箱子，再出門。回傳有沒有回到家
pub async fn visit(bot: &Client) -> Try<bool> {
    if load().is_none() && crate::build::door().is_none() || !warp(bot).await? { return Ok(false); }
    println!("        回到家了");
    if crate::build::indoors(see::block_at(bot.position()?)) {
        // 背包還空的時候先去拿墓碑，護甲拿回來才有得穿
        if let Err(e) = crate::grave::collect(bot).await { println!("        墓碑：{e}"); }
        if !warp(bot).await? { return Ok(false); }
        if let Err(e) = crate::manor::settle(bot).await { println!("        {e}"); }
        // 蓋到一半被打，人還在外面，就先顧命
        if !warp(bot).await? { return Ok(false); }
        for crop in [Crop::Oak, Crop::Cane] { if let Err(e) = crate::grove::pack(bot, crop).await { println!("        樹苗或甘蔗沒拿到：{e}"); } }
        let beacon = crate::beacon::pack(bot).await.unwrap_or_else(|e| { println!("        烽火台的材料沒拿到：{e}"); false });
        let bloom = crate::bloom::pack(bot).await.unwrap_or_else(|e| { println!("        骨粉沒做成：{e}"); false });
        // 附魔和釀藥水要的，在家裡先帶上
        let gear = crate::enchant::pack(bot).await.unwrap_or_else(|e| { println!("        青金石沒拿到：{e}"); false });
        let potion = crate::potion::pack(bot).await.unwrap_or_else(|e| { println!("        藥水的材料沒拿到：{e}"); None });
        leave(bot).await?;
        { let fence = Fence { lit: crate::light::load(), farms: crate::farm::load(), ..Default::default() };
          if let Err(e) = crate::potion::visit(bot, &fence, gear, potion).await { println!("        附魔區：{e}"); } }
        let fence = Fence { lit: crate::light::load(), farms: crate::farm::load(), ..Default::default() };
        // 收成會塞滿背包，所以先抽獎
        if let Err(e) = crate::lucky::draw(bot, &fence).await { println!("        抽獎：{e}"); }
        if let Err(e) = crate::farm::plough(bot, 240).await { println!("        大田：{e}"); }
        let fence = Fence { farms: crate::farm::load(), ..fence };
        for (crop, secs) in [(Crop::Oak, 180), (Crop::Cane, 120)] { if let Err(e) = crate::grove::tend(bot, &fence, crop, secs).await { println!("        橡樹園和甘蔗：{e}"); } }
        if beacon && let Err(e) = crate::beacon::raise(bot, &fence).await { println!("        烽火台：{e}"); }
        if bloom && let Err(e) = crate::bloom::tend(bot, &fence).await { println!("        骨粉催花：{e}"); }
        if let Err(e) = crate::manor::unload(bot).await { println!("        收成沒放好：{e}"); }
        if let Err(e) = crate::build::shut(bot, &fence).await { println!("        外圍的門：{e}"); }
        return Ok(true);
    }
    let h = load().ok_or("還沒有家")?;
    // 修不好或放不了也照樣出門
    if let Err(e) = tidy(bot, h).await { println!("        {e}"); }
    if act::block(bot, h.table()).is_ok_and(is(BlockKind::CraftingTable)) && let Err(e) = act::upgrade(bot, h.table()).await { println!("        鑽石裝沒做成：{e}"); }
    leave(bot).await?;
    Ok(true)
}
/// 往屋頂上面看幾格
const HIGH: i32 = 40;
/// 房子的外表：屋頂上面多蓋了幾格高，和牆跟屋頂有幾塊不是鵝卵石。長出來的樹不算
fn looks(at: impl Fn(BlockPos) -> Option<BlockState>, h: Home) -> (i32, usize) {
    let tree = |s: BlockState| { let k = BlockKind::from(s).to_str(); k.ends_with("_leaves") || k.ends_with("_log") };
    let built = |p: BlockPos| at(p).filter(|&s| !s.is_air() && !soft(s) && !tree(s));
    // 只算連在屋頂上的，中間斷掉的不是這間房子的
    let taller = (1..=HIGH).take_while(|&y| square().any(|(x, z)| built(h.at(x, TALL + y, z)).is_some())).count() as i32;
    let own = (0..TALL).flat_map(|y| h.wall(y)).chain(h.roof()).chain([h.at(0, TALL, 0)]);
    (taller, own.filter(|&p| at(p).is_some_and(|s| hard(s) && BlockKind::from(s) != BlockKind::Cobblestone)).count())
}
/// 少了這麼多塊就是整間不見了
const GONE: usize = 40;
/// 做回不見的家具還要幾根橡木
fn logs_for(bot: &Client, h: Home) -> azalea::Result<i32> {
    let mut planks = 0;
    for (at, item, block, n) in [(h.door(), ItemKind::OakDoor, BlockKind::OakDoor, 6), (h.chest(), ItemKind::Chest, BlockKind::Chest, 8), (h.table(), ItemKind::CraftingTable, BlockKind::CraftingTable, 4)] {
        if !is(block)(act::block(bot, at)?) && act::count(bot, &vec![item].into())? == 0 { planks += n; }
    }
    // 門要同一種木頭，所以只算橡木
    Ok((planks - act::count(bot, &vec![ItemKind::OakPlanks].into())? + 3).max(0) / 4)
}
async fn tidy(bot: &Client, h: Home) -> Try {
    let fence = Fence { lit: crate::light::load(), farms: crate::farm::load(), ..Default::default() };
    act::unbury(bot).await?;
    let lost = || -> azalea::Result<Vec<BlockPos>> { let world = bot.world()?; let world = world.read(); Ok(missing(|p| world.get_block_state(p), h)) };
    let mut n = lost()?.len();
    if n > 0 {
        // 可能只是還沒收到，等 3 秒再看一次才算數
        bot.wait_ticks(60).await;
        n = lost()?.len();
    }
    if n >= GONE {
        println!("        家不見了，少了 {n} 塊");
        mood::say(bot, Mood::Gone);
        if act::block(bot, h.chest())?.is_air() && let Ok(had) = std::fs::read_to_string(CHEST) {
            println!("        箱子也不見了，裡面原本有：{}", had.trim_end().replace('\n', "、"));
            crate::trial::remove(CHEST)?;
        }
    } else if n > 0 {
        println!("        家破了 {n} 塊");
        mood::say(bot, Mood::Broken);
    }
    // 外表變了只講出來，不拆：可能是別人好意幫忙蓋的
    let (taller, other) = { let world = bot.world()?; let world = world.read(); looks(|p| world.get_block_state(p), h) };
    if taller > 0 { println!("        屋頂上面多了東西，高了 {taller} 格"); mood::say(bot, Mood::Taller); }
    if other > 0 { println!("        牆或屋頂有 {other} 塊被換成別的"); mood::say(bot, Mood::Changed); }
    if n == 0 { mood::say(bot, Mood::Home); }
    sweep(bot, h).await?;
    if n > 0 {
        // 不夠蓋完就先不動，下次回家再說
        let (have, want) = (act::count(bot, &vec![ItemKind::Cobblestone].into())?, n as i32 + 4);
        if have < want {
            mood::say(bot, Mood::Short);
            return Err(format!("鵝卵石不夠修：要 {want} 個，只有 {have} 個").into());
        }
        if n >= GONE {
            let logs = logs_for(bot, h)?;
            if logs > 0 { wood(bot, &fence, logs).await?; }
        }
        raise(bot, &fence, h).await?;
        mood::say(bot, Mood::Rebuilt);
    }
    furnish(bot, &fence, h).await?;
    store(bot).await?;
    act::mend(bot).await
}

/// 屋裡有哪些不該有的東西。家具的位置和火把不算，擋路的才要緊，所以走道排前面
fn strangers(at: impl Fn(BlockPos) -> Option<BlockState>, h: Home) -> Vec<BlockPos> {
    let own = [(h.chest(), BlockKind::Chest), (h.table(), BlockKind::CraftingTable), (h.furnace(), BlockKind::Furnace), (h.torch(), BlockKind::Torch)];
    let mut all: Vec<BlockPos> = square().filter(|(x, z)| x.abs().max(z.abs()) < 2).flat_map(|(x, z)| (0..TALL).map(move |y| (x, y, z))).map(|(x, y, z)| h.at(x, y, z))
        .filter(|&p| at(p).is_some_and(|s| !s.is_air() && !own.contains(&(p, s.into())))).collect();
    all.sort_by_key(|&p| { let d = p - h.0; (d.x != 0 || d.z < 0, d.x.abs() + d.z.abs(), d.y) });
    all
}
/// 別人的箱子不拆，裡面可能有東西
pub fn holds(s: BlockState) -> bool { let k = BlockKind::from(s).to_str(); ["chest", "barrel", "shulker_box", "hopper"].iter().any(|w| k.ends_with(w)) }
/// 清掉別人放在屋裡的東西，才不會卡住
async fn sweep(bot: &Client, h: Home) -> Try {
    let all = { let world = bot.world()?; let world = world.read(); strangers(|p| world.get_block_state(p), h) };
    let mut stuck = false; // 拆不掉的只講一次
    for p in all {
        let s = act::block(bot, p)?;
        let what = BlockKind::from(s).to_str().trim_start_matches("minecraft:");
        if holds(s) { println!("        屋裡多了別人的 {what}（{} {} {}），不拆", p.x, p.y, p.z); continue; }
        if act::solid(s) {
            if !stuck { println!("        屋裡有拆不掉的 {what}（{} {} {}）", p.x, p.y, p.z); mood::say(bot, Mood::Solid); }
            stuck = true;
            continue;
        }
        println!("        屋裡多了 {what}（{} {} {}），清掉", p.x, p.y, p.z);
        if let Err(e) = act::break_block(bot, p).await { println!("        清不掉：{e}"); }
    }
    Ok(())
}

/// 試清理用：在門裡面放一塊土
pub async fn junk(bot: &Client) -> Try {
    let h = load().ok_or("還沒有家")?;
    lay(bot, &Fence::default(), h.0, h.at(0, 0, 1), ItemKind::Dirt, hard).await
}

/// 箱子跟上次比，少了什麼、多了什麼
pub fn changed(before: &str, now: &str) -> Vec<String> {
    let read = |s: &str| -> std::collections::BTreeMap<String, i32> { s.lines().filter_map(|l| { let (n, what) = l.split_once(' ')?; Some((what.to_string(), n.parse().ok()?)) }).collect() };
    let (a, b) = (read(before), read(now));
    let n = |m: &std::collections::BTreeMap<String, i32>, k: &str| m.get(k).copied().unwrap_or(0);
    a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))).filter(|k| n(&a, k) != n(&b, k)).map(|k| {
        let d = n(&b, k) - n(&a, k);
        format!("{} {k}×{}", if d < 0 { "少了" } else { "多了" }, d.abs())
    }).collect()
}
/// 箱子裡每種東西有幾個，一行一種
pub fn listed(slots: &[azalea::registry::item::ItemStack]) -> String {
    let mut all = std::collections::BTreeMap::new();
    for i in slots.iter().filter(|i| i.is_present()) { *all.entry(crate::menu::title(i).unwrap_or(i.kind().to_str().trim_start_matches("minecraft:").into())).or_insert(0) += i.count(); }
    all.iter().map(|(k, n)| format!("{n} {k}\n")).collect()
}

/// 做工作台、門、箱子和熔爐，放好
async fn furnish(bot: &Client, fence: &Fence, h: Home) -> Try {
    let have = |k: ItemKind| act::count(bot, &vec![k].into()).map(|n| n > 0);
    let there = |p, k| act::block(bot, p).map(is(k));
    for log in [ItemKind::BirchLog, ItemKind::OakLog] {
        let planks = if log == ItemKind::OakLog { ItemKind::OakPlanks } else { ItemKind::BirchPlanks };
        while have(log)? { act::craft(bot, planks, None).await?; }
    }
    if !there(h.table(), BlockKind::CraftingTable)? {
        if !have(ItemKind::CraftingTable)? { act::craft(bot, ItemKind::CraftingTable, None).await?; }
        lay(bot, fence, h.0, h.table(), ItemKind::CraftingTable, is(BlockKind::CraftingTable)).await?;
    }
    for (at, item, block) in [(h.door(), ItemKind::OakDoor, BlockKind::OakDoor), (h.chest(), ItemKind::Chest, BlockKind::Chest), (h.furnace(), ItemKind::Furnace, BlockKind::Furnace)] {
        if there(at, block)? { continue; }
        stand(bot, fence, h.0).await?;
        if !have(item)? { act::craft(bot, item, Some(h.table())).await?; }
        lay(bot, fence, h.0, at, item, is(block)).await?;
        println!("        放好 {}", item.to_str());
    }
    if !there(h.torch(), BlockKind::Torch)? && have(ItemKind::Torch)? { lay(bot, fence, h.0, h.torch(), ItemKind::Torch, is(BlockKind::Torch)).await?; }
    Ok(())
}

/// 出門還用得到的留在身上，其他的放箱子
pub fn keep(k: ItemKind) -> bool {
    use ItemKind::*;
    let s = k.to_str();
    act::food().contains(k, &azalea::registry::holder::default::VANILLA_TAGS)
        || matches!(k, GoldenApple | EnchantedGoldenApple | Cobblestone | Dirt | Stick | Torch | Coal | Charcoal | IronIngot | RawIron | Diamond | Bucket | WaterBucket | FlintAndSteel | Shield | Mace | Trident | Bow | Crossbow | Arrow | Shears | Potion | SplashPotion | PumpkinPie | WheatSeeds | Wheat | Carrot | Potato | CraftingTable | Furnace | Emerald)
        || ["_log", "_planks", "_sword", "_axe", "_pickaxe", "_hoe", "_shovel", "_helmet", "_chestplate", "_leggings", "_boots"].iter().any(|e| s.ends_with(e))
}
/// 站在家裡，把用不到的放進箱子
pub async fn store(bot: &Client) -> Try {
    if let Some(all) = crate::build::boxes(bot)? { return crate::boxes::store(bot, &all).await; }
    let h = load().ok_or("還沒有家")?;
    let chest = act::unbox(bot, h.chest()).await?;
    let menu = chest.menu()?;
    let inside = |menu: &azalea::inventory::Menu| listed(&menu.slots()[..menu.slots().len() - 36]);
    if let Ok(before) = std::fs::read_to_string(CHEST) {
        let diff = changed(&before, &inside(&menu));
        if !diff.is_empty() { println!("        有人動過箱子：{}", diff.join("、")); mood::say(bot, Mood::Robbed); }
    }
    let mut n = 0;
    for i in menu.player_slots_range() {
        if menu.slot(i).is_none_or(|s| s.is_empty() || keep(s.kind())) { continue; }
        chest.shift_click(i);
        bot.wait_ticks(3).await;
        n += 1;
    }
    bot.wait_ticks(10).await;
    let now = inside(&chest.menu()?);
    crate::trial::save(CHEST, &now)?;
    println!("        放了 {n} 格進箱子，箱子裡：{}", now.trim_end().replace('\n', "、"));
    chest.close();
    bot.wait_ticks(5).await;
    Ok(())
}

/// 從箱子拿出全部的某種東西，例如要拿去賣的石頭
pub async fn take(bot: &Client, what: &str) -> Try {
    if let Some(all) = crate::build::boxes(bot)? { return crate::boxes::take(bot, &all, what).await; }
    let h = load().ok_or("還沒有家")?;
    let chest = act::unbox(bot, h.chest()).await?;
    bot.wait_ticks(10).await;
    let menu = chest.menu()?;
    let size = menu.slots().len() - 36;
    for i in 0..size {
        if menu.slot(i).is_none_or(|s| s.is_empty() || s.kind().to_str().trim_start_matches("minecraft:") != what) { continue; }
        chest.shift_click(i);
        bot.wait_ticks(3).await;
    }
    bot.wait_ticks(10).await;
    crate::trial::save(CHEST, listed(&chest.menu()?.slots()[..size]))?; // 自己拿的，下次不要當成被偷
    chest.close();
    bot.wait_ticks(5).await;
    println!("  身上有 {} 個 {what}", bot.menu()?.slots().iter().filter(|s| s.is_present() && s.kind().to_str().trim_start_matches("minecraft:") == what).map(|s| s.count()).sum::<i32>());
    Ok(())
}
/// 從家裡走到門外 3 格，門會關好
pub async fn leave(bot: &Client) -> Try {
    if crate::build::leave(bot).await? { return Ok(()); }
    let Some(h) = load() else { return Ok(()) };
    let d = see::block_at(bot.position()?) - h.0;
    if d.x.abs().max(d.z.abs()) > 1 || !(0..=1).contains(&d.y) { return Ok(()); }
    println!("出門");
    act::walk(bot, h.0).await?;
    let way = { let world = bot.world()?; let world = world.read(); exit(|p| world.get_block_state(p), h) };
    match way {
        Some((0, 1)) => {}
        Some((x, z)) => {
            // 門走不了，就從旁邊的牆挖出去，下次回家再補
            println!("        門口被拆不掉的東西堵住，從旁邊出去");
            for n in 1..=4 {
                let p = h.at(x * n, 0, z * n);
                for p in [p.up(1), p] { if !act::block(bot, p)?.is_collision_shape_empty() { act::break_block(bot, p).await?; } }
                act::walk(bot, p).await?;
            }
            return Ok(());
        }
        None => { mood::say(bot, Mood::Trapped); return Err("四面都被拆不掉的東西堵住，出不去".into()); }
    }
    act::walk(bot, h.at(0, 0, 1)).await?;
    swing(bot, h.door(), true).await?;
    for z in 2..=4 {
        guard(bot).await?;
        // 門口被堵住就挖開
        if z > 2 { for p in [h.at(0, 1, z), h.at(0, 0, z)] { if !act::block(bot, p)?.is_collision_shape_empty() && !holds(act::block(bot, p)?) { println!("        門口有東西，挖開"); act::break_block(bot, p).await?; } } }
        act::walk(bot, h.at(0, 0, z)).await?;
    }
    guard(bot).await?;
    act::walk(bot, h.at(0, 0, 4)).await?;
    swing(bot, h.door(), false).await?;
    println!("        門關好了");
    Ok(())
}
/// 從哪一邊出得去：門優先，不行就東西兩邊。北邊有家具，不走
fn exit(at: impl Fn(BlockPos) -> Option<BlockState>, h: Home) -> Option<(i32, i32)> {
    [(0, 1), (1, 0), (-1, 0)].into_iter().find(|&(x, z)| (1..=4).all(|n| [0, 1].iter().all(|&y| at(h.at(x * n, y, z * n)).is_none_or(|s| !act::solid(s) && !holds(s)))))
}
/// 開門或關門
pub async fn swing(bot: &Client, door: BlockPos, open: bool) -> Try {
    let now = || act::block(bot, door).map(|s| s.property::<azalea::block::properties::Open>());
    if now()?.is_none() { println!("        門不見了"); return Ok(()); }
    act::empty(bot); // 手上拿著方塊的話，點不到門會變成放方塊
    for _ in 0..4 {
        if now()? == Some(open) { return Ok(()); }
        println!("        門開著：{:?}，要變成 {open}，手上 {}", now()?, bot.get_held_item()?.kind().to_str());
        let center = door.center();
        act::face(bot, act::aim(bot, door, false)?.unwrap_or(center)).await?;
        bot.wait_ticks(2).await; // 等伺服器收到新的方向
        bot.block_interact(door);
        for _ in 0..20 {
            bot.wait_ticks(1).await;
            if now()? == Some(open) { return Ok(()); }
        }
    }
    Err("門開關不了".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::act::tests::flat;
    use azalea::Vec3;
    #[test]
    fn eats_to_heal() {
        assert!(peckish(39.7, 69.5, 17) && peckish(69.5, 69.5, 14));
        assert!(!peckish(39.7, 69.5, 18) && !peckish(65., 69.5, 17));
    }
    /// 平地、站在柱子上、靠著牆都不算在坑裡；四面都高兩格以上，或跳上去會撞頭才算
    #[test]
    fn climbs_only_out_of_a_real_pit() {
        let me = BlockPos::new(0, 64, 0);
        let land = |put: Vec<(i32, i32, i32)>, low: i32| move |p: BlockPos| Some(if p.y < low && (p.x, p.z) != (0, 0) || p.y < 64 && (p.x, p.z) == (0, 0) || put.contains(&(p.x, p.y, p.z)) { BlockKind::Stone } else { BlockKind::Air }.into());
        let ring = |ys: std::ops::Range<i32>| mc_self_learn::world::DIRS.iter().flat_map(|&(x, z)| ys.clone().map(move |y| (x, y, z))).collect::<Vec<_>>();
        assert!(!pit(land(vec![], 64), me), "平地");
        assert!(!pit(land(vec![], 53), me), "站在 11 格高的柱子上");
        assert!(!pit(land(ring(64..65), 64), me), "一格深跳得上去");
        assert!(pit(land(ring(64..66), 64), me), "兩格深");
        assert!(pit(land([ring(64..65), vec![(0, 66, 0)]].concat(), 64), me), "一格深但是頭頂有東西");
        let mut open = ring(64..67);
        open.retain(|p| (p.0, p.2) != (1, 0));
        assert!(!pit(land(open, 64), me), "有一面是空的");
    }
    /// 連續空手回來，三趟內四面都找過，不會又回到同一邊
    #[test]
    fn looks_for_trees_on_every_side() {
        let mut way = 0.;
        let mut seen = vec![way];
        for _ in 0..8 { way = turn(way, true); assert!(seen.iter().all(|s: &f64| (s - way).abs() > 5.), "{way} {seen:?}"); seen.push(way); }
        assert!((0. ..360.).contains(&turn(350., false)));
    }

    /// 照順序每一塊都貼得到，最後除了門以外都封住
    #[test]
    fn every_block_can_be_placed() {
        let h = Home(BlockPos::new(8, 70, 8));
        let mut put: Vec<(i32, i32, i32, BlockKind)> = vec![];
        let mut lay = |p: BlockPos, up: i32| {
            // 墊高的那幾塊也在
            let mut now = put.clone();
            for y in 0..up { now.push((0, y, 0, BlockKind::Dirt)); }
            let world = flat(&now);
            let eye = h.0.center_bottom() + Vec3::new(0., up as f64 + 1.62, 0.);
            assert!(act::grip(&world.1, eye, 4.5, p).is_some(), "{:?} 墊 {up} 格放不到", p - h.0);
            let d = p - h.0;
            put.push((d.x, d.y, d.z, BlockKind::Cobblestone));
        };
        for y in 0..2 { for p in h.wall(y) { lay(p, 0); } }
        for p in h.wall(2) { lay(p, 1); }
        for p in h.roof() { lay(p, 2); }
        lay(h.at(0, TALL, 0), 0);
        for p in [h.table(), h.door(), h.chest(), h.furnace(), h.torch()] { lay(p, 0); }
        assert_eq!(put.len(), 46 + 25 + 5);
        assert!(46 + 25 + 8 <= STONE as usize);
    }

    /// 蓋好以後，任何一塊被打掉都補得回來。照 raise 的順序做一遍
    #[test]
    fn any_block_can_be_repaired() {
        let h = Home(BlockPos::new(8, 70, 8));
        let top = h.at(0, TALL, 0);
        let whole: Vec<BlockPos> = (0..TALL).flat_map(|y| h.wall(y)).chain(h.roof()).chain([top]).collect();
        let sees = |gone: &[BlockPos], up: i32, p: BlockPos| {
            let mut put: Vec<_> = whole.iter().filter(|p| !gone.contains(p)).map(|&p| { let d = p - h.0; (d.x, d.y, d.z, BlockKind::Cobblestone) }).collect();
            for y in 0..up { put.push((0, y, 0, BlockKind::Dirt)); }
            act::grip(&flat(&put).1, h.0.center_bottom() + Vec3::new(0., up as f64 + 1.62, 0.), 4.5, p).is_some()
        };
        for &hit in &whole {
            let mut gone = vec![hit];
            // 要拆的那幾塊，站在地上要看得到
            for p in screens(h, hit) {
                let put: Vec<_> = whole.iter().filter(|p| !gone.contains(p)).map(|&p| { let d = p - h.0; (d.x, d.y, d.z, BlockKind::Cobblestone) }).collect();
                assert!(act::sight(&flat(&put).1, h.0.center_bottom() + Vec3::new(0., 1.62, 0.), 4.5, p, false).is_some(), "{:?} 要先拆 {:?}，看不到", hit - h.0, p - h.0);
                gone.push(p);
            }
            for y in 0..2 { for p in h.wall(y) { if gone.contains(&p) { assert!(sees(&gone, 0, p), "{:?} 的 {:?}", hit - h.0, p - h.0); gone.retain(|&q| q != p); } } }
            let high = |gone: &[BlockPos], y: i32| -> Vec<BlockPos> { h.wall(2).into_iter().chain(h.roof()).filter(|p| gone.contains(p) && p.y == h.0.y + y).collect() };
            if gone.iter().any(|&p| !screens(h, p).is_empty()) {
                for n in 1..=2 {
                    if n == 2 && high(&gone, TALL).is_empty() { break; }
                    if n == 2 && !gone.contains(&top) { gone.push(top); }
                    for p in high(&gone, 1 + n) { if sees(&gone, n, p) { gone.retain(|&q| q != p); } }
                }
            }
            while let Some(&p) = gone.iter().find(|&&p| p != top && sees(&gone, 0, p)) { gone.retain(|&q| q != p); }
            assert!(gone.is_empty() || gone == [top] && sees(&gone, 0, top), "{:?} 補不回來，剩 {:?}", hit - h.0, gone.iter().map(|&p| p - h.0).collect::<Vec<_>>());
        }
    }

    /// 完好的家不用補；被炸掉幾塊就只補那幾塊，門不算
    #[test]
    fn finds_the_damage() {
        let h = Home(BlockPos::new(0, 64, 0));
        let whole = |p: BlockPos| {
            let d = p - h.0;
            let inside = d.x.abs().max(d.z.abs()) < 2 && (0..TALL).contains(&d.y);
            if inside || p == h.door() || p == h.door().up(1) { BlockKind::Air } else { BlockKind::Cobblestone }
        };
        assert!(missing(|p| Some(whole(p).into()), h).is_empty());
        let hit = [h.at(2, 1, 0), h.at(1, TALL, 1), h.at(0, -1, 0), h.at(0, TALL, 0)];
        let mut got = missing(|p| Some(if hit.contains(&p) { BlockKind::Air } else { whole(p) }.into()), h);
        got.sort_by_key(|p| hit.iter().position(|h| h == p));
        assert_eq!(got, hit);
        assert!(missing(|_| None, h).is_empty(), "沒載入的不能當成壞掉");
    }

    /// 屋頂上面被加高、牆被換掉都看得出來，樹葉和離很遠的東西不算
    #[test]
    fn notices_a_new_look() {
        let h = Home(BlockPos::new(0, 64, 0));
        let roof = h.0.y + TALL;
        let world = |p: BlockPos| {
            let d = p - h.0;
            if d.y > TALL || d.x.abs().max(d.z.abs()) < 2 && d.y < TALL { BlockKind::Air } else { BlockKind::Cobblestone }
        };
        assert_eq!(looks(|p| Some(world(p).into()), h), (0, 0));
        assert_eq!(looks(|p| Some(if p.x == 1 && p.z == 0 && (roof + 1..=roof + 9).contains(&p.y) { BlockKind::Cobblestone } else { world(p) }.into()), h), (9, 0));
        assert_eq!(looks(|p| Some(if p.y == roof + 1 { BlockKind::OakLeaves } else if p.y == roof + 5 { BlockKind::Stone } else { world(p) }.into()), h), (0, 0));
        assert_eq!(looks(|p| Some(if p == h.at(2, 1, 0) { BlockKind::GoldBlock } else { world(p) }.into()), h), (0, 1));
    }

    /// 門口被基岩堵住就換邊走，全堵住才出不去
    #[test]
    fn finds_another_way_out() {
        let h = Home(BlockPos::new(0, 64, 0));
        let with = |bad: &[BlockPos]| exit(|p| Some(if bad.contains(&p) { BlockKind::Bedrock } else { BlockKind::Cobblestone }.into()), h);
        assert_eq!(with(&[h.at(0, 2, 2)]), Some((0, 1)), "頭上的不擋路");
        assert_eq!(with(&[h.at(0, 1, 3)]), Some((1, 0)));
        assert_eq!(with(&[h.at(0, 0, 1), h.at(1, 0, 0)]), Some((-1, 0)));
        assert_eq!(with(&[h.at(0, 0, 1), h.at(1, 0, 0), h.at(-2, 1, 0)]), None);
        assert!(act::solid(BlockKind::Bedrock.into()) && !act::solid(BlockKind::Obsidian.into()) && !act::solid(BlockKind::Air.into()));
    }

    /// 認得出屋裡多出來的東西，擋路的先清；自己的家具不算
    #[test]
    fn notices_strangers() {
        let h = Home(BlockPos::new(0, 64, 0));
        let own = |p: BlockPos| if p == h.chest() { BlockKind::Chest } else if p == h.table() { BlockKind::CraftingTable } else if p == h.furnace() { BlockKind::Furnace } else if p == h.torch() { BlockKind::Torch } else { BlockKind::Air };
        assert!(strangers(|p| Some(own(p).into()), h).is_empty());
        let put = [(h.at(0, 0, 1), BlockKind::Obsidian), (h.at(-1, 0, 1), BlockKind::Tnt)];
        let got = strangers(|p| Some(put.iter().find(|x| x.0 == p).map_or(own(p), |x| x.1).into()), h);
        assert_eq!(got, put.map(|p| p.0));
        assert!(holds(BlockKind::Chest.into()) && !holds(BlockKind::Tnt.into()));
        assert_eq!(changed("20 diorite\n1 神話 錘\n", "5 diorite\n3 tnt\n"), ["少了 diorite×15", "少了 神話 錘×1", "多了 tnt×3"]);
        assert!(changed("1 a\n", "1 a\n").is_empty());
    }

    /// 選離別人家遠的平地，不選有水或有洞的
    #[test]
    fn finds_flat_ground() {
        let home = BlockPos::new(6, 0, 0);
        let at = |p: BlockPos| Some(if p == home { BlockKind::OakPlanks } else if p.y >= 0 { BlockKind::Air } else if p.x < -8 { BlockKind::Water } else { BlockKind::GrassBlock }.into());
        let h = site(at, &Fence::default(), BlockPos::new(0, 0, 0)).unwrap();
        assert!(h.0.y == 0 && !see::close(h.0, &[home]) && h.0.x - 2 >= -8, "{h:?}");
        assert!(site(|p| Some(if p.y >= 0 { BlockKind::Air } else { BlockKind::Water }.into()), &Fence::default(), BlockPos::new(0, 0, 0)).is_none());
    }

    #[test]
    fn keeps_what_it_needs() {
        use ItemKind::*;
        assert!([Mace, IronSword, IronPickaxe, Cobblestone, Bread, Torch, IronChestplate, Potion, Bow, Shears].into_iter().all(keep));
        assert!([Granite, LeafLitter, WrittenBook, Diorite].into_iter().all(|k| !keep(k)));
    }
}
