//! 去地獄拿烈焰棒：在地獄岩裡挖路找要塞，看到怪物就圍起來躲，遇到烈焰人先蓋好掩體再打，拿到就傳送回家。
//! 找終界珍珠、逛有終界傳送門的要塞也是同一套，差在要找什麼（Goal）。
//! 什麼時候去見 will.rs，也可以用 menu rods、pearls、end 叫。要塞只算親眼看得到的，伺服器先送來、被牆擋住的不看
use crate::{act::{self, Try}, hell, magic, mood, potion::{self, Plight}, see, trek::{self, Rules}};
use azalea::block::BlockState;
use azalea::core::position::{ChunkBlockPos, ChunkPos};
use azalea::ecs::query::{With, Without};
use azalea::entity::{LocalEntity, metadata::{Item, ItemItem}};
use azalea::physics::collision::BlockWithShape;
use azalea::prelude::*;
use azalea::registry::builtin::{BlockKind, EntityKind, ItemKind};
use azalea::world::ChunkStorage;
use azalea::{BlockPos, EntityRef, Vec3, WalkDirection};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// 去找什麼：地獄要塞的烈焰棒、扭曲森林的終界珍珠、要塞裡的終界傳送門
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Goal { Rods, Pearls, Gate }
impl Goal {
    /// 看過哪些區塊、那個地方在哪裡，下一趟接著找
    fn file(self) -> &'static str { match self { Goal::Rods => concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/fort.txt"), Goal::Pearls => concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/warped.txt"), Goal::Gate => concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/hold.txt") } }
    /// 要拿的東西，和拿到幾個就回家。12 個終界之眼要 6 根烈焰棒和 12 顆珍珠，找路時還會丟壞幾個
    pub fn prize(self) -> Option<(ItemKind, i32)> { match self { Goal::Rods => Some((ItemKind::BlazeRod, 6)), Goal::Pearls => Some((ItemKind::EnderPearl, 16)), Goal::Gate => None } }
    pub fn name(self) -> &'static str { match self { Goal::Rods => "烈焰棒", Goal::Pearls => "終界珍珠", Goal::Gate => "終界傳送門" } }
    /// 看得到 BRICKS 塊這種方塊才算找到那個地方
    fn sign(self, k: BlockKind) -> bool {
        use BlockKind::*;
        match self { Goal::Rods => k == NetherBricks, Goal::Pearls => k == WarpedNylium, Goal::Gate => matches!(k, StoneBricks | MossyStoneBricks | CrackedStoneBricks | InfestedStoneBricks | InfestedMossyStoneBricks | InfestedCrackedStoneBricks) }
    }
    fn place(self) -> &'static str { match self { Goal::Rods | Goal::Gate => "要塞", Goal::Pearls => "扭曲森林" } }
    /// 在哪個高度裡找、走路最低到哪裡
    fn deep(self) -> std::ops::Range<i32> { if self == Goal::Gate { -60..64 } else { 20..120 } }
    pub fn low(self) -> i32 { if self == Goal::Gate { -58 } else { 6 } }
}
/// 橋和圍牆要用，剩這麼少就回家
const BLOCKS: usize = 40;
/// 出事了，馬上回家
const HOME: &str = "太危險，先回家";
/// 看到怪物，停下來躲
pub const SPOTTED: &str = "看到怪物";
/// 看得到幾塊地獄磚才算是要塞
const BRICKS: usize = 8;
/// 看多遠的東西，單位是格
const SIGHT: i32 = 80;

fn after(p: BlockPos, d: (i32, i32)) -> BlockPos { p + BlockPos::new(d.0, 0, d.1) }
fn apart(a: BlockPos, b: BlockPos) -> i32 { (a.x - b.x).abs().max((a.z - b.z).abs()) }
fn here(bot: &Client) -> azalea::Result<BlockPos> { Ok(see::block_at(bot.position()?)) }
/// 現在的方塊。只是記下指到哪裡，不會一直佔著鎖
fn chunks(bot: &Client) -> azalea::Result<ChunkStorage> { Ok(bot.world()?.read().chunks.clone()) }
fn most() -> f32 { *crate::MOST.lock().unwrap() }

/// 找到過地獄堡壘嗎
pub fn found() -> bool { Notes::load(Goal::Rods).fort.is_some() }

/// 記得的事：看過的區塊、要塞上看過的落腳處、走過的地方
#[derive(Default)]
struct Notes { seen: HashSet<(i32, i32)>, fort: Option<BlockPos>, tops: Vec<BlockPos>, been: Vec<BlockPos> }
/// 找堡壘時看過哪些區塊，和找到的堡壘在哪裡，給重播頁看
pub fn known() -> (Vec<(i32, i32)>, Option<[i32; 3]>) { let n = Notes::load(Goal::Rods); let mut all: Vec<_> = n.seen.into_iter().collect(); all.sort(); (all, n.fort.map(|f| [f.x, f.y, f.z])) }
impl Notes {
    fn load(goal: Goal) -> Self {
        let mut n = Notes::default();
        for l in std::fs::read_to_string(goal.file()).unwrap_or_default().lines() {
            let w: Vec<&str> = l.split_whitespace().collect();
            let v: Vec<i32> = w.iter().skip(1).filter_map(|v| v.parse().ok()).collect();
            match (w.first(), &v[..]) { (Some(&"fort"), &[x, y, z]) => n.fort = Some(BlockPos::new(x, y, z)), (Some(&"seen"), &[x, z]) => { n.seen.insert((x, z)); } _ => {} }
        }
        n
    }
    fn save(&self, goal: Goal) {
        let mut all: Vec<_> = self.seen.iter().collect();
        all.sort();
        let fort = self.fort.map_or(String::new(), |f| format!("fort {} {} {}\n", f.x, f.y, f.z));
        if let Err(e) = std::fs::write(goal.file(), fort + &all.iter().map(|(x, z)| format!("seen {x} {z}\n")).collect::<String>()) { println!("        記不下來：{e}"); }
    }
    /// 附近 3 個區塊算看過了
    fn mark(&mut self, me: BlockPos) { for a in -3..=3 { for b in -3..=3 { self.seen.insert(((me.x >> 4) + a, (me.z >> 4) + b)); } } }
    /// 往 16 個方向各看 96 格，哪邊沒看過的最多。原本的方向多算一點，走不通的方向不要
    fn way(&self, me: BlockPos, old: f64, shut: &[(BlockPos, f64)]) -> Option<f64> {
        let turn = |a: f64, b: f64| ((a - b + 540.).rem_euclid(360.) - 180.).abs();
        (0..16).map(|k| (old + k as f64 * 22.5) % 360.).filter(|&w| !shut.iter().any(|&(p, s)| apart(p, me) < 24 && turn(w, s) < 20.)).map(|w| {
            let mut new = HashSet::new();
            for n in 1..=6 {
                let p = leg(me, w, n as f64 * 16.);
                for a in -2..=2 { for b in -2..=2 { let k = ((p.x >> 4) + a, (p.z >> 4) + b); if !self.seen.contains(&k) { new.insert(k); } } }
            }
            (new.len() as f64 * if w == old { 1.5 } else { 1. } + 0.01, w)
        }).max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.total_cmp(&a.1))).map(|a| a.1)
    }
    /// 要塞上看過、還沒走過的落腳處，最近的那個
    fn next(&self, me: BlockPos) -> Option<BlockPos> { self.tops.iter().copied().filter(|&t| !self.been.iter().any(|b| b.distance_squared_to(t) < 64)).min_by_key(|t| t.distance_squared_to(me)) }
    fn add(&mut self, tops: &[BlockPos]) { for &t in tops { if !self.tops.iter().any(|o| o.distance_squared_to(t) < 16) { self.tops.push(t); } } }
}
fn leg(me: BlockPos, way: f64, far: f64) -> BlockPos { me + BlockPos::new((way.to_radians().cos() * far).round() as i32, 0, (way.to_radians().sin() * far).round() as i32) }

