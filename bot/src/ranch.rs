//! 養動物：用飼料把附近的動物引進柵欄，兩隻以上就餵食讓牠們生小的，養多了又缺吃的才拿一隻來吃。
//! 只在裝備齊、沒有怪物的時候做。別人家旁邊的動物不碰
use crate::{act::{self, Try}, build, go, home, see::{self, Fence}};
use azalea::ecs::query::{Or, With};
use azalea::entity::{EntityKindComponent, metadata as is};
use azalea::physics::collision::BlockWithShape;
use azalea::{BlockPos, EntityRef, prelude::*};
use azalea::registry::builtin::{EntityKind, ItemKind};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

/// 離柵欄多遠以內的動物才去引
const REACH: i32 = 100;
/// 離柵欄這麼近才看得到裡面有幾隻
const NEAR: i32 = 32;
/// 一格柵欄最多養幾隻大的
const FULL: usize = 6;
/// 養到幾隻大的，缺吃的時候才拿一隻
const SPARE: usize = 4;
/// 餵過以後隔多久再餵，動物自己也要休息 5 分鐘
const REST: u32 = 6_600;

/// 吃什麼會跟著走、會生小的
fn feed(k: EntityKind) -> Option<ItemKind> {
    match k {
        EntityKind::Cow | EntityKind::Sheep => Some(ItemKind::Wheat),
        EntityKind::Pig => Some(ItemKind::Carrot),
        EntityKind::Chicken => Some(ItemKind::WheatSeeds),
        _ => None,
    }
}

/// 柵欄的一格，從門那格算：門在北邊正中間，裡面 5 格寬 7 格深。後面的數字是門外的地比門高幾格
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pen(BlockPos, i32);
impl Pen {
    /// 看四周的地形決定能不能用。蓋在斜坡上的話，門外的地可能高一格；裡面的地比門高，柵欄就關不住動物，不用
    fn new(gate: BlockPos, clear: impl Fn(BlockPos) -> bool) -> Option<Pen> {
        if !(1..=6).all(|z| clear(gate.south(z)) && clear(gate.south(z).up(1))) { return None; }
        (0..=1).find(|&y| (0..2).all(|h| clear(gate.north(1).up(y + h)))).map(|y| Pen(gate, y))
    }
    fn holds(&self, p: BlockPos) -> bool { let d = p - self.0; d.x.abs() <= 2 && (1..=7).contains(&d.z) && (-1..=2).contains(&d.y) }
    /// 門外、門內、最裡面
    fn out(&self) -> BlockPos { self.0.north(1).up(self.1) }
    fn step(&self) -> BlockPos { self.0.south(1) }
    fn deep(&self) -> BlockPos { self.0.south(6) }
}

#[derive(Debug, PartialEq)]
enum Job {
    /// 拿第幾格的一隻，來吃或賣
    Cull(usize),
    /// 剪第幾格的羊毛
    Shear(usize),
    /// 餵第幾格的兩隻
    Breed(usize),
    /// 引一隻這種的進第幾格
    Lead(usize, EntityKind),
}
/// 接下來做什麼。wool 是哪一格的羊可以剪，hides 是缺皮革。pens 是每一格裡大的是什麼，ready 是可以再餵了沒，wild 是外面的，近的在前
fn decide(pens: &[Vec<EntityKind>], ready: &[bool], wild: &[EntityKind], feeds: impl Fn(EntityKind) -> i32, hungry: bool, trade: bool, wool: Option<usize>) -> Option<Job> {
    if hungry && let Some(i) = pens.iter().position(|p| p.len() >= SPARE) { return Some(Job::Cull(i)); }
    // 養滿了才拿一隻去賣，剩下的會再生。牛還有皮革可以拿
    if trade && let Some(i) = pens.iter().position(|p| p.len() >= FULL) { return Some(Job::Cull(i)); }
    if let Some(i) = wool { return Some(Job::Shear(i)); }
    let pair = |p: &Vec<EntityKind>| p.len() >= 2 && p.len() < FULL && p.iter().filter(|&&k| k == p[0]).count() >= 2 && feeds(p[0]) >= 2;
    if let Some(i) = (0..pens.len()).find(|&i| ready[i] && pair(&pens[i])) { return Some(Job::Breed(i)); }
    (0..pens.len()).filter(|&i| pens[i].len() < 2).find_map(|i| {
        // 一格只養一種，兩格養不一樣的
        let fits = |k: EntityKind| match pens[i].first() { Some(&f) => k == f, None => !pens.iter().any(|p| p.first() == Some(&k)) };
        wild.iter().find(|&&k| fits(k) && feeds(k) >= 1).map(|&k| Job::Lead(i, k))
    })
}

