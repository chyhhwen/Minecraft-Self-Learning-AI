//! 養動物：用飼料把附近的動物引進柵欄，兩隻以上就餵食讓牠們生小的，養多了又缺吃的才拿一隻來吃。
//! 只在裝備齊、沒有怪物的時候做。別人家旁邊的動物不碰
use crate::{act::{self, Try}, build, go, home, see::{self, Fence}};
use azalea::entity::EntityKindComponent;
use azalea::{BlockPos, EntityRef, prelude::*};
use azalea::registry::builtin::{EntityKind, ItemKind};
use std::time::Duration;

/// 離柵欄多遠以內的動物才去引
const REACH: i32 = 40;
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

/// 柵欄的一格，從門那格算：門在北邊正中間，裡面 5 格寬 7 格深
#[derive(Clone, Copy)]
struct Pen(BlockPos);
impl Pen {
    fn holds(&self, p: BlockPos) -> bool { let d = p - self.0; d.x.abs() <= 2 && (1..=7).contains(&d.z) && (-1..=2).contains(&d.y) }
    /// 門外、門內、最裡面
    fn out(&self) -> BlockPos { self.0.north(1) }
    fn step(&self) -> BlockPos { self.0.south(1) }
    fn deep(&self) -> BlockPos { self.0.south(6) }
}

#[derive(Debug, PartialEq)]
enum Job {
    /// 拿第幾格的一隻來吃
    Cull(usize),
    /// 餵第幾格的兩隻
    Breed(usize),
    /// 引一隻這種的進第幾格
    Lead(usize, EntityKind),
}
/// 接下來做什麼。pens 是每一格裡大的是什麼，ready 是可以再餵了沒，wild 是外面的，近的在前
fn decide(pens: &[Vec<EntityKind>], ready: &[bool], wild: &[EntityKind], feeds: impl Fn(EntityKind) -> i32, hungry: bool) -> Option<Job> {
    if hungry && let Some(i) = pens.iter().position(|p| p.len() >= SPARE) { return Some(Job::Cull(i)); }
    let pair = |p: &Vec<EntityKind>| p.len() >= 2 && p.len() < FULL && p.iter().filter(|&&k| k == p[0]).count() >= 2 && feeds(p[0]) >= 2;
    if let Some(i) = (0..pens.len()).find(|&i| ready[i] && pair(&pens[i])) { return Some(Job::Breed(i)); }
    (0..pens.len()).filter(|&i| pens[i].len() < 2).find_map(|i| {
        // 一格只養一種，兩格養不一樣的
        let fits = |k: EntityKind| match pens[i].first() { Some(&f) => k == f, None => !pens.iter().any(|p| p.first() == Some(&k)) };
        wild.iter().find(|&&k| fits(k) && feeds(k) >= 1).map(|&k| Job::Lead(i, k))
    })
}