/// 從 eye 親眼看得到的這種方塊：有一面朝著空的地方，中間又沒東西擋住
pub fn spy(chunks: &ChunkStorage, eye: Vec3, deep: std::ops::Range<i32>, what: impl Fn(BlockKind) -> bool) -> Vec<BlockPos> {
    let at = |p| chunks.get_block_state(p);
    let me = see::block_at(eye);
    let mut all = vec![];
    for cx in (me.x - SIGHT) >> 4..=(me.x + SIGHT) >> 4 { for cz in (me.z - SIGHT) >> 4..=(me.z + SIGHT) >> 4 {
        let Some(chunk) = chunks.get(&ChunkPos::new(cx, cz)) else { continue };
        let (chunk, low) = (chunk.read(), chunks.min_y());
        for x in 0..16u8 { for z in 0..16u8 { for y in deep.clone() {
            if chunk.get_block_state(&ChunkBlockPos::new(x, y, z), low).is_some_and(|s| what(s.into())) { all.push(BlockPos::new(cx * 16 + x as i32, y, cz * 16 + z as i32)); }
        } } }
    } }
    all.retain(|p| p.distance_squared_to(me) <= SIGHT * SIGHT);
    all.sort_by_key(|p| p.distance_squared_to(me));
    all.truncate(4000);
    all.retain(|&p| [(0, 1, 0), (0, -1, 0), (1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1)].iter().any(|&(x, y, z)| {
        let face = p.center() + Vec3::new(x as f64 * 0.55, y as f64 * 0.55, z as f64 * 0.55);
        at(p + BlockPos::new(x, y, z)).is_some_and(|s| s.is_collision_shape_empty()) && magic::clear(at, eye, face)
    }));
    all
}

/// 四周的生物：是什麼、站在哪、身體中間在哪、看不看得到
struct Mob { who: EntityRef, kind: EntityKind, at: BlockPos, body: Vec3, far: f64, clear: bool }
fn mobs(bot: &Client, reach: f64) -> azalea::Result<Vec<Mob>> {
    let (eye, chunks) = (bot.eye_position()?, chunks(bot)?);
    Ok(see::near::<Without<LocalEntity>>(bot)?.into_iter().filter_map(|who| {
        let (kind, feet, size) = (who.kind().ok()?, who.position().ok()?, who.dimensions().ok()?);
        let body = feet.up(size.height as f64 / 2.);
        let far = body.distance_to(eye);
        (far <= reach).then(|| Mob { kind, at: see::block_at(feet), body, far, clear: magic::clear(|p| chunks.get_block_state(p), eye, body), who })
    }).collect())
}
/// 看得到我們就會來打的，多近要躲。烈焰人另外處理。終界要塞在主世界，普通怪打得贏，只躲苦力怕
fn wary(k: EntityKind, goal: Goal, gilt: bool) -> f64 {
    use EntityKind::*;
    if gilt && k == Piglin { return 0.; } // 穿著金的，牠們不會打人
    if goal == Goal::Gate { return if k == Creeper { 7. } else { 0. }; }
    match k { Ghast => 48., PiglinBrute | Hoglin | Zoglin | Piglin | WitherSkeleton | Skeleton => 14., MagmaCube => 8., _ => 0. }
}
/// 要躲的怪物。精英怪的技能會穿牆，躲不了，所以是 Err(回家)
fn foes(bot: &Client, goal: Goal) -> Try<Vec<BlockPos>> {
    if bot.health()? <= 0. { return Err("死了".into()); }
    if !act::menace(bot, act::WARY)?.is_empty() { println!("        有精英怪"); return Err(HOME.into()); }
    let gilt = act::gilded(bot)?;
    Ok(mobs(bot, 48.)?.into_iter().filter(|m| m.clear && m.far < wary(m.kind, goal, gilt)).map(|m| m.at).collect())
}
/// 靠過來、手打得到的普通怪站在哪裡
pub fn biter(bot: &Client) -> azalea::Result<Option<BlockPos>> {
    let me = bot.position()?;
    Ok(see::foes(bot)?.iter().filter(|(e, _)| !see::named(e)).filter_map(|(e, _)| e.position().ok()).filter(|p| p.distance_to(me) < 3.5).map(see::block_at).next())
}
fn blazes(bot: &Client, reach: f64) -> azalea::Result<Vec<Mob>> { let mut all = mobs(bot, reach)?; all.retain(|m| m.kind == EntityKind::Blaze && !see::named(&m.who)); all.sort_by(|a, b| a.far.total_cmp(&b.far)); Ok(all) }

/// 去地獄一趟，最多 minutes 分鐘。已經走出傳送門了才叫。不管怎樣結束，外面都會傳送回家
pub async fn hunt(bot: &Client, goal: Goal, minutes: u64) -> Try {
    let (what, want) = goal.prize().ok_or("不是在地獄拿的")?;
    let mut q = Quest::new(bot, goal);
    let begin = Instant::now();
    q.notes.mark(here(bot)?);
    if let Some(f) = q.notes.fort { println!("        上次看到{}在 {} {} {}", goal.place(), f.x, f.y, f.z); }
    let did = loop {
        if act::count(bot, &what.into())? >= want { break Ok(()); }
        if begin.elapsed() > Duration::from_secs(minutes * 60) { break Err("時間到了".to_string()); }
        if trek::blocks(bot)? < BLOCKS { break Err("方塊快用完了".into()); }
        if !act::has_food(bot) { break Err("沒東西吃了".into()); }
        // 真的發生過：3 把石鎬 10 分鐘就挖斷了，後面都用手挖，一格要 5 秒
        if act::count(bot, &vec![ItemKind::StonePickaxe, ItemKind::IronPickaxe].into())? == 0 { break Err("鎬都挖斷了".into()); }
        if q.fails >= 12 { break Err("一直走不動".into()); }
        match tokio::time::timeout(Duration::from_secs(400), q.turn()).await {
            Ok(Ok(())) => q.fails = 0,
            Ok(Err(e)) => { let e = e.to_string(); println!("        {e}"); if e == HOME || bot.health()? <= 0. { break Err(e); } if e != SPOTTED { q.fails += 1; } }
            Err(_) => { println!("        這一段做太久"); q.fails += 1; }
        }
        still(bot);
    };
    still(bot);
    // 在技能模式裡什麼都不能做，一定要先離開
    let _ = magic::switch(bot, false).await;
    q.notes.save(goal);
    let got = act::count(bot, &what.into())?;
    // 馬上傳送。剛被打過傳不了的話，先圍起來再等，不要站在外面等
    if bot.health()? > 0. && hell::call(bot, 1).await.is_err() && hell::inside(bot)? { let me = here(bot)?; if let Err(e) = act::shell(bot, me, 0).await { println!("        {e}"); } }
    println!("        在地獄待了 {} 秒，拿到 {got} 個{}，血 {:.1}", begin.elapsed().as_secs(), goal.name(), bot.health()?);
    crate::trace::mark(&format!("地獄：{} 秒，{got} 個{}{}", begin.elapsed().as_secs(), goal.name(), did.as_ref().err().map_or(String::new(), |e| format!("，{e}"))));
    match did { Err(e) if got == 0 => Err(e.into()), _ => Ok(()) }
}
pub fn still(bot: &Client) { bot.walk(WalkDirection::None); bot.set_jumping(false); bot.set_crouching(false); }