/// p 在不在哪一格柵欄裡。gates 是每一格的門
pub fn penned(gates: &[BlockPos], p: BlockPos) -> bool { gates.iter().any(|&g| Pen(g, 0).holds(p)) }
/// 離柵欄夠近，會去引進來養的
pub fn local(gates: &[BlockPos], p: BlockPos) -> bool { gates.first().is_some_and(|&g| far(g, p) <= REACH) }
/// 柵欄裡現在有什麼、各幾隻，小的也算。給畫面看的
pub fn kept(bot: &Client) -> azalea::Result<Vec<(String, usize)>> {
    let pens = build::gates(bot)?;
    if pens.is_empty() { return Ok(vec![]); }
    let mut all = std::collections::BTreeMap::new();
    for e in see::near::<Or<(With<is::Cow>, With<is::Pig>, With<is::Sheep>, With<is::Chicken>)>>(bot)? {
        let (Some(k), Ok(p)) = (e.get_component::<EntityKindComponent>().map(|k| **k), e.position()) else { continue };
        if pens.iter().any(|&g| Pen(g, 0).holds(see::block_at(p))) { *all.entry(k.to_str().trim_start_matches("minecraft:").to_string()).or_insert(0) += 1; }
    }
    Ok(all.into_iter().collect())
}
/// 這一場養動物的進度
#[derive(Default)]
pub struct Rancher { next: u32, fed: [u32; 2], /** 上次在近處看到每一格裡有什麼 */ seen: Option<Vec<Vec<EntityKind>>> }
impl Rancher {
    /// 有事做就做一件。回傳有沒有做
    pub async fn step(&mut self, bot: &Client, fence: &Fence, now: u32) -> Try<bool> {
        if now < self.next { return Ok(false); }
        self.next = now + 1200;
        let pens: Vec<Pen> = {
            let gates = build::gates(bot)?;
            let world = bot.world()?;
            let world = world.read();
            gates.into_iter().filter_map(|g| Pen::new(g, |p| world.get_block_state(p).is_some_and(|s| see::solid(s).is_none()))).take(2).collect()
        };
        let me = see::block_at(bot.position()?);
        if pens.is_empty() || far(me, pens[0].0) > REACH { return Ok(false); }
        let all: Vec<(EntityRef, EntityKind, BlockPos)> = see::animals(bot)?.into_iter().filter_map(|e| { let k = **e.get_component::<EntityKindComponent>()?; let p = see::block_at(e.position().ok()?); Some((e, k, p)) }).collect();
        let inside: Vec<Vec<EntityKind>> = pens.iter().map(|p| all.iter().filter(|a| p.holds(a.2)).map(|a| a.1).collect()).collect();
        // 離太遠看不到柵欄裡面，不能當成 0 隻，用上次在近處看到的。真的發生過：在 100 格外以為雞不見了，又去引別的
        let inside = if far(me, pens[0].0) <= NEAR { self.seen = Some(inside.clone()); inside } else {
            match &self.seen { Some(s) if s.len() == pens.len() => s.clone(), _ => return Ok(false) }
        };
        let built = { let world = bot.world()?; let world = world.read(); let land = build::land();
            let mut b = vec![];
            for a in all.iter().filter(|a| far(a.2, pens[0].0) <= REACH) { b.extend(see::theirs(see::buildings(|p| world.get_block_state(p), a.2, 0, &fence.farms), fence)); }
            b.retain(|p| !land.as_ref().is_some_and(|l| l.holds(*p)));
            b };
        let wild: Vec<&(EntityRef, EntityKind, BlockPos)> = all.iter().filter(|a| !pens.iter().any(|p| p.holds(a.2)) && far(a.2, pens[0].0) <= REACH && (a.2.y - pens[0].0.y).abs() <= 12 && !see::close(a.2, &built)).collect();
        let ready: Vec<bool> = (0..pens.len()).map(|i| now >= self.fed[i]).collect();
        let feeds = |k| feed(k).and_then(|f| act::count(bot, &f.into()).ok()).unwrap_or(0);
        let short = |k: &str| k.parse::<ItemKind>().is_ok_and(|k| crate::stock::WANT.lock().unwrap().contains(&k));
        let fleece: Vec<EntityRef> = if short("white_wool") && act::count(bot, &ItemKind::Shears.into())? > 0 { crate::forage::woolly(bot)? } else { vec![] };
        let shaggy = |i: usize| -> Vec<&EntityRef> { fleece.iter().filter(|e| e.position().is_ok_and(|p| pens[i].holds(see::block_at(p)))).collect() };
        let wool = (0..pens.len()).find(|&i| !shaggy(i).is_empty());
        let Some(job) = decide(&inside, &ready, &wild.iter().map(|a| a.1).collect::<Vec<_>>(), feeds, !act::has_food(bot), crate::coin::saving() || short("leather"), wool) else { return Ok(false) };
        let begin = crate::TICKS.load(Relaxed);
        act::halt(bot, me).await?;
        let (i, what) = match &job { Job::Cull(i) => (*i, "拿一隻來吃或賣"), Job::Shear(i) => (*i, "剪羊毛"), Job::Breed(i) => (*i, "餵牠們生小的"), Job::Lead(i, _) => (*i, "引進柵欄") };
        println!("        養動物：{what}，第 {} 格現在有 {} 隻", i + 1, inside[i].len());
        let pen = pens[i];
        let work = async {
            match &job {
                Job::Lead(_, k) => { let a = wild.iter().find(|a| a.1 == *k).ok_or("動物走了")?; go::HOLD.store(true, Relaxed); lead(bot, fence, pen, &a.0, feed(*k).ok_or("不知道牠吃什麼")?).await }
                Job::Shear(i) => { enter(bot, fence, pen).await?; for s in shaggy(*i) { crate::forage::shear(bot, fence, s).await?; } Ok(()) }
                Job::Breed(_) => {
                    let two: Vec<_> = all.iter().filter(|a| pen.holds(a.2) && a.1 == inside[i][0]).take(2).collect();
                    enter(bot, fence, pen).await?;
                    for a in two { give(bot, fence, &a.0, feed(a.1).ok_or("不知道牠吃什麼")?).await?; }
                    Ok(())
                }
                Job::Cull(_) => { enter(bot, fence, pen).await?; let a = all.iter().find(|a| pen.holds(a.2)).ok_or("動物走了")?; act::hunt(bot, fence, see::block_at(a.0.position()?)).await }
            }
        };
        let mut did = tokio::time::timeout(Duration::from_secs(if matches!(job, Job::Lead(..)) { 240 } else { 90 }), work).await.unwrap_or_else(|_| Err("時間到了還沒做完".into()));
        go::HOLD.store(false, Relaxed);
        // 不管成不成，人要出來，門要關好
        let shut = leave(bot, fence, pen).await;
        if matches!(job, Job::Lead(..)) && let Err(e) = build::shut(bot, fence).await { println!("        外圍的門沒關好：{e}"); }
        // 門關好了再看一次，牠還在裡面才算
        if let (Job::Lead(_, k), true) = (&job, did.is_ok()) {
            bot.wait_ticks(20).await;
            let n = see::animals(bot)?.into_iter().filter(|e| e.get_component::<EntityKindComponent>().is_some_and(|c| **c == *k) && e.position().is_ok_and(|p| pen.holds(see::block_at(p)))).count();
            println!("        柵欄裡現在有 {n} 隻");
            if n > inside[i].len() { if let Some(s) = &mut self.seen { s[i].push(*k); } }
            if n <= inside[i].len() { did = Err("牠又跑出來了".into()); }
        }
        // 從做完的時候開始數。帶一隻動物可能要 4 分鐘，從開始數的話，失敗了馬上又會再試
        let now = now + (crate::TICKS.load(Relaxed) - begin);
        if did.is_ok() { self.next = now + 200; if matches!(job, Job::Breed(_)) { self.fed[i] = now + REST; } } else { self.next = now + 2400; }
        println!("        養動物：{}", match (&did, &shut) { (Err(e), _) => format!("沒做成，{e}"), (_, Err(e)) => format!("門沒關好，{e}"), _ => "做好了".into() });
        Ok(true)
    }
}
fn far(a: BlockPos, b: BlockPos) -> i32 { (a.x - b.x).abs().max((a.z - b.z).abs()) }
fn calm(bot: &Client) -> Try { if see::look(bot, &Fence::default())?.foes.is_empty() { Ok(()) } else { Err("有怪物，先不管動物".into()) } }