/// 這一場養動物的進度
#[derive(Default)]
pub struct Rancher { next: u32, fed: [u32; 2] }
impl Rancher {
    /// 有事做就做一件。回傳有沒有做
    pub async fn step(&mut self, bot: &Client, fence: &Fence, now: u32) -> Try<bool> {
        if now < self.next { return Ok(false); }
        self.next = now + 1200;
        let pens: Vec<Pen> = build::gates(bot)?.into_iter().take(2).map(Pen).collect();
        let me = see::block_at(bot.position()?);
        if pens.is_empty() || far(me, pens[0].0) > REACH { return Ok(false); }
        let all: Vec<(EntityRef, EntityKind, BlockPos)> = see::animals(bot)?.into_iter().filter_map(|e| { let k = **e.get_component::<EntityKindComponent>()?; let p = see::block_at(e.position().ok()?); Some((e, k, p)) }).collect();
        let inside: Vec<Vec<EntityKind>> = pens.iter().map(|p| all.iter().filter(|a| p.holds(a.2)).map(|a| a.1).collect()).collect();
        let built = { let world = bot.world()?; let world = world.read(); let land = build::land();
            let mut b = vec![];
            for a in all.iter().filter(|a| far(a.2, pens[0].0) <= REACH) { b.extend(see::theirs(see::buildings(|p| world.get_block_state(p), a.2, 0, &fence.farms), fence)); }
            b.retain(|p| !land.as_ref().is_some_and(|l| l.holds(*p)));
            b };
        let wild: Vec<&(EntityRef, EntityKind, BlockPos)> = all.iter().filter(|a| !pens.iter().any(|p| p.holds(a.2)) && far(a.2, pens[0].0) <= REACH && (a.2.y - pens[0].0.y).abs() <= 6 && !see::close(a.2, &built)).collect();
        let ready: Vec<bool> = (0..pens.len()).map(|i| now >= self.fed[i]).collect();
        let feeds = |k| feed(k).and_then(|f| act::count(bot, &f.into()).ok()).unwrap_or(0);
        let Some(job) = decide(&inside, &ready, &wild.iter().map(|a| a.1).collect::<Vec<_>>(), feeds, !act::has_food(bot)) else { return Ok(false) };
        act::halt(bot, me).await?;
        let (i, what) = match &job { Job::Cull(i) => (*i, "拿一隻來吃"), Job::Breed(i) => (*i, "餵牠們生小的"), Job::Lead(i, _) => (*i, "引進柵欄") };
        println!("        養動物：{what}，第 {} 格現在有 {} 隻", i + 1, inside[i].len());
        let pen = pens[i];
        let work = async {
            match &job {
                Job::Lead(_, k) => { let a = wild.iter().find(|a| a.1 == *k).ok_or("動物走了")?; lead(bot, fence, pen, &a.0, feed(*k).ok_or("不知道牠吃什麼")?).await }
                Job::Breed(_) => {
                    let two: Vec<_> = all.iter().filter(|a| pen.holds(a.2) && a.1 == inside[i][0]).take(2).collect();
                    enter(bot, fence, pen).await?;
                    for a in two { give(bot, fence, &a.0, feed(a.1).ok_or("不知道牠吃什麼")?).await?; }
                    Ok(())
                }
                Job::Cull(_) => { enter(bot, fence, pen).await?; let a = all.iter().find(|a| pen.holds(a.2)).ok_or("動物走了")?; act::hunt(bot, fence, see::block_at(a.0.position()?)).await }
            }
        };
        let did = tokio::time::timeout(Duration::from_secs(90), work).await.unwrap_or_else(|_| Err("90 秒內沒做完".into()));
        // 不管成不成，人要出來，門要關好
        let shut = leave(bot, fence, pen).await;
        if did.is_ok() { self.next = now + 200; if matches!(job, Job::Breed(_)) { self.fed[i] = now + REST; } } else { self.next = now + 2400; }
        println!("        養動物：{}", match (&did, &shut) { (Err(e), _) => format!("沒做成，{e}"), (_, Err(e)) => format!("門沒關好，{e}"), _ => "做好了".into() });
        Ok(true)
    }
}
fn far(a: BlockPos, b: BlockPos) -> i32 { (a.x - b.x).abs().max((a.z - b.z).abs()) }
fn calm(bot: &Client) -> Try { if see::look(bot, &Fence::default())?.foes.is_empty() { Ok(()) } else { Err("有怪物，先不管動物".into()) } }