struct Quest<'a> {
    bot: &'a Client, goal: Goal, notes: Notes, way: f64,
    /// 在哪裡往幾度走不通
    shut: Vec<(BlockPos, f64)>,
    /// 躲了幾次、連續幾次沒做成
    hides: u32, fails: u32,
    /// 堡壘遺跡，有一堆豬布林，不靠近
    bad: Vec<BlockPos>,
    /// 撿不到的東西
    skip: Vec<BlockPos>,
    /// 終界使者叫不過來，先不理，到什麼時候
    rest: Instant,
    /// 要塞裡看過、還沒打開的門
    doors: Vec<BlockPos>,
}
impl<'a> Quest<'a> {
    fn new(bot: &'a Client, goal: Goal) -> Self { Quest { bot, goal, notes: Notes::load(goal), way: 0., shut: vec![], hides: 0, fails: 0, bad: vec![], skip: vec![], rest: Instant::now(), doors: vec![] } }
    /// 做一件事：先保命，再撿棒子、打烈焰人、逛要塞、找要塞
    async fn turn(&mut self) -> Try {
        let bot = self.bot;
        // 掉進岩漿或著火，有抗火藥水就先喝
        if (bot.physics()?.is_in_lava() || crate::nether::burning(bot)) && let Err(e) = potion::sip(bot, Plight { hot: true, ..Default::default() }).await { println!("        {e}"); }
        if bot.physics()?.is_in_lava() { return climb(bot).await; }
        let near = foes(bot, self.goal)?;
        if !near.is_empty() || bot.health()? < most() * 0.6 { return self.hide(&near).await; }
        if bot.hunger()?.food <= 17 { act::eat(bot).await?; }
        if let Some(at) = self.drop()? {
            println!("        去撿 {} {} {} 的{}", at.x, at.y, at.z, self.goal.name());
            let what = self.goal.prize().ok_or("沒有要撿的")?.0;
            let had = act::count(bot, &what.into())?;
            let went = self.go(at, 1).await;
            for _ in 0..20 { if act::count(bot, &what.into())? > had { break; } bot.wait_ticks(1).await; }
            // 掉進岩漿裡、搆不到的就算了。被怪物打斷的等一下再來
            if act::count(bot, &what.into())? == had && !went.as_ref().is_err_and(|e| e.to_string() == SPOTTED) { self.skip.push(at); }
            return went;
        }
        if self.goal == Goal::Pearls && Instant::now() >= self.rest && let Some(m) = mobs(bot, 32.)?.into_iter().filter(|m| m.kind == EntityKind::Enderman && m.clear && !see::named(&m.who)).min_by(|a, b| a.far.total_cmp(&b.far)) { return self.lure(m).await; }
        if let Some(b) = blazes(bot, 24.)?.into_iter().find(|b| b.clear) { return self.slay(b.at).await; }
        // 16 格內聽得到聲音
        if self.goal == Goal::Rods && let Some(b) = blazes(bot, 16.)?.first() { let at = b.at; println!("        聽到烈焰人在附近"); return self.go(at, 6).await; }
        // 要塞裡的地獄疙瘩，釀藥水要用
        if self.goal == Goal::Rods && act::count(bot, &ItemKind::NetherWart.into())? < 8 && let Some(p) = { let c = chunks(bot)?; spy(&c, bot.eye_position()?, self.goal.deep(), |k| k == BlockKind::NetherWart) }.into_iter().find(|p| apart(*p, here(bot).unwrap_or(*p)) <= 12 && !self.skip.contains(p)) {
            println!("        去摘 {} {} {} 的地獄疙瘩", p.x, p.y, p.z);
            let went = async { self.go(p, 1).await?; act::break_block(bot, p).await?; self.go(p, 0).await }.await;
            if !went.as_ref().is_err_and(|e| e.to_string() == SPOTTED) { self.skip.push(p); }
            return went;
        }
        self.look()?;
        if let Some(t) = self.notes.next(here(bot)?) {
            let went = self.go(t, 2).await;
            if !went.as_ref().is_err_and(|e| e.to_string() == SPOTTED) { self.notes.been.push(t); }
            return went;
        }
        // 上次看到的要塞，走過去再看
        if let Some(f) = self.notes.fort {
            if apart(f, here(bot)?) > 12 { return self.toward(f).await; }
            if self.notes.tops.is_empty() { println!("        {}不在這裡，重新找", self.goal.place()); self.notes.fort = None; } else { println!("        看得到的地方都走過了，再逛一次"); self.notes.been.clear(); }
        }
        self.search().await
    }
    /// 看四周有沒有要塞和堡壘遺跡
    fn look(&mut self) -> Try {
        let (chunks, eye) = (chunks(self.bot)?, self.bot.eye_position()?);
        let at = |p| chunks.get_block_state(p);
        if let Some(&p) = spy(&chunks, eye, self.goal.deep(), |k| k.to_str().contains("polished_blackstone") || k == BlockKind::GoldBlock).get(4) && !self.bad.iter().any(|&b| apart(b, p) < 24) {
            println!("        {} {} {} 有豬布林的堡壘遺跡，繞開", p.x, p.y, p.z);
            self.bad.push(p);
        }
        let bricks = spy(&chunks, eye, self.goal.deep(), |k| self.goal.sign(k));
        // 終界之眼已經指出要塞在這裡，看到一塊石磚就算
        if bricks.len() < if self.goal == Goal::Gate { 1 } else { BRICKS } { return Ok(()); }
        let tops: Vec<BlockPos> = bricks.iter().map(|b| b.up(1)).filter(|&p| trek::stands(at, p)).collect();
        if self.notes.fort.is_none() {
            let f = tops.first().copied().unwrap_or(bricks[0]);
            println!("        看到{}了！在 {} {} {}", self.goal.place(), f.x, f.y, f.z);
            mood::tell(self.bot, match self.goal { Goal::Rods => "我找到地獄要塞了！", Goal::Pearls => "找到扭曲森林了，有終界使者", Goal::Gate => "我找到要塞了！" }.into());
            self.notes.fort = Some(f);
            self.notes.save(self.goal);
        }
        self.notes.add(&tops);
        Ok(())
    }
    /// 沒去過的地方走一段
    async fn search(&mut self) -> Try {
        let me = here(self.bot)?;
        let Some(w) = self.notes.way(me, self.way, &self.shut) else { self.shut.clear(); return Err("四面都走不出去".into()) };
        self.way = w;
        // 邊走邊存。真的發生過：走了 414 格後斷線，看過哪裡全沒記到
        self.notes.save(self.goal);
        println!("        找{}：從 {} {} {} 往 {w:.0} 度走，看過 {} 個區塊", self.goal.place(), me.x, me.y, me.z, self.notes.seen.len());
        self.toward(leg(me, w, 100.)).await
    }
    /// 往 to 的方向走一段，三十格左右，停在看得遠的地方
    async fn toward(&mut self, to: BlockPos) -> Try {
        let me = here(self.bot)?;
        let way = ((to.z - me.z) as f64).atan2((to.x - me.x) as f64).to_degrees();
        let far = (apart(to, me) as f64).min(30.);
        let (c, s) = (way.to_radians().cos(), way.to_radians().sin());
        let aim = leg(me, way, far).up(if to.y == me.y { 0 } else { (to.y - me.y).clamp(-12, 12) });
        let world = chunks(self.bot)?;
        let at = |p| world.get_block_state(p);
        let done = |p: BlockPos| {
            let d = p - me;
            let (on, off) = (d.x as f64 * c + d.z as f64 * s, (d.x as f64 * s - d.z as f64 * c).abs());
            on >= far * 0.7 && off <= 12. && (on >= far || airy(at, p))
        };
        let went = self.walk(aim, done).await;
        if went.as_ref().is_err_and(|e| e.to_string() != SPOTTED && e.to_string() != HOME) { self.shut.push((me, way)); if self.shut.len() > 24 { self.shut.remove(0); } }
        self.notes.mark(here(self.bot)?);
        went
    }
    /// 走到離 to 這麼多格以內
    async fn go(&mut self, to: BlockPos, by: i32) -> Try {
        if apart(to, here(self.bot)?) > 40 { return self.toward(to).await; }
        self.walk(to, |p| apart(p, to) <= by && (p.y - to.y).abs() <= by.max(1)).await
    }
    async fn walk(&self, aim: BlockPos, done: impl Fn(BlockPos) -> bool) -> Try {
        let bot = self.bot;
        let me = here(bot)?;
        let path = {
            let world = chunks(bot)?;
            let at = |p| world.get_block_state(p);
            // 別人蓋的東西旁邊不挖。要塞的地獄磚是天然的，不算
            let mut built = if self.goal == Goal::Gate { vec![] } else { see::buildings(at, me, 40, &[]) };
            built.retain(|&p| at(p).is_some_and(|s| !BlockKind::from(s).to_str().contains("nether_brick")));
            let gilt = act::gilded(bot)?;
            let foes: Vec<BlockPos> = mobs(bot, 32.)?.into_iter().filter(|m| wary(m.kind, self.goal, gilt) > 0. && m.kind != EntityKind::Ghast).map(|m| m.at).collect();
            let shun = |p: BlockPos| p != me && (foes.iter().any(|f| apart(*f, p) <= 4 && (f.y - p.y).abs() <= 3) || self.bad.iter().any(|b| apart(*b, p) < 20));
            trek::plan(at, me, aim, done, &Rules { blocks: trek::blocks(bot)?.saturating_sub(BLOCKS / 2), keep: &|p| see::close(p, &built), shun: &shun, low: self.goal.low(), soft: if self.goal == Goal::Gate { trek::brick } else { trek::soft } }).ok_or("這邊沒有路")?
        };
        let hp = bot.health()?;
        let watch = || -> Try { if bot.health()? < hp - 2.5 || !foes(bot, self.goal)?.is_empty() || bot.health()? > 0. && (blazes(bot, 20.)?.iter().any(|b| b.clear) || self.goal == Goal::Gate && biter(bot)?.is_some()) { Err(SPOTTED.into()) } else { Ok(()) } };
        trek::follow(bot, &path, &watch).await
    }
    /// 掉在附近的烈焰棒
    fn drop(&self) -> azalea::Result<Option<BlockPos>> {
        let me = self.bot.position()?;
        Ok(see::near::<With<Item>>(self.bot)?.into_iter().filter(|e| e.get_component::<ItemItem>().is_some_and(|i| self.goal.prize().is_some_and(|p| p.0 == i.0.kind())))
            .filter_map(|e| e.position().ok()).filter(|p| p.distance_to(me) < 32.).map(see::block_at).find(|p| !self.skip.iter().any(|s| s.distance_squared_to(*p) <= 4)))
    }
    /// 四面圍起來，吃東西、等血回滿，再從別邊挖出去
    async fn hide(&mut self, near: &[BlockPos]) -> Try {
        let bot = self.bot;
        self.hides += 1;
        if self.hides > 20 { println!("        躲太多次了"); return Err(HOME.into()); }
        // 懸崖邊和傳送門旁邊放不了牆，先退到圍得起來的地方，或挖進岩壁裡
        let back = { let world = chunks(bot)?; ledge(|p| world.get_block_state(p), here(bot)?, near) };
        if let Some((path, hole)) = back.filter(|b| !b.0.is_empty() || b.1.is_some()) {
            println!("        這裡圍不起來，先退 {} 步{}", path.len(), if hole.is_some() { "，再挖進岩壁裡" } else { "" });
            let mut path = path;
            if let Some(c) = hole { path.push(c); }
            for p in path {
                if hole == Some(p) { for q in [p.up(1), p] { if let Err(e) = act::break_block(bot, q).await { println!("        挖不進去：{e}"); } } }
                if let Err(e) = act::walk(bot, p).await { println!("        退不過去：{e}"); break; } }
            let me = here(bot)?;
            act::halt(bot, me).await?;
        }
        let me = here(bot)?;
        let first = near.first().map_or(0, |f| { let d = *f - me; if d.x.abs() > d.z.abs() { if d.x > 0 { 3 } else { 2 } } else if d.z > 0 { 1 } else { 0 } });
        println!("        圍起來躲一下，血 {:.1}", bot.health()?);
        let mut shut = false;
        // 剛停下來的時候眼睛的位置可能還沒跟上，等一下再放
        for _ in 0..4 { still(bot); bot.wait_ticks(4).await; shut = act::shell(bot, me, first).await?.1; if shut { break; } }
        if !shut { println!("        圍不起來"); return Err(HOME.into()); }
        // 圍起來還是被打，就是躲不了
        if act::mend(bot).await.is_err() { return Err(HOME.into()); }
        foes(bot, self.goal).map(|_| ())
    }
    /// 看一眼終界使者的眼睛，牠就會過來。丟過去的東西牠會躲，所以用劍打；打到會瞬間移動，轉過去再打
    async fn lure(&mut self, m: Mob) -> Try {
        let bot = self.bot;
        if bot.health()? < most() * 0.8 { return self.hide(&[]).await; }
        println!("        看到終界使者在 {} {} {}，叫牠過來", m.at.x, m.at.y, m.at.z);
        act::wield(bot)?;
        let mut last = Instant::now();
        while last.elapsed() < Duration::from_secs(20) {
            if !foes(bot, self.goal)?.is_empty() { return Err(SPOTTED.into()); }
            if bot.health()? < most() * 0.5 { return self.hide(&[]).await; }
            if !m.who.is_alive() { println!("        打倒終界使者，血 {:.1}", bot.health()?); return Ok(()); }
            let eye = bot.eye_position()?;
            let close = mobs(bot, 4.)?.into_iter().filter(|m| m.kind == EntityKind::Enderman && m.clear && !see::named(&m.who)).min_by(|a, b| a.far.total_cmp(&b.far));
            // 沒靠近就一直看著牠的眼睛
            let at = match &close { Some(c) => c.body, None => m.who.position()?.up(2.55) };
            let d = azalea::bot::direction_looking_at(eye, at);
            bot.set_direction(d.y_rot(), d.x_rot());
            if let Some(c) = close && bot.attack_cooldown_remaining_ticks() == 0 { c.who.attack(); last = Instant::now(); }
            bot.wait_ticks(1).await;
        }
        self.rest = Instant::now() + Duration::from_secs(60);
        Err("終界使者不過來".into())
    }
    /// 在終界要塞裡做一件事：先保命，再打靠過來的、看還沒去過的地方、打開門。看到傳送門就回傳框在哪裡
    async fn vault(&mut self) -> Try<Vec<BlockPos>> {
        let bot = self.bot;
        if bot.physics()?.is_in_lava() { climb(bot).await?; }
        let near = foes(bot, self.goal)?;
        if !near.is_empty() || bot.health()? < most() * 0.6 { self.hide(&near).await?; return Ok(vec![]); }
        if let Some(at) = biter(bot)? { act::fight(bot, at).await?; return Ok(vec![]); }
        if bot.hunger()?.food <= 17 { act::eat(bot).await?; }
        let (chunks, eye) = (chunks(bot)?, bot.eye_position()?);
        let frames = spy(&chunks, eye, self.goal.deep(), |k| k == BlockKind::EndPortalFrame);
        if !frames.is_empty() { return Ok(frames); }
        self.look()?;
        for d in spy(&chunks, eye, self.goal.deep(), |k| matches!(k, BlockKind::OakDoor | BlockKind::IronDoor)) {
            let d = if BlockKind::from(chunks.get_block_state(d.down(1)).unwrap_or_default()) == BlockKind::from(chunks.get_block_state(d).unwrap_or_default()) { d.down(1) } else { d };
            if !self.doors.contains(&d) && !self.skip.contains(&d) { self.doors.push(d); }
        }
        let me = here(bot)?;
        let top = self.notes.next(me);
        let door = self.doors.iter().copied().min_by_key(|d| d.distance_squared_to(me));
        let went = match (top, door) {
            (t, Some(d)) if t.is_none_or(|t| d.distance_squared_to(me) < t.distance_squared_to(me)) => { let w = self.go(d, 0).await; if !w.as_ref().is_err_and(|e| e.to_string() == SPOTTED) { self.doors.retain(|p| *p != d); self.skip.push(d); } w }
            (Some(t), _) => { let w = self.go(t, 2).await; if !w.as_ref().is_err_and(|e| e.to_string() == SPOTTED) { self.notes.been.push(t); } w }
            // 看得到的都走過了，就往旁邊挖過去，要塞的房間都連在一起。離第一次看到的地方太遠就回頭
            _ => {
                self.way = (self.way + 137.5) % 360.;
                let far = self.notes.fort.filter(|f| apart(*f, me) > 80);
                println!("        看得到的地方都走過了，{}", if far.is_some() { "往回走" } else { "往旁邊挖過去看看" });
                self.toward(far.unwrap_or(leg(me, self.way, 30.))).await
            }
        };
        went.map(|_| vec![])
    }
    /// 蓋好掩體再打烈焰人
    async fn slay(&mut self, foe: BlockPos) -> Try {
        let bot = self.bot;
        let me = here(bot)?;
        println!("        看到烈焰人在 {} {} {}", foe.x, foe.y, foe.z);
        let plan = { let world = chunks(bot)?; nook(|p| world.get_block_state(p), me, foe) };
        let Some(n) = plan else {
            // 這裡蓋不了，走幾步找蓋得了的地方
            let world = chunks(bot)?;
            let path = trek::plan(|p| world.get_block_state(p), me, me, |p| p != me && nook(|p| world.get_block_state(p), p, foe).is_some(), &Rules { blocks: 20, keep: &|_| false, shun: &|_| false, low: 6, soft: trek::soft }).ok_or("附近沒有地方可以蓋掩體")?;
            if path.len() > 16 { return self.hide(&[foe]).await; }
            return trek::follow(bot, &path, &|| if bot.health()? < most() * 0.6 { Err(SPOTTED.into()) } else { Ok(()) }).await;
        };
        if let Err(e) = raise(bot, &n).await { println!("        掩體沒蓋好：{e}"); self.fails += 1; return self.hide(&[foe]).await; }
        println!("        掩體蓋好了，血 {:.1}", bot.health()?);
        let camp = { let world = chunks(bot)?; !spy(&world, bot.eye_position()?, 20..120, |k| k == BlockKind::Spawner).is_empty() };
        let did = battle(bot, &n, camp).await;
        // 離開技能模式才能吃東西、放方塊。打完一陣子伺服器才給離開
        still(bot);
        let _ = act::walk(bot, n.c).await;
        let begin = Instant::now();
        while !magic::switch(bot, false).await? { if begin.elapsed() > Duration::from_secs(90) || bot.health()? <= most() * 0.25 { println!("        離不開技能模式"); return Err(HOME.into()); } }
        did
    }
}
/// 在終界要塞裡找傳送門，找到 until 為止。回傳看得到的框在哪裡
pub async fn gate(bot: &Client, until: Instant) -> Try<Vec<BlockPos>> {
    let mut q = Quest::new(bot, Goal::Gate);
    let did = loop {
        if Instant::now() > until { break Err("時間到了，還沒找到傳送門".into()); }
        if q.fails >= 12 { break Err("在要塞裡一直走不動".into()); }
        match tokio::time::timeout(Duration::from_secs(200), q.vault()).await {
            Ok(Ok(all)) if !all.is_empty() => break Ok(all),
            Ok(Ok(_)) => q.fails = 0,
            Ok(Err(e)) => { println!("        {e}"); if e.to_string() == HOME || bot.health()? <= 0. { break Err(e); } if e.to_string() != SPOTTED { q.fails += 1; } }
            Err(_) => { println!("        這一段做太久"); q.fails += 1; }
        }
        still(bot);
    };
    still(bot);
    q.notes.save(Goal::Gate);
    did
}
/// 在終界要塞裡走到 done 說可以的地方
pub async fn stroll(bot: &Client, aim: BlockPos, done: impl Fn(BlockPos) -> bool) -> Try { let q = Quest::new(bot, Goal::Gate); let did = q.walk(aim, done).await; still(bot); did }
/// 看到要塞的石磚了嗎，看到就記住在哪裡
pub fn seen(bot: &Client) -> Try<bool> { let mut q = Quest::new(bot, Goal::Gate); q.look()?; Ok(q.notes.fort.is_some()) }

/// 八個方向有一邊看得到 14 格外
fn airy(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, p: BlockPos) -> bool {
    let eye = p.center_bottom().up(1.62);
    (0..8).any(|k| { let a = k as f64 * 45f64.to_radians(); magic::clear(at, eye, eye + Vec3::new(a.cos() * 14., 0., a.sin() * 14.)) })
}
/// 掉進岩漿：往最近站得住的地方游，一直跳
async fn climb(bot: &Client) -> Try {
    println!("        掉進岩漿了，血 {:.1}", bot.health()?);
    for _ in 0..200 {
        if bot.health()? <= 0. { return Err("死在岩漿裡了".into()); }
        if !bot.physics()?.is_in_lava() { still(bot); return Err(HOME.into()); }
        let (me, world) = (here(bot)?, chunks(bot)?);
        let at = |p| world.get_block_state(p);
        let to = (-4..=4).flat_map(|x| (-1..=3).flat_map(move |y| (-4..=4).map(move |z| me + BlockPos::new(x, y, z)))).filter(|&p| trek::firm(at, p.down(1)) && trek::free(at, p) && trek::free(at, p.up(1))).min_by_key(|p| p.distance_squared_to(me));
        let yaw = to.map(|t| azalea::bot::direction_looking_at(me.center_bottom(), t.center_bottom()).y_rot());
        act::press(bot, (yaw, true));
        bot.wait_ticks(1).await;
    }
    Err(HOME.into())
}

/// 去一趟要帶幾把石鎬
pub const PICKS: i32 = 8;
/// 掩體：f 是開火的位置，前面 d 那邊頭的高度開一個窗；c 在旁邊，從窗外看不到。
/// 兩格都圍起來加屋頂，烈焰人的火球幾乎打不進 c，只有斜斜對著窗口的一小塊地方可以
#[derive(Debug, Clone)]
struct Nook { f: BlockPos, c: BlockPos, d: (i32, i32), walls: Vec<BlockPos> }
impl Nook { fn roofs(&self) -> [BlockPos; 2] { [self.f.up(2), self.c.up(2)] } }
fn nook(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, f: BlockPos, foe: BlockPos) -> Option<Nook> {
    let v = foe - f;
    let (a, b) = ((v.x.signum(), 0), (0, v.z.signum()));
    let ways = if v.x.abs() >= v.z.abs() { [a, b] } else { [b, a] };
    if !trek::stands(at, f) { return None; }
    ways.into_iter().filter(|&w| w != (0, 0)).find_map(|d| {
        let win = after(f, d).up(1);
        if !trek::free(at, win) || !magic::clear(at, f.center_bottom().up(1.62), foe.center_bottom().up(1.)) { return None; }
        [(d.1, d.0), (-d.1, -d.0)].into_iter().find_map(|s| {
            let c = after(f, s);
            // 只用本來就空的格子，不用挖
            if !trek::stands(at, c) { return None; }
            let around = |p: BlockPos| [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|w| after(p, w));
            // 前面的先圍
            let mut walls: Vec<BlockPos> = around(c).into_iter().filter(|&p| p != f).flat_map(|p| [p, p.up(1)]).chain(around(f).into_iter().filter(|&p| p != c).flat_map(|p| [p, p.up(1)])).filter(|&p| p != win).collect();
            walls.sort_by_key(|p| { let q = *p - f; (-(q.x * d.0 + q.z * d.1), p.y) });
            // 每一格牆都要有東西可以貼：底下是實的，或本來就是牆
            let hard = |p: BlockPos| at(p).is_some_and(|s| !s.is_collision_shape_empty());
            // 圍好以後從窗口還看得到牠，不要剛好被自己的牆擋住
            let sees = magic::clear(|p| if walls.contains(&p) || p == f.up(2) { Some(BlockKind::Cobblestone.into()) } else { at(p) }, f.center_bottom().up(1.62), foe.center_bottom().up(1.));
            (sees && walls.iter().filter(|p| p.y == f.y).all(|&p| hard(p) || hard(p.down(1)))).then(|| Nook { f, c, d, walls })
        })
    })
}
/// 要圍起來躲，退到哪裡：四面不是牆，就是底下有東西可以貼。路是空的就是現在站的就可以，6 步內都沒有是 None。不往怪物那邊退。
/// 第二個是走到以後再挖進去的那格岩壁，挖進去只有來的那面要堵。
/// 真的發生過：剛走出傳送門就看到怪物，傳送門那面不能放方塊，2 秒就回家了
/// 真的發生過：在懸崖邊看到怪物，東邊底下是空的，方塊放不上去，在地獄才 136 秒就回家了
fn ledge(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, me: BlockPos, near: &[BlockPos]) -> Option<(Vec<BlockPos>, Option<BlockPos>)> {
    let hard = |p: BlockPos| at(p).is_some_and(|s| !s.is_collision_shape_empty());
    let around = |p: BlockPos| [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|d| after(p, d));
    let gate = |p: BlockPos| at(p).is_some_and(|s| BlockKind::from(s) == BlockKind::NetherPortal);
    let fits = |p: BlockPos| around(p).into_iter().all(|q| !gate(q) && !gate(q.up(1)) && (hard(q) || hard(q.down(1))));
    // 只挖天然的岩石，挖開後其他三面、頭頂和腳下都要是實的
    let rock = |p: BlockPos| at(p).is_some_and(|s| matches!(BlockKind::from(s), BlockKind::Netherrack | BlockKind::CrimsonNylium | BlockKind::WarpedNylium | BlockKind::Blackstone | BlockKind::Basalt));
    let hole = |p: BlockPos| around(p).into_iter().find(|&c| rock(c) && rock(c.up(1)) && hard(c.down(1)) && hard(c.up(2)) && around(c).into_iter().all(|q| q == p || hard(q) && hard(q.up(1))));
    let mut from: HashMap<BlockPos, BlockPos> = HashMap::from([(me, me)]);
    let mut all = vec![(me, 0)];
    let mut n = 0;
    while n < all.len() {
        let (p, steps) = all[n];
        n += 1;
        let dig = if fits(p) { None } else { hole(p) };
        if dig.is_some() || fits(p) {
            let (mut path, mut q) = (vec![], p);
            while q != me { path.push(q); q = from[&q]; }
            path.reverse();
            return Some((path, dig));
        }
        if steps == 6 { continue; }
        for side in around(p) { for y in [0, 1, -1] {
            let q = side.up(y);
            // 往上跳頭上要空，往下走前面要空
            if !trek::stands(at, q) || y == 1 && hard(p.up(2)) || y == -1 && hard(side.up(1)) { continue; }
            if near.iter().any(|f| f.distance_squared_to(q) < f.distance_squared_to(me).min(16)) || from.contains_key(&q) { continue; }
            from.insert(q, p);
            all.push((q, steps + 1));
        } }
    }
    None
}
/// 蓋掩體：先在 c 圍 c 的牆，再到 f 圍 f 的，最後蓋屋頂
async fn raise(bot: &Client, n: &Nook) -> Try {
    let hard = |p| -> azalea::Result<bool> { Ok(!act::block(bot, p)?.is_collision_shape_empty()) };
    for spot in [n.c, n.f, n.c, n.f] {
        if here(bot)? != spot { act::walk(bot, spot).await?; }
        act::halt(bot, spot).await?;
        for &p in &n.walls { if !hard(p)? && (p.x - spot.x).abs() + (p.z - spot.z).abs() == 1 { act::stuff(bot, p).await?; } }
        if bot.health()? < most() * 0.4 { return Err("一直被打".into()); }
        let mut left = false;
        for &p in &n.walls { left |= !hard(p)?; }
        if !left { break; }
    }
    for &p in &n.walls { if !hard(p)? { return Err("牆圍不起來".into()); } }
    if here(bot)? != n.f { act::walk(bot, n.f).await?; }
    act::halt(bot, n.f).await?;
    let [top, side] = n.roofs();
    if !hard(top)? && !act::stuff(bot, top).await? {
        // 屋頂要有東西貼：站高一格，在牆上面多放一塊，再挖下來
        act::up(bot).await?;
        let back = after(n.f, (-n.d.0, -n.d.1)).up(2);
        act::stuff(bot, back).await?;
        act::sink(bot).await?;
        if !act::stuff(bot, top).await? { return Err("屋頂蓋不起來".into()); }
    }
    if !hard(side)? {
        act::walk(bot, n.c).await?;
        act::halt(bot, n.c).await?;
        if !act::stuff(bot, side).await? { return Err("屋頂蓋不起來".into()); }
    }
    Ok(())
}
/// 該做什麼：血少就躲著補，貼近的用劍，遠的用火球，火球還沒好就躲到旁邊等
#[derive(Debug, PartialEq, Clone, Copy)]
enum Turn { Heal, Slash, Cast, Cover }
fn choose(hp: f32, most: f32, healing: bool, close: bool, seen: bool, spell: bool) -> Turn {
    if hp < most * if healing { 0.85 } else { 0.55 } { Turn::Heal } else if close { Turn::Slash } else if seen && spell { Turn::Cast } else { Turn::Cover }
}
/// 在掩體裡打，最多 5 分鐘。旁邊有生怪磚就多等一下，會一直生
async fn battle(bot: &Client, n: &Nook, camp: bool) -> Try {
    // 烈焰人的火球會點火，有抗火藥水就先喝；有力量藥水也喝
    if let Err(e) = potion::sip(bot, Plight { hot: true, tough: true, ..Default::default() }).await { println!("        {e}"); }
    let begin = Instant::now();
    let (mut last, mut healing, mut peek) = (Instant::now(), false, Instant::now());
    // 火球打不打得動烈焰人還不知道：3 次都沒掉血就改用劍
    let (mut hits, mut duds, mut kills) = (0, 0, 0);
    while begin.elapsed() < Duration::from_secs(300) {
        if bot.health()? <= 0. { return Err("死在地獄裡了".into()); }
        if !act::menace(bot, act::WARY)?.is_empty() { println!("        精英怪來了"); return Err(HOME.into()); }
        if bot.health()? <= most() * 0.25 { return Err(HOME.into()); }
        let me = here(bot)?;
        if me != n.f && me != n.c { return Err("被打出掩體了".into()); }
        let all = blazes(bot, 24.)?;
        if !all.is_empty() { last = Instant::now(); }
        if last.elapsed() > Duration::from_secs(if camp { 60 } else { 8 }) { break; }
        // 打掉幾隻、掉在地上的夠了就出去撿
        if kills >= 3 && all.is_empty() { break; }
        // 從 f 的窗口看得到誰
        let eye = n.f.center_bottom().up(1.62);
        let world = chunks(bot)?;
        let mark = all.iter().filter(|b| magic::clear(|p| world.get_block_state(p), eye, b.body)).min_by(|a, b| a.body.distance_to(eye).total_cmp(&b.body.distance_to(eye)));
        let close = mark.is_some_and(|b| b.body.distance_to(eye) < 3.2);
        let spell = magic::learned() && (hits > 0 || duds < 3);
        let does = choose(bot.health()?, most(), healing, close, mark.is_some_and(|b| b.body.distance_to(eye) < magic::FAR), spell);
        healing = does == Turn::Heal;
        match does {
            Turn::Heal => {
                if me != n.c { act::walk(bot, n.c).await?; }
                still(bot);
                if magic::switch(bot, false).await? { if bot.hunger()?.food <= 17 { act::eat(bot).await?; } act::drink(bot).await?; }
                bot.wait_ticks(10).await;
            }
            Turn::Slash => {
                if me != n.f { act::walk(bot, n.f).await?; }
                still(bot);
                let b = mark.ok_or("不見了")?;
                // 技能模式裡拿不到劍，離不開就用火球
                if magic::switch(bot, false).await? { let _ = act::fight(bot, b.at).await; }
                else if magic::charged() { magic::shoot(bot, b.body).await; }
                if !b.who.is_alive() { kills += 1; println!("        砍倒一隻，血 {:.1}", bot.health()?); }
            }
            Turn::Cast => {
                if !magic::switch(bot, true).await? { duds += 1; continue; }
                if !magic::charged() {
                    if me != n.c { act::walk(bot, n.c).await?; }
                    still(bot);
                    bot.wait_ticks(5).await;
                    continue;
                }
                if me != n.f { act::walk(bot, n.f).await?; still(bot); }
                let b = mark.ok_or("不見了")?;
                let was = b.who.health().unwrap_or(0.);
                // 走過來的時候牠會動，用現在的位置瞄
                let body = b.who.position().map_or(b.body, |p| p.up(0.9));
                magic::shoot(bot, body).await;
                bot.wait_ticks(8).await;
                let now = b.who.health().unwrap_or(0.);
                if !b.who.is_alive() { hits += 1; kills += 1; } else if now < was { hits += 1; } else { duds += 1; }
                println!("        對烈焰人放火球，{was:.1} → {now:.1}，自己血 {:.1}", bot.health()?);
                if hits == 0 && duds == 3 { println!("        火球沒有用，改用劍"); }
            }
            Turn::Cover => {
                // 躲起來牠們看不到人就會靠過來。太久沒來就露個臉
                let show = peek.elapsed() > Duration::from_secs(12);
                let to = if show { n.f } else { n.c };
                if me != to { act::walk(bot, to).await?; }
                still(bot);
                bot.wait_ticks(if show { 20 } else { 5 }).await;
                if show { peek = Instant::now(); }
            }
        }
    }
    println!("        打完了，打倒 {kills} 隻，血 {:.1}", bot.health()?);
    Ok(())
}
/// 出遠門要帶的，其他的都先放家裡
pub fn kit(k: ItemKind, goal: Goal) -> bool {
    use ItemKind::*;
    if matches!(k, EnderEye | Bow | Arrow | SpectralArrow) { return goal == Goal::Gate; }
    if matches!(k, GoldenBoots | GoldenHelmet) { return goal != Goal::Gate; }
    matches!(k, Dirt | CoarseDirt | Cobblestone | CobbledDeepslate | StonePickaxe | IronPickaxe | IronSword | IronAxe | StoneAxe | FlintAndSteel | Shield | Potion | SplashPotion | Bread | CookedBeef | CookedPorkchop | CookedMutton | CookedChicken)
}
/// 帶的東西夠不夠
pub fn ready(bot: &Client) -> Try {
    let picks = act::count(bot, &vec![ItemKind::StonePickaxe, ItemKind::IronPickaxe].into())?;
    if !act::strong(bot)? { return Err("沒有好的劍，不去".into()); }
    let n = trek::blocks(bot)?;
    if n < BLOCKS * 3 { return Err(format!("只有 {n} 塊土和石頭，搭橋和圍牆要 {} 塊", BLOCKS * 3).into()); }
    let food = act::count(bot, &act::food())?;
    if food < 16 { return Err(format!("只有 {food} 份食物，要 16 份").into()); }
    if picks < PICKS { return Err(format!("只有 {picks} 把石鎬，要 {PICKS} 把").into()); }
    if !hell::shielded(bot)? { return Err("沒有盾牌".into()); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use BlockKind::*;

    /// 站在懸崖邊要退到裡面才圍得起來，不往怪物那邊退
    #[test]
    fn steps_back_from_the_edge() {
        let floor = |p: BlockPos| Some(if p.y < 60 && p.x <= 0 { Netherrack } else { Air }.into());
        let me = BlockPos::new(0, 60, 0);
        assert_eq!(ledge(floor, me.west(1), &[]), Some((vec![], None)), "圍得起來就不用動");
        assert_eq!(ledge(floor, me, &[]), Some((vec![me.west(1)], None)));
        assert!(ledge(floor, me, &[me.west(3)]).is_none_or(|p| !p.0.contains(&me.west(1))), "怪物在那邊");
        // 一格寬的橋上，要退回 2 步外的地面
        let bridge = |p: BlockPos| Some(if p.y == 59 && (p.z == 0 || p.x <= -2) { Netherrack } else { Air }.into());
        assert_eq!(ledge(bridge, me, &[]), Some((vec![me.west(1), me.west(2)], None)));
        let pole = |p: BlockPos| Some(if p == me.down(1) { Netherrack } else { Air }.into());
        assert_eq!(ledge(pole, me, &[]), None);
        // 真的發生過的：南邊是傳送門，東邊是岩壁，就挖進去；沒有岩壁就走遠一步
        let gate = |wall: bool| move |p: BlockPos| Some(if p.z == 1 && p.x.abs() <= 1 && p.y >= 60 && p.y < 63 { NetherPortal } else if p.y < 60 || wall && p.x >= 1 { Netherrack } else { Air }.into());
        let (path, hole) = ledge(gate(true), me, &[me.north(12)]).unwrap();
        assert!(!path.is_empty() || hole.is_some(), "傳送門旁邊圍不起來");
        let (path, _) = ledge(gate(false), me, &[me.north(12)]).unwrap();
        assert!(!path.is_empty(), "平地上要離開傳送門旁邊");
        // 岩壁裡的小房間，一面是傳送門，三面是石頭：只能挖進去
        let room = |p: BlockPos| Some(if p == me || p == me.up(1) { Air } else if p == me.south(1) || p == me.south(1).up(1) { NetherPortal } else { Netherrack }.into());
        let (path, hole) = ledge(room, me, &[]).unwrap();
        assert!(path.is_empty() && hole.is_some_and(|c| c.y == me.y && c != me.south(1)));
    }
    /// 平台上的掩體：圍好以後 c 完全看不到外面，f 只看得到前面；怪物走不進來
    #[test]
    fn the_nook_hides_and_shoots() {
        let floor = |p: BlockPos| Some(if p.y < 60 { NetherBricks } else { Air }.into());
        let f = BlockPos::new(0, 60, 0);
        for foe in [(10, 62, 3), (-9, 61, 0), (2, 63, 12), (-3, 60, -8)].map(|(x, y, z)| BlockPos::new(x, y, z)) {
            let n = nook(floor, f, foe).unwrap();
            assert_eq!(n.walls.len(), 11);
            let put: HashSet<BlockPos> = n.walls.iter().copied().chain(n.roofs()).collect();
            let at = |p: BlockPos| if put.contains(&p) { Some(Cobblestone.into()) } else { floor(p) };
            let eye = |p: BlockPos| p.center_bottom().up(1.62);
            let mark = foe.center_bottom().up(1.);
            assert!(magic::clear(at, eye(n.f), mark), "{foe:?} 從窗口看不到");
            // 從外面幾乎都打不到 c 裡的人，只有斜斜對著窗口的幾格
            let mut leaks = vec![];
            for x in -12..=12 { for y in 58..=70 { for z in -12..=12 {
                let p = BlockPos::new(x, y, z);
                if at(p) == Some(Air.into()) && apart(p, n.f) > 3 && p != n.c { for h in [0.3, 0.9, 1.6] {
                    // 火球有 0.3 格寬，兩邊都過得去才打得到。只看一條線的話，45 度會從兩塊牆的角縫穿過去
                    let hit = [(0.15, 0.15), (0.15, -0.15), (-0.15, 0.15), (-0.15, -0.15)].iter().all(|&(a, b)| { let o = Vec3::new(a, 0., b); magic::clear(at, p.center() + o, n.c.center_bottom().up(h) + o) });
                    if hit { leaks.push((p, h)); }
                } }
            } } }
            assert!(leaks.len() < 200, "{} 格打得到 c", leaks.len());
            // 兩格高的走不進來
            let mut todo = vec![n.f];
            let mut seen = HashSet::from([n.f]);
            while let Some(p) = todo.pop() { for w in [(1, 0), (-1, 0), (0, 1), (0, -1)] { let q = after(p, w); if trek::free(at, q) && trek::free(at, q.up(1)) && seen.insert(q) { todo.push(q); } } }
            assert_eq!(seen, HashSet::from([n.f, n.c]));
        }
    }
    /// 照 raise 的順序，每一塊都要從站的地方點得到
    #[test]
    fn every_block_of_the_nook_can_be_placed() {
        for d in [(6, 0), (-6, 0), (0, 6), (0, -6)] {
            let (_keep, chunks) = act::tests::flat(&[]);
            let f = BlockPos::new(8, 70, 8);
            let n = nook(|p| chunks.get_block_state(p), f, after(f, d)).unwrap();
            let put = |spot: BlockPos, up: f64, p: BlockPos| {
                let got = act::grip(&chunks, spot.center_bottom().up(up + 1.62), 4.5, p).is_some();
                if got { chunks.set_block_state(p, Cobblestone.into()); }
                got
            };
            for spot in [n.c, n.f] { for &p in &n.walls { if (p.x - spot.x).abs() + (p.z - spot.z).abs() == 1 { assert!(put(spot, 0., p), "從 {spot:?} 放不到 {p:?}"); } } }
            let [top, side] = n.roofs();
            assert!(!put(n.f, 0., top), "沒東西貼，要先站高");
            assert!(put(n.f, 1., after(n.f, (-n.d.0, -n.d.1)).up(2)));
            assert!(put(n.f, 0., top) && put(n.c, 0., side));
        }
    }
    /// 旁邊是懸崖、頭上有岩漿、看不到怪物，都不蓋
    #[test]
    fn picks_a_good_spot_for_the_nook() {
        let foe = BlockPos::new(10, 61, 0);
        let f = BlockPos::new(0, 60, 0);
        let on = |put: HashMap<BlockPos, BlockKind>, wide: i32| move |p: BlockPos| Some(put.get(&p).copied().unwrap_or(if p.y < 60 && p.z.abs() <= wide { NetherBricks } else { Air }).into());
        let empty = on(HashMap::new(), 5);
        assert!(nook(&empty, f, foe).is_some());
        let thin = on(HashMap::new(), 0);
        assert!(nook(&thin, f, foe).is_none(), "一格寬的橋上圍不了");
        let hot = on(HashMap::from([(f.up(3), Lava)]), 5);
        assert!(nook(&hot, f, foe).is_none());
        let wall: HashMap<_, _> = (-9..=9).flat_map(|z| (60..70).map(move |y| (BlockPos::new(5, y, z), Netherrack))).collect();
        assert!(nook(&on(wall, 5), f, foe).is_none());
    }
    /// 血少先補，補到夠才出來；貼近的用劍；火球沒用就躲著等牠靠過來
    #[test]
    fn heals_before_fighting() {
        assert_eq!(choose(14., 31., false, true, true, true), Turn::Heal);
        assert_eq!(choose(22., 31., true, true, true, true), Turn::Heal);
        assert_eq!(choose(22., 31., false, true, true, true), Turn::Slash);
        assert_eq!(choose(30., 31., true, false, true, true), Turn::Cast);
        assert_eq!(choose(30., 31., false, false, true, false), Turn::Cover);
        assert_eq!(choose(30., 31., false, false, false, true), Turn::Cover);
    }
    /// 沒看過的方向優先，不通的不去；走很多段不會一直繞同一圈
    #[test]
    fn searches_new_places() {
        let mut n = Notes::default();
        let (mut me, mut way) = (BlockPos::new(0, 60, 0), 0.);
        n.mark(me);
        for _ in 0..40 { way = n.way(me, way, &[]).unwrap(); me = leg(me, way, 30.); n.mark(me); }
        assert!(n.seen.len() > 400, "40 段只看了 {} 個區塊", n.seen.len());
        let all: Vec<_> = (0..16).map(|k| (me, k as f64 * 22.5)).collect();
        assert!(n.way(me, 0., &all).is_none());
        assert!(n.way(me, 0., &all[1..]).is_some_and(|w| w == 0.));
        n.add(&[BlockPos::new(0, 70, 0), BlockPos::new(1, 70, 0), BlockPos::new(20, 70, 0)]);
        assert_eq!(n.tops.len(), 2);
        n.been.push(BlockPos::new(2, 70, 0));
        assert_eq!(n.next(BlockPos::new(0, 70, 0)), Some(BlockPos::new(20, 70, 0)));
    }
    /// 要塞被牆擋住就不知道，拆掉牆才看得到
    #[test]
    fn sees_only_what_is_in_sight() {
        use azalea::world::{Chunk, PartialChunkStorage};
        let (mut near, mut chunks) = (PartialChunkStorage::default(), ChunkStorage::default());
        near.set(&ChunkPos::new(0, 0), Some(Chunk::default()), &mut chunks);
        for y in 60..64 { for z in 0..16 { chunks.set_block_state(BlockPos::new(14, y, z), NetherBricks.into()); chunks.set_block_state(BlockPos::new(8, y, z), Netherrack.into()); } }
        for x in 0..16 { for z in 0..16 { for y in [59, 64] { chunks.set_block_state(BlockPos::new(x, y, z), Netherrack.into()); } } }
        let eye = Vec3::new(2.5, 61.62, 8.5);
        assert!(spy(&chunks, eye, 20..120, |k| k == NetherBricks).is_empty());
        for y in 60..64 { chunks.set_block_state(BlockPos::new(8, y, 8), Air.into()); }
        assert!(!spy(&chunks, eye, 20..120, |k| k == NetherBricks).is_empty());
    }
}