/// 半路的落腳處：起點和終點都在外圍籬笆同一邊的話，它也要在那一邊。
/// 真的發生過：出了北門要去西邊的樹，半路那點在籬笆裡面，又開門走回去，來回了兩分鐘
fn aside(inside: impl Fn(BlockPos) -> bool, me: BlockPos, to: BlockPos, mid: BlockPos) -> bool { inside(me) != inside(to) || inside(mid) == inside(me) }
/// 看得到目的地卻沒有路，已經亂試了幾段。真的發生過：目的地在田裡面走不進去，來回走了 40 段
static BLIND: std::sync::Mutex<(BlockPos, u32)> = std::sync::Mutex::new((BlockPos::new(0, 0, 0), 0));
const TRIES: u32 = 8;
/// 再亂試一段。去別的地方就重新數，試太多次是 false
fn grope(b: &mut (BlockPos, u32), to: BlockPos) -> bool { *b = if b.0 == to { (to, b.1 + 1) } else { (to, 1) }; if b.1 > TRIES { b.1 = 0; false } else { true } }
/// 往 to 走幾步。太遠的話一次找不到路，先往那邊的半路走，正前方不通就偏一點
pub async fn toward(bot: &Client, fence: &Fence, to: BlockPos, most: usize, by: i32) -> Try {
    let me = see::block_at(bot.position()?);
    // 有路，可是這一步走不動：記著為什麼，等一下只再試兩個方向，不要每個方向都試。真的發生過：在門口試了 65 秒，還說成找不到路
    let mut stiff = None;
    if far(me, to) <= 20 { match go::hop_by(bot, fence, to, most, by).await { Ok(()) => return Ok(()), Err(e) => stiff = Some(e.to_string()).filter(|e| e != "找不到路") } }
    // 看整片地圖找一條完整的路，繞得過城牆。沒有的話，多半是那邊還沒載入，才一段一段試
    if go::hop_wide(bot, fence, to, most, by).await? { BLIND.lock().unwrap().1 = 0; return Ok(()); }
    let lost = || format!("從 {} {} {} 到 {} {} {} {}", me.x, me.y, me.z, to.x, to.y, to.z, stiff.as_deref().unwrap_or("找不到路"));
    let mut turns = if stiff.is_some() { 2 } else { usize::MAX };
    if bot.world()?.read().get_block_state(to).is_some() && !grope(&mut BLIND.lock().unwrap(), to) { return Err(lost().into()); }
    let long = if far(me, to) <= 20 { 7. } else { 14. };
    let turn = ((to.z - me.z) as f64).atan2((to.x - me.x) as f64);
    // 小屋裡面不當半路的落腳處；人就在小屋裡、別的都走不通才開小屋的門
    for (huts, off) in [false, true].into_iter().flat_map(|h| [0., 30., -30., 60., -60., 90., -90.].map(|o| (h, o))) {
        let (a, b) = ((turn + f64::to_radians(off)).cos() * long, (turn + f64::to_radians(off)).sin() * long);
        let mid = {
            let world = bot.world()?;
            let world = world.read();
            let clear = |p: BlockPos| world.get_block_state(p).is_some_and(|s| see::solid(s).is_none());
            let firm = |p: BlockPos| world.get_block_state(p).is_some_and(|s| s.is_collision_shape_full());
            (0..=8).flat_map(|n| [n, -n]).map(|y| me + BlockPos::new(a.round() as i32, y, b.round() as i32)).find(|&p| clear(p) && clear(p.up(1)) && firm(p.down(1)))
        }.filter(|&m| aside(crate::build::enclosed, me, to, m));
        if let Some(mid) = mid { if turns == 0 { break; } turns -= 1; if go::hop_mid(bot, fence, mid, most, huts).await.is_ok() { return Ok(()); } }
    }
    Err(lost().into())
}
/// 走到 to，一次幾步。wary 是看到怪物就停；要出來關門的時候不能停，不然門會一直開著
async fn walk(bot: &Client, fence: &Fence, to: BlockPos, wary: bool) -> Try {
    for _ in 0..40 {
        if see::block_at(bot.position()?) == to { return Ok(()); }
        if wary { calm(bot)?; }
        toward(bot, fence, to, 4, 0).await?;
    }
    Err("走不到".into())
}
/// 進去，把門關上
async fn enter(bot: &Client, fence: &Fence, pen: Pen) -> Try {
    walk(bot, fence, pen.out(), true).await?;
    home::swing(bot, pen.0, true).await?;
    walk(bot, fence, pen.step().south(1), true).await?;
    home::swing(bot, pen.0, false).await
}
/// 在裡面就先出來，再把門關上。手上不能拿飼料，不然動物會跟出來
async fn leave(bot: &Client, fence: &Fence, pen: Pen) -> Try {
    act::empty(bot);
    let open = || act::block(bot, pen.0).map(|s| s.property::<azalea::block::properties::Open>() == Some(true));
    let me = see::block_at(bot.position()?);
    if pen.holds(me) || me == pen.0 {
        if !open()? { walk(bot, fence, pen.step(), false).await?; home::swing(bot, pen.0, true).await?; }
        // 被動物擋住或被打退，就等一下再走
        for _ in 0..12 { if see::block_at(bot.position()?) == pen.out() { break; } if go::hop(bot, fence, pen.out(), 4).await.is_err() { bot.wait_ticks(10).await; } }
        if pen.holds(see::block_at(bot.position()?)) { return Err("還在柵欄裡，出不來".into()); }
    }
    if open()? {
        if far(see::block_at(bot.position()?), pen.0) > 2 { walk(bot, fence, pen.out(), false).await?; }
        home::swing(bot, pen.0, false).await?;
    }
    Ok(())
}
/// 走到動物旁邊
pub async fn near(bot: &Client, fence: &Fence, a: &EntityRef) -> Try {
    for _ in 0..80 {
        let at = a.position().map_err(|_| "動物不見了")?;
        if at.distance_to(bot.position()?) < 2.6 { return Ok(()); }
        calm(bot)?;
        let gap = far(see::block_at(at), see::block_at(bot.position()?));
        toward(bot, fence, see::block_at(at), if gap > 8 { 6 } else { 2 }, 1).await?;
    }
    Err("追不上動物".into())
}
/// 餵一隻
pub async fn give(bot: &Client, fence: &Fence, a: &EntityRef, food: ItemKind) -> Try {
    near(bot, fence, a).await?;
    let had = act::count(bot, &food.into())?;
    bot.hold(food)?;
    for _ in 0..3 {
        let at = a.position().map_err(|_| "動物不見了")?;
        act::face(bot, at.up(0.5)).await?;
        a.interact();
        for _ in 0..10 { bot.wait_ticks(1).await; if act::count(bot, &food.into())? < had { return Ok(()); } }
    }
    Err("牠不吃".into())
}
/// 拿著飼料走在前面，把牠引進去。牠沒跟上就等，等不到就回頭找
async fn lead(bot: &Client, fence: &Fence, pen: Pen, a: &EntityRef, food: ItemKind) -> Try {
    near(bot, fence, a).await?;
    for (to, open) in [(pen.out(), true), (pen.deep(), false)] {
        bot.hold(food)?;
        while see::block_at(bot.position()?) != to {
            calm(bot)?;
            let gap = || -> Try<f64> { Ok(a.position().map_err(|_| "動物不見了")?.distance_to(bot.position()?)) };
            for _ in 0..80 { if gap()? < 4. { break; } bot.wait_ticks(1).await; }
            if gap()? > 7. { near(bot, fence, a).await?; bot.hold(food)?; continue; }
            bot.hold(food)?; // 開過外圍的門，手會空著
            toward(bot, fence, to, 2, 0).await?;
        }
        if open { home::swing(bot, pen.0, true).await?; }
    }
    for _ in 0..200 {
        // 要離門夠遠，不然開門出去的時候牠會跟著跑掉，真的發生過
        if a.position().is_ok_and(|p| { let p = see::block_at(p); pen.holds(p) && p.z - pen.0.z >= 4 }) { return Ok(()); }
        bot.wait_ticks(1).await;
    }
    Err("牠沒跟進來".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use EntityKind::*;

    /// 出了北門往西走，半路的點不能又回到籬笆裡面；要進出籬笆的時候不管
    #[test]
    fn stays_on_its_side_of_the_fence() {
        // 看得到目的地卻沒有路，亂試 8 段就停；換一個目的地重新數
        let (a, b, mut n) = (BlockPos::new(1, 64, 1), BlockPos::new(9, 64, 9), (BlockPos::new(0, 0, 0), 0));
        assert!((0..TRIES).all(|_| grope(&mut n, a)) && !grope(&mut n, a), "同一個地方最多 {TRIES} 段");
        assert!((0..TRIES - 1).all(|_| grope(&mut n, a)) && (0..TRIES).all(|_| grope(&mut n, b)), "換地方要重新數");
        let inside = |p: BlockPos| (-313..=-274).contains(&p.x) && (-56..=-15).contains(&p.z);
        let (out, tree) = (BlockPos::new(-294, 64, -57), BlockPos::new(-331, 64, -52));
        assert!(!aside(inside, out, tree, BlockPos::new(-308, 64, -55)));
        assert!(aside(inside, out, tree, BlockPos::new(-307, 64, -62)));
        let home = BlockPos::new(-294, 64, -44);
        assert!(aside(inside, home, tree, BlockPos::new(-308, 64, -47)) && aside(inside, home, tree, out));
        assert!(!aside(inside, home, BlockPos::new(-300, 64, -20), out));
    }
    /// 先引兩隻一樣的，再餵；養多了又餓才吃；沒有飼料就什麼都不做
    #[test]
    fn decides_in_order() {
        let some = |_| 5;
        assert_eq!(decide(&[vec![], vec![]], &[true; 2], &[Chicken, Cow], some, false, false, None), Some(Job::Lead(0, Chicken)));
        assert_eq!(decide(&[vec![Chicken], vec![]], &[true; 2], &[Cow, Chicken], some, false, false, None), Some(Job::Lead(0, Chicken)), "先湊一對");
        assert_eq!(decide(&[vec![Chicken; 2], vec![]], &[true; 2], &[Chicken, Cow], some, false, false, None), Some(Job::Breed(0)));
        assert_eq!(decide(&[vec![Chicken; 2], vec![]], &[false; 2], &[Chicken, Cow], some, false, false, None), Some(Job::Lead(1, Cow)), "另一格養別種");
        assert_eq!(decide(&[vec![Chicken; 4], vec![]], &[true; 2], &[], some, true, false, None), Some(Job::Cull(0)));
        assert_eq!(decide(&[vec![Chicken; 3], vec![]], &[false; 2], &[], some, true, false, None), None, "太少不吃");
        assert_eq!(decide(&[vec![Chicken; FULL], vec![]], &[true; 2], &[], some, false, false, None), None, "滿了不再生");
        assert_eq!(decide(&[vec![], vec![]], &[true; 2], &[Chicken, Cow], |_| 0, false, false, None), None);
        assert_eq!(decide(&[vec![], vec![]], &[true; 2], &[Cow, Chicken], |k| (k == Chicken) as i32, false, false, None), Some(Job::Lead(0, Chicken)), "只有種子就引雞");
        assert_eq!(decide(&[vec![Cow; FULL], vec![]], &[true; 2], &[], some, false, true, None), Some(Job::Cull(0)), "缺皮革");
        assert_eq!(decide(&[vec![Cow; FULL - 1], vec![]], &[true; 2], &[], some, false, true, None), Some(Job::Breed(0)), "沒養滿就先生小的");
        assert_eq!(decide(&[vec![Sheep; 2], vec![]], &[true; 2], &[], some, false, false, Some(0)), Some(Job::Shear(0)));
    }
    #[test]
    fn knows_the_inside() {
        let pen = Pen(BlockPos::new(-308, 64, -28), 0);
        assert!(pen.holds(pen.step()) && pen.holds(pen.deep()) && pen.holds(BlockPos::new(-310, 64, -21)));
        assert!(!pen.holds(pen.0) && !pen.holds(pen.out()) && !pen.holds(BlockPos::new(-305, 64, -25)) && !pen.holds(BlockPos::new(-308, 64, -20)));
    }
    /// 真的發生過：門外的土比門高一格，牠以為門口在土裡，一直在門口跳
    #[test]
    fn stands_on_the_slope() {
        let gate = BlockPos::new(-308, 64, -28);
        let slope = |p: BlockPos| p.y >= if p.z < gate.z { 65 } else { 64 };
        assert_eq!(Pen::new(gate, slope).unwrap().out(), BlockPos::new(-308, 65, -29));
        assert_eq!(Pen::new(gate, |p: BlockPos| p.y >= 64).unwrap().out(), BlockPos::new(-308, 64, -29));
        assert!(Pen::new(gate, |p: BlockPos| p.y >= 65).is_none(), "裡面的地比門高，關不住");
        assert!(Pen::new(gate, |p: BlockPos| p.y >= if p.z < gate.z { 66 } else { 64 }).is_none(), "門外太高");
    }
}