/// 走到 to，一次幾步。each 每段做完都檢查一次
async fn walk(bot: &Client, fence: &Fence, to: BlockPos) -> Try {
    for _ in 0..40 {
        if see::block_at(bot.position()?) == to { return Ok(()); }
        calm(bot)?;
        go::hop(bot, fence, to, 4).await?;
    }
    Err("走不到".into())
}
/// 進去，把門關上
async fn enter(bot: &Client, fence: &Fence, pen: Pen) -> Try {
    walk(bot, fence, pen.out()).await?;
    home::swing(bot, pen.0, true).await?;
    walk(bot, fence, pen.step().south(1)).await?;
    home::swing(bot, pen.0, false).await
}
/// 在裡面就先出來，再把門關上。手上不能拿飼料，不然動物會跟出來
async fn leave(bot: &Client, fence: &Fence, pen: Pen) -> Try {
    act::empty(bot);
    let open = || act::block(bot, pen.0).map(|s| s.property::<azalea::block::properties::Open>() == Some(true));
    let me = see::block_at(bot.position()?);
    if pen.holds(me) || me == pen.0 {
        if !open()? { walk(bot, fence, pen.step()).await?; home::swing(bot, pen.0, true).await?; }
        for _ in 0..12 { if see::block_at(bot.position()?) == pen.out() { break; } go::hop(bot, fence, pen.out(), 4).await?; }
    }
    if open()? {
        if far(see::block_at(bot.position()?), pen.0) > 2 { walk(bot, fence, pen.out()).await?; }
        home::swing(bot, pen.0, false).await?;
    }
    Ok(())
}
/// 走到動物旁邊
async fn near(bot: &Client, fence: &Fence, a: &EntityRef) -> Try {
    for _ in 0..40 {
        let at = a.position().map_err(|_| "動物不見了")?;
        if at.distance_to(bot.position()?) < 2.6 { return Ok(()); }
        calm(bot)?;
        go::hop(bot, fence, see::block_at(at), 2).await?;
    }
    Err("追不上動物".into())
}
/// 餵一隻
async fn give(bot: &Client, fence: &Fence, a: &EntityRef, food: ItemKind) -> Try {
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
            go::hop(bot, fence, to, 2).await?;
        }
        if open { home::swing(bot, pen.0, true).await?; }
    }
    for _ in 0..200 {
        if a.position().is_ok_and(|p| pen.holds(see::block_at(p))) { return Ok(()); }
        bot.wait_ticks(1).await;
    }
    Err("牠沒跟進來".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use EntityKind::*;

    /// 先引兩隻一樣的，再餵；養多了又餓才吃；沒有飼料就什麼都不做
    #[test]
    fn decides_in_order() {
        let some = |_| 5;
        assert_eq!(decide(&[vec![], vec![]], &[true; 2], &[Chicken, Cow], some, false), Some(Job::Lead(0, Chicken)));
        assert_eq!(decide(&[vec![Chicken], vec![]], &[true; 2], &[Cow, Chicken], some, false), Some(Job::Lead(0, Chicken)), "先湊一對");
        assert_eq!(decide(&[vec![Chicken; 2], vec![]], &[true; 2], &[Chicken, Cow], some, false), Some(Job::Breed(0)));
        assert_eq!(decide(&[vec![Chicken; 2], vec![]], &[false; 2], &[Chicken, Cow], some, false), Some(Job::Lead(1, Cow)), "另一格養別種");
        assert_eq!(decide(&[vec![Chicken; 4], vec![]], &[true; 2], &[], some, true), Some(Job::Cull(0)));
        assert_eq!(decide(&[vec![Chicken; 3], vec![]], &[false; 2], &[], some, true), None, "太少不吃");
        assert_eq!(decide(&[vec![Chicken; FULL], vec![]], &[true; 2], &[], some, false), None, "滿了不再生");
        assert_eq!(decide(&[vec![], vec![]], &[true; 2], &[Chicken, Cow], |_| 0, false), None);
        assert_eq!(decide(&[vec![], vec![]], &[true; 2], &[Cow, Chicken], |k| (k == Chicken) as i32, false), Some(Job::Lead(0, Chicken)), "只有種子就引雞");
    }
    #[test]
    fn knows_the_inside() {
        let pen = Pen(BlockPos::new(-308, 64, -28));
        assert!(pen.holds(pen.step()) && pen.holds(pen.deep()) && pen.holds(BlockPos::new(-310, 64, -21)));
        assert!(!pen.holds(pen.0) && !pen.holds(pen.out()) && !pen.holds(BlockPos::new(-305, 64, -25)) && !pen.holds(BlockPos::new(-308, 64, -20)));
    }
}
