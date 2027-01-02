//! 從家旁邊往地底挖：找岩漿池做黑曜石，或挖蓋東西要的石頭。
//! 整路都在石頭裡走，寧可多挖也不走進洞穴、不挖破洞穴的牆；破了就馬上補，走過的地方也堵起來，怪物才過不來。
//! 不透視：岩漿露在空氣裡會冒泡，遊戲裡 16 格內都聽得到，聽到了才往那邊挖
use crate::{act::{self, Try}, boxes, go::{self, Move, Rules, Way}, nether::{self, Bank, FRAME}, see::{self, Fence}};
use azalea::{BlockPos, block::BlockState, prelude::*, registry::builtin::{BlockKind, ItemKind, MobEffect}};
use mc_self_learn::world::{Block, DIRS};
use std::{collections::{HashMap, HashSet}, slice::from_ref, sync::atomic::{AtomicBool, Ordering::Relaxed}};

/// 腳站的高度。遊戲裡 y -55 以下的洞穴都裝滿岩漿，在這一層往前挖，池子剛好在腳下一格
const LEVEL: i32 = -54;
/// 幾格內聽得到岩漿冒泡
const EAR: i32 = 16;
/// 聽到幾格以上才去，太少的不夠做一個門
const LOUD: i32 = 6;
/// 一次挖幾格。挖完就讓外面看一下怪物、血和背包
pub const LEG: i32 = 8;
/// 挖開一格石頭算 4，走過洞穴一格算這麼多
const CAVE: u32 = 30;
/// 挖破洞穴的牆，每通一格算這麼多。用家附近的地形算過：不算的話一趟平均破 64 格，算 80 剩 0.2 格，時間差不多
const MOUTH: u32 = 80;
/// 看得到人的怪物在幾格內就停手，先把自己封起來
const ALERT: f64 = 12.;
/// 還要挖這麼多個以上，才吃一個挖得快的
const FEAST: i32 = 64;
/// 離現在的位置幾格以內可以挖
const WIDE: i32 = 12;
/// 一趟最多幾 tick，20 分鐘
const LONG: u32 = 24_000;
/// 洞口往下補幾層，之後才不會有人挖開地面就掉下去
const LIDS: i32 = 4;
/// 連續幾次沒做成就不挖了
const FAILS: u32 = 6;

/// 挖石頭在哪一層：y 0 以下是深板岩，以上是石頭。金礦在 y -16 最多，地獄的遠古遺骸在 y 15 附近最多
const LAYERS: [(ItemKind, i32); 4] = [(ItemKind::CobbledDeepslate, -20), (ItemKind::Cobblestone, 24), (ItemKind::RawGold, -16), (ItemKind::AncientDebris, 15)];
/// 正在挖蓋東西的石頭：先用鐵鎬，再用石鎬，鑽石鎬留著挖黑曜石
pub static PLAIN: AtomicBool = AtomicBool::new(false);
/// 身上有鐵鎬或鑽石鎬。沒有的話，鑽石和金礦挖了什麼都不會掉，先留著
static FINE: AtomicBool = AtomicBool::new(false);
/// 身上有鑽石鎬，挖得動遠古遺骸
static HARD: AtomicBool = AtomicBool::new(false);
/// 煤不夠燒石磚，路上看到的煤礦也挖
static COLD: AtomicBool = AtomicBool::new(false);
/// 做鐵鎬的鐵不夠多，路上看到的鐵礦也挖
static RUST: AtomicBool = AtomicBool::new(false);
/// 蓋白牆缺方解石。它只長在晶洞的殼裡，外面包著一層平滑玄武岩
static PALE: AtomicBool = AtomicBool::new(false);
/// 鐵錠和粗鐵不到這麼多就順路挖。一把鐵鎬 3 個，挖 250 塊石頭
const ORE: i32 = 128;
/// 煤不到這麼多就順路挖。換淺色石牆要燒三千多塊石頭，一個煤燒 8 塊
const FUEL: i32 = 512;
/// 值得特地挖的礦：青金石附魔用，鑽石和金子要鐵鎬，煤和鐵不夠才挖
fn gem(k: BlockKind) -> bool { prize(k, HARD.load(Relaxed), COLD.load(Relaxed), FINE.load(Relaxed), RUST.load(Relaxed)) || PALE.load(Relaxed) && matches!(k, BlockKind::Calcite | BlockKind::SmoothBasalt) }
fn prize(k: BlockKind, hard: bool, cold: bool, fine: bool, rust: bool) -> bool {
    use BlockKind::*;
    match k {
        LapisOre | DeepslateLapisOre => true,
        AncientDebris => hard,
        CoalOre | DeepslateCoalOre => cold,
        IronOre | DeepslateIronOre => rust,
        DiamondOre | DeepslateDiamondOre | GoldOre | DeepslateGoldOre => fine,
        _ => false,
    }
}

/// 聽得到的岩漿裡最近的一池，和聽到幾格。bad 是去過不行的
fn hear(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos, bad: &[BlockPos]) -> Option<(BlockPos, i32)> {
    let r = || -EAR..=EAR;
    let mut all: Vec<BlockPos> = r().flat_map(|x| r().flat_map(move |y| r().map(move |z| me + BlockPos::new(x, y, z)))).filter(|p| p.distance_squared_to(me) <= EAR * EAR)
        .filter(|&p| at(p).is_some_and(nether::source) && at(p.up(1)).is_some_and(|s| s.is_air()) && !bad.iter().any(|&b| nether::same(b, p))).collect();
    all.sort_by_key(|p| (p.distance_squared_to(me), p.x, p.z));
    all.iter().find_map(|&p| { let n = all.iter().filter(|q| q.y == p.y && nether::apart(**q, p) <= 6).count() as i32; (n >= LOUD).then_some((p, n)) })
}

/// 接下來要做的：照這條路挖、在這個岸邊做黑曜石，或四面都挖不過去
enum Next { Go(Vec<Move>), Work(Bank), Stuck }

/// 往地底挖一趟
pub struct Trip { begin: u32, /** 上一段做完站在哪裡 */ at: BlockPos, /** 現在往哪邊挖，和上次挖得過去的是哪邊 */ way: usize, from: usize, /** 哪幾邊剛試過不行 */ tried: u8, fails: u32, pool: Option<BlockPos>, /** 還缺幾個黑曜石 */ need: i32, bad: Vec<BlockPos>, /** 挖到一半被怪物打斷的岸邊 */ again: Option<Bank>, /** 找好的路還沒走完的部分，和從哪裡接著走 */ rest: (BlockPos, Vec<Move>), /** 不找岩漿，挖這種石頭，和挖過的格子 */ rock: Option<ItemKind>, dug: HashSet<BlockPos>, /** 缺錢，看到能賣的石頭就挖 */ coins: bool, /** 去挖過的 */ went: HashSet<BlockPos> }
impl Trip {
    /// way 是到了底下先往哪邊挖，pool 是已經知道的池子
    pub fn new(begin: u32, at: BlockPos, way: usize, pool: Option<BlockPos>) -> Self { Trip { begin, at, way, from: way, tried: 0, fails: 0, pool, need: FRAME, bad: vec![], again: None, rest: (at, vec![]), rock: None, dug: HashSet::new(), coins: false, went: HashSet::new() } }
    /// 挖一趟石頭
    pub fn quarry(begin: u32, at: BlockPos, way: usize, rock: ItemKind) -> Self { Trip { rock: Some(rock), ..Trip::new(begin, at, way, None) } }
    pub fn rock(&self) -> Option<ItemKind> { self.rock }
    pub fn late(&self, now: u32) -> bool { now >= self.begin + LONG }
    /// p 有精英怪：附近的池子不去了，也換一邊挖
    pub fn avoid(&mut self, p: BlockPos) {
        self.rest.1.clear();
        if self.pool.is_some_and(|q| nether::apart(p, q) <= 24) { self.skip(); }
        self.turn();
    }
    /// 這一池不要了
    fn skip(&mut self) { self.bad.extend(self.pool.take()); }
    /// 這邊不行，先換左右，最後才回頭。回傳還有沒有沒試過的
    fn turn(&mut self) -> bool {
        self.tried |= 1 << self.way;
        let next = [self.from ^ 2, self.from ^ 3, self.from ^ 1].into_iter().find(|w| self.tried >> w & 1 == 0);
        if let Some(w) = next { self.way = w; }
        next.is_some()
    }
    /// at 是四周的世界，挖不得的地方要先換掉
    fn next(&mut self, at: impl Fn(BlockPos) -> Option<BlockState> + Copy, me: BlockPos) -> Next {
        let seek = |goal: BlockPos, dig: i32, done: &dyn Fn(BlockPos) -> bool| go::seek(at, me, me, goal, done, &Rules { dig, room: LEG + 4, cave: CAVE, mouth: MOUTH, shun: &|at, p| nether::beside(at, p) });
        if let Some(b) = self.again.take().filter(|b| b.stand == me) { return Next::Work(b); }
        // 找好的路走完才找下一條。每走一段就重找的話，繞路繞到一半又會繞回來，模擬裡 96 趟有 15 趟這樣打轉到時間到
        let (from, rest) = std::mem::replace(&mut self.rest, (me, vec![]));
        let known = self.pool.is_some();
        // 這趟要到哪一層
        let deep = self.rock.and_then(|r| LAYERS.iter().find(|l| l.0 == r)).map(|l| l.1);
        // 隧道牆上露出來的青金石、鑽石和金礦先挖，再往前；缺錢的話花崗岩和閃長岩也挖，到了要去的那一層才挖。同一格只去一次。
        // 真的發生過：去挖深板岩，路上看到能賣的石頭就一直挖，八趟都在 y 50 上下把鎬用完，一塊深板岩都沒帶回來
        if self.rock.is_some() {
            let vein = vein(at, me, &self.dug, &self.went, self.coins && deep.is_none_or(|d| me.y <= d + LEG));
            if let Some((q, path)) = vein.into_iter().take(8).find_map(|q| Some((q, seek(q, WIDE, &|p| p == q || p.up(1) == q)?))) { self.went.insert(q); return Next::Go(path); }
        }
        if self.pool.is_none() && self.rock.is_none() { self.pool = hear(at, me, &self.bad).map(|a| a.0); }
        if from == me && !rest.is_empty() && known == self.pool.is_some() && sound(at, me, &rest) { return Next::Go(rest); }
        if let Some(pool) = self.pool.filter(|p| nether::apart(me, *p) <= EAR && (me.y - p.y).abs() <= EAR) {
            let all = nether::banks(at, pool, true);
            let few = nether::LEAST.min(self.need).max(1); // 只差兩三個的話，小一點的岸邊也好
            let most = all.iter().map(|a| a.0).max().unwrap_or(0).min(self.need.max(few));
            // 先看挖得最多的岸邊。路上會通到洞穴的話，寧可去挖得少一點的
            let mut best: Option<(usize, Vec<Move>)> = None;
            for least in [most, few] {
                let good: HashMap<BlockPos, Bank> = all.iter().filter(|a| a.0 >= least.max(few)).map(|a| (a.1.stand, a.1)).collect();
                if let Some(b) = good.get(&me) { return Next::Work(*b); }
                if let Some(path) = seek(pool.up(1), EAR * 2, &|p| good.contains_key(&p)) { let n = bare(at, me, &path); if best.as_ref().is_none_or(|b| n < b.0) { best = Some((n, path)); } }
                if best.as_ref().is_some_and(|b| b.0 == 0) { break; }
            }
            if let Some((_, path)) = best { return Next::Go(path); }
            self.skip();
        }
        // 先到那一層的高度，再往前挖
        let deep = deep.unwrap_or(self.pool.map_or(LEVEL, |p| p.y + 1));
        if me.y > deep {
            let to = (me.y - LEG).max(deep);
            if let Some(path) = seek(me.down(LEG), WIDE, &|p| p.y <= to) { return Next::Go(path); }
        }
        if let Some(p) = self.pool { let d = p - me; self.way = (0..4).max_by_key(|&w| DIRS[w].0 * d.x + DIRS[w].1 * d.z).unwrap(); }
        let level = me.y.max(deep);
        // 往這邊會碰到洞穴的話，也看看左右，挑最碰不到的
        let mut best: Option<(usize, usize, Vec<Move>)> = None;
        loop {
            let (dx, dz) = DIRS[self.way];
            let along = |p: BlockPos| (p.x - me.x) * dx + (p.z - me.z) * dz >= LEG;
            let path = [0, LEG].into_iter().find_map(|off| seek(me + BlockPos::new(dx * LEG, 0, dz * LEG), WIDE, &|p| along(p) && (p.y - level).abs() <= off));
            if let Some(path) = path { let n = bare(at, me, &path); if best.as_ref().is_none_or(|b| n < b.0) { best = Some((n, self.way, path)); } }
            if best.as_ref().is_some_and(|b| b.0 == 0) || !self.turn() { break; }
        }
        let Some((_, way, path)) = best else { return Next::Stuck };
        (self.way, self.from, self.tried) = (way, way, 1 << (way ^ 1));
        Next::Go(path)
    }
    /// 做一小段。回傳還要不要繼續挖，want 是身上要有幾個黑曜石
    pub async fn step(&mut self, bot: &Client, fence: &Fence, want: i32) -> Try<bool> {
        let more = self.leg(bot, fence, want).await;
        self.at = see::block_at(bot.position()?);
        more
    }
    async fn leg(&mut self, bot: &Client, fence: &Fence, want: i32) -> Try<bool> {
        self.coins = crate::coin::saving();
        let what = self.rock.unwrap_or(ItemKind::Obsidian);
        let have = || act::count(bot, &vec![what].into());
        let (me, had) = (see::block_at(bot.position()?), have()?);
        if had >= want { return Ok(false); }
        self.need = want - had;
        crate::mood::topic(match what { ItemKind::RawGold => "挖金子", ItemKind::AncientDebris => "挖遺骸", ItemKind::Obsidian => "做黑曜石", _ => "挖石頭" }, self.need.max(0) as usize);
        // 一池挖完了，附近還有以前沒挖完的就先回去
        if self.pool.is_none() && self.rock.is_none() && let Some(p) = nether::known(me, &self.bad) { println!("        回去挖 {} {} {} 那一池", p.x, p.y, p.z); self.pool = Some(p); self.rest.1.clear(); }
        let knew = self.pool;
        // 中途被傳送回家的話就算結束，不然會在家門口往下挖
        if self.at.distance_squared_to(me) > 24 * 24 { return Err("已經不在地底了".into()); }
        if self.rock.is_none() && act::count(bot, &ItemKind::WaterBucket.into())? == 0 { return Err("沒有水了".into()); }
        if self.rock.is_some() {
            if act::full(bot)? { act::tidy(bot, self.way, me).await?; }
            if act::full(bot)? { return Err("背包滿了".into()); }
            crate::trek::picks(bot, me).await?;
            // 要挖的還多，就吃一個挖得快的
            if self.need >= FEAST && let Err(e) = crate::feast::perk(bot, MobEffect::Haste).await { println!("        {e}"); }
        }
        let next = {
            let world = bot.world()?;
            let world = world.read();
            let at = |p| world.get_block_state(p);
            let built = nether::others(at, me, WIDE, fence);
            self.next(|p| go::spare(at, fence, &built, p), me)
        };
        if let Some(p) = knew.filter(|p| self.pool != Some(*p)) { nether::spent(p); }
        if let Some(p) = self.pool.filter(|p| knew != Some(*p)) { println!("        聽到岩漿冒泡的聲音，在 {} {} {} 附近", p.x, p.y, p.z); }
        let did = match next {
            Next::Stuck => return Err("四面都挖不過去".into()),
            Next::Work(spot) => {
                nether::note(spot.water.down(1)); // 中途被打斷的話，下一趟直接挖回來
                // 真的發生過：挖到池子邊才發現背包滿了，撿不起來，還把池子當成挖完了
                if had == 0 && act::full(bot)? { act::tidy(bot, self.way, me).await?; }
                if had == 0 && act::full(bot)? { return Err("背包滿了，先回家放東西".into()); }
                let did = nether::harvest(bot, fence, spot, want).await;
                // 只是有怪物或受傷的話，等一下再來
                self.again = did.as_ref().is_err_and(scary).then_some(spot);
                if have()? == had && self.again.is_none() { println!("        這一池挖不到了，再找別的"); nether::forget(spot.water); self.skip(); }
                did
            }
            Next::Go(path) => {
                let leg = &path[..path.len().min(LEG as usize)];
                let to = leg.last().map_or(me, |m| m.to);
                println!("        在 {} {} {}，挖到 {} {} {}", me.x, me.y, me.z, to.x, to.y, to.z);
                PLAIN.store(self.rock.is_some(), Relaxed);
                let hard = act::count(bot, &vec![ItemKind::DiamondPickaxe, ItemKind::NetheritePickaxe].into())? > 0;
                HARD.store(hard, Relaxed);
                FINE.store(hard || act::count(bot, &vec![ItemKind::IronPickaxe].into())? > 0, Relaxed);
                COLD.store(act::count(bot, &vec![ItemKind::Coal, ItemKind::Charcoal].into())? + boxes::holds("coal") + boxes::holds("charcoal") < FUEL, Relaxed);
                RUST.store(act::count(bot, &vec![ItemKind::IronIngot, ItemKind::RawIron].into())? + boxes::holds("iron_ingot") + boxes::holds("raw_iron") < ORE, Relaxed);
                PALE.store(crate::stock::WANT.lock().unwrap().contains(&ItemKind::Calcite), Relaxed);
                let wide = self.rock.map(|_| &mut self.dug);
                let did = tokio::select! { d = bore(bot, &path, wide) => d, d = alarm(bot) => d };
                PLAIN.store(false, Relaxed);
                act::press(bot, (None, false));
                // 別人的領地挖不動，換一邊
                if did.as_ref().is_err_and(|e| e.to_string() == act::DENIED) { self.turn(); }
                if did.is_ok() { plug(bot, leg).await?; self.rest = (to, path[leg.len()..].to_vec()); }
                did
            }
        };
        let Err(e) = did else { self.fails = 0; return Ok(true) };
        println!("        {e}");
        self.fails += 1;
        if scary(&e) { hide(bot).await?; }
        if self.fails >= FAILS { Err(format!("連續 {FAILS} 次沒做成").into()) } else { Ok(true) }
    }
}
/// 在地獄從門旁邊往下挖到 y 15，再往前挖遠古遺骸，挖到身上有 want 塊或時間到。
/// 不透視：隧道牆上露出來的才挖。用石鎬開路，鑽石鎬只挖遺骸
pub async fn debris(bot: &Client, want: i32, minutes: u64) -> Try {
    let what = || act::count(bot, &vec![ItemKind::AncientDebris].into());
    let (begin, fence) = (std::time::Instant::now(), Fence::default());
    let mut trip = Trip::quarry(crate::TICKS.load(Relaxed), see::block_at(bot.position()?), (crate::TICKS.load(Relaxed) % 4) as usize, ItemKind::AncientDebris);
    let did = loop {
        if bot.health()? <= 0. { return Err("死在地獄裡了".into()); }
        if begin.elapsed().as_secs() > minutes * 60 { break "時間到了".to_string(); }
        if !act::has_food(bot) { break "沒東西吃了".into(); }
        if bot.hunger()?.food <= 14 { act::eat(bot).await?; }
        match tokio::time::timeout(std::time::Duration::from_secs(300), trip.step(bot, &fence, want)).await { Ok(Ok(true)) => {} Ok(Ok(false)) => break "挖夠了".into(), Ok(Err(e)) => break e.to_string(), Err(_) => break "這一段做太久".into() }
    };
    act::press(bot, (None, false));
    let got = what()?;
    println!("        挖了 {} 分鐘，拿到 {got} 塊遠古遺骸：{did}", begin.elapsed().as_secs() / 60);
    crate::trace::mark(&format!("地獄：{} 秒，{got} 塊遠古遺骸，{did}", begin.elapsed().as_secs()));
    if got > 0 { Ok(()) } else { Err(did.into()) }
}
/// 是因為有怪物或受傷才停的，不是做不到
pub fn scary(e: &Box<dyn std::error::Error + Send + Sync>) -> bool { [act::DISTURBED, nether::WOUNDED].contains(&&*e.to_string()) }
/// 被打，或附近有怪物看得到人，就結束。
/// 真的發生過：第一隻苦力怕炸到以後還照原路挖，4 秒內又炸兩次，死了
pub async fn alarm(bot: &Client) -> Try {
    let hp = bot.health()?;
    loop {
        bot.wait_ticks(2).await;
        if bot.health()? < hp - 0.9 { return Err(nether::WOUNDED.into()); }
        if crate::magic::seen(bot)?.first().is_some_and(|f| f.0 <= ALERT) { return Err(act::DISTURBED.into()); }
    }
}
/// 把四面和頭頂封起來，怪物來的那面先封，在裡面吃東西回血。封不住就傳送回家
pub async fn hide(bot: &Client) -> Try {
    let me = see::block_at(bot.position()?);
    let d = crate::magic::seen(bot)?.first().map_or(me, |f| f.2) - me;
    let (put, shut) = act::shell(bot, me, (0..4).max_by_key(|&w| DIRS[w].0 * d.x + DIRS[w].1 * d.z).unwrap()).await?;
    println!("        把自己封起來，放了 {} 塊，{}，血 {:.1}", put.len(), if shut { "四面都堵住了" } else { "還有洞" }, bot.health()?);
    if shut && act::mend(bot).await.is_ok() { return Ok(()); }
    if go::retreat(bot).await? { return Err("躲不掉，傳送回家了".into()); }
    Err("躲不掉，也不能傳送".into())
}
/// 從 me 走這條路還能走：要挖的還在，其他的還空著（頭會經過的也是），腳下是實的，旁邊沒有流出岩漿
fn sound(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, me: BlockPos, path: &[Move]) -> bool {
    let full = |p: BlockPos| at(p).is_some_and(|s| see::solid(s).is_some());
    let mut from = me;
    path.iter().all(|m| { let over = head(from, m); from = m.to; !nether::beside(at, m.to) && full(m.to.down(1)) && m.dig.iter().all(|&p| full(p)) && go::clear(at, &m.dig, |_| false).is_some()
        && (m.way == Way::Down || [m.to, m.to.up(1)].into_iter().chain(over).all(|p| m.dig.contains(&p) || !full(p))) })
}
/// 照 path 走會暴露在洞穴裡幾次：挖破幾格牆，加上在洞穴裡走幾步
pub fn bare(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos, path: &[Move]) -> usize {
    let mut from = me;
    path.iter().map(|m| { let n = if m.way == Way::Walk && m.dig.is_empty() { 1 } else { go::mouths(&at, from, if m.way == Way::Down { from_ref(&m.to) } else { &m.dig }).len() }; from = m.to; n }).sum()
}
/// 從 from 走 m 這一步，頭會經過、但不在 to 上面的那一格：跳上去是自己頭頂，走下來是前面那格的上面
fn head(from: BlockPos, m: &Move) -> Option<BlockPos> { match m.to.y - from.y { 1 => Some(from.up(2)), -1 => Some(m.to.up(2)), _ => None } }
#[cfg(test)]
thread_local! { /** 測試用：照舊的做法，頭頂那格也補 */ static BUMPY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
/// 做完 path 的第一步，身邊通到洞穴、要補起來的格子。後面要走的不補，頭會經過的也要等走過去才補。
/// 真的發生過：把自己頭頂補起來，下一步要往上跳，一直撞頭，一格站了 30 秒，一趟五次。
/// 本來就在洞穴裡走的也不補，快點走過去比較安全。
/// 底下是岩漿的也不補：怪物走不過來，補了反而把等一下要用的岸邊堵住，模擬裡會在池子旁邊一直繞
fn leaks(at: impl Fn(BlockPos) -> Option<BlockState>, from: BlockPos, path: &[Move]) -> Vec<BlockPos> {
    let [m, rest @ ..] = path else { return vec![] };
    if m.way == Way::Walk && m.dig.is_empty() { return vec![]; }
    let mut all = go::mouths(&at, from, &[&m.dig[..], &[m.to, m.to.up(1)]].concat());
    let lava = |q: BlockPos| (1..8).map(|n| q.down(n)).find_map(|p| at(p).filter(|s| !s.is_air())).is_some_and(nether::source);
    let mut from = m.to;
    let over: Vec<BlockPos> = rest.iter().filter_map(|n| { let p = head(from, n); from = n.to; p }).collect();
    #[cfg(test)]
    let over = if BUMPY.get() { vec![] } else { over };
    all.retain(|&q| !lava(q) && !over.contains(&q) && !rest.iter().any(|n| q == n.to || q == n.to.up(1)));
    all
}
/// 自己挖的隧道看得到的礦，缺錢（coins）的話花崗岩和閃長岩也算，近的在前面。went 是去過的
fn vein(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos, dug: &HashSet<BlockPos>, went: &HashSet<BlockPos>, coins: bool) -> Vec<BlockPos> {
    let all: HashSet<BlockPos> = dug.iter().filter(|p| p.distance_squared_to(me) <= WIDE * WIDE).flat_map(|p| [p.up(1), p.down(1), p.north(1), p.south(1), p.east(1), p.west(1)])
        .filter(|q| !dug.contains(q) && !went.contains(q) && at(*q).is_some_and(|s| { let k = BlockKind::from(s); gem(k) || coins && matches!(k, BlockKind::Granite | BlockKind::Diorite) })).collect();
    let mut all: Vec<BlockPos> = all.into_iter().collect();
    // 平滑玄武岩只是用來找方解石的，看得到別的就先挖別的
    all.sort_by_key(|q| (at(*q).is_some_and(|s| BlockKind::from(s) == BlockKind::SmoothBasalt), q.distance_squared_to(me), q.x, q.y, q.z));
    all
}
/// 站在 to，隧道左右和頭上還可以多挖哪幾格。走到這一步的方向是從 from 來的，dug 是這趟自己挖空的。
/// 旁邊通到洞穴、有水或岩漿、上面有沙子的都不挖，rest 是後面還要走的，要踩的地板也不挖
fn sides(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, from: BlockPos, to: BlockPos, rest: &[Move], dug: &HashSet<BlockPos>) -> Vec<BlockPos> {
    let d = to - from;
    if d.y != 0 { return vec![]; }
    let ore = |s: BlockState| { let k = BlockKind::from(s); matches!(k, BlockKind::Stone | BlockKind::Deepslate | BlockKind::Andesite | BlockKind::Tuff | BlockKind::Netherrack | BlockKind::Basalt | BlockKind::Blackstone) || gem(k) || k.to_str().ends_with("_ore") && !k.to_str().contains("diamond") && !k.to_str().contains("gold") || crate::coin::prey(k) };
    [(d.z, 1, d.x), (-d.z, 1, -d.x), (d.z, 0, d.x), (-d.z, 0, -d.x), (0, 2, 0)].map(|(x, y, z)| to + BlockPos::new(x, y, z)).into_iter().filter(|&p| {
        at(p).is_some_and(ore) && !rest.iter().any(|m| m.to.down(1) == p) && go::clear(at, from_ref(&p), |_| false).is_some() && !nether::beside(at, p)
            && [p.up(1), p.down(1), p.north(1), p.south(1), p.east(1), p.west(1)].iter().all(|q| dug.contains(q) || at(*q).is_some_and(|s| see::solid(s).is_some()))
    }).collect()
}
/// 倒數第二步的左右不挖，之後才堵得住
fn widen(n: usize, len: usize) -> bool { n + 2 != len.min(LEG as usize) }
/// 照 path 挖 LEG 步，挖破洞穴的牆就馬上補。wide 是連左右一起挖，和這趟挖空的格子
pub async fn bore(bot: &Client, path: &[Move], mut wide: Option<&mut HashSet<BlockPos>>) -> Try {
    for (n, m) in path.iter().enumerate().take(LEG as usize) {
        let from = see::block_at(bot.position()?);
        let leaks = { let world = bot.world()?; let world = world.read(); leaks(|p| world.get_block_state(p), from, &path[n..]) };
        go::tread(bot, from_ref(m), false).await?;
        for p in leaks { act::stuff(bot, p).await?; }
        let Some(dug) = &mut wide else { continue };
        dug.extend([from, from.up(1), m.to, m.to.up(1)]);
        if !widen(n, path.len()) { continue; }
        let more = { let world = bot.world()?; let world = world.read(); sides(|p| world.get_block_state(p), from, m.to, &path[n + 1..], dug) };
        for p in more {
            // 挖開以後才看得到旁邊是什麼，所以每一塊都再確認一次。挖不到就算了
            let ok = { let world = bot.world()?; let world = world.read(); go::clear(|p| world.get_block_state(p), from_ref(&p), |_| false).is_some() };
            if ok && let Err(e) = act::break_block(bot, p).await { if e.to_string() == act::DISTURBED { return Err(e); } } else if ok { dug.insert(p); }
        }
    }
    Ok(())
}
/// 剛走完 path 的話，把身後堵起來：隧道裡很黑，不堵的話會生怪物，從後面走過來
pub async fn plug(bot: &Client, path: &[Move]) -> Try {
    let [.., a, b] = path else { return Ok(()) };
    if b.way != Way::Walk || a.to.y != b.to.y { return Ok(()); }
    for p in [a.to, a.to.up(1)] { act::stuff(bot, p).await?; }
    Ok(())
}

/// 附近哪裡可以往下挖：露天的天然地面，底下 LEG 格都是乾的石頭和土，離蓋的東西 3 格以上。near 是要在哪裡附近，ok 是還要符合什麼
#[cfg(test)]
pub fn hole(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, near: BlockPos, wide: i32, ok: impl Fn(BlockPos) -> bool) -> Option<BlockPos> { holes(at, near, wide, ok, 1).first().copied() }
/// 同上，從近的開始最多 most 個，互相離 6 格以上
pub fn holes(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, near: BlockPos, wide: i32, ok: impl Fn(BlockPos) -> bool, most: usize) -> Vec<BlockPos> {
    let made = see::buildings(at, near, wide, &[]);
    let clear = |p: BlockPos| at(p).is_some_and(|s| see::solid(s).is_none());
    let mut all: Vec<BlockPos> = (-wide..=wide).flat_map(|x| (-wide..=wide).map(move |z| (x, z))).filter_map(|(x, z)| (-6..=6).rev().map(|y| near + BlockPos::new(x, y, z)).find(|&p| clear(p) && !clear(p.down(1)))).collect();
    all.sort_by_key(|p| (p.distance_squared_to(near), p.x, p.z));
    let mut good: Vec<BlockPos> = vec![];
    for p in all {
        if good.len() >= most { break; }
        if good.iter().all(|&q| nether::apart(p, q) >= 6) && ok(p) && clear(p.up(1)) && clear(p.up(2)) && see::buried(at, p).is_none() && !made.iter().any(|&m| nether::apart(m, p) <= 3 && (m.y - p.y).abs() <= 6)
            && (1..=LEG).all(|n| at(p.down(n)).and_then(see::solid).is_some_and(|b| matches!(b, Block::Dirt | Block::Stone)) && go::clear(at, &[p.down(n)], |_| false).is_some()) { good.push(p); }
    }
    good
}
/// 從腳下往下挖，頭低過地面以後就把洞口補起來，補 LIDS 層
pub async fn enter(bot: &Client) -> Try {
    let top = see::block_at(bot.position()?);
    let did = async {
        for n in 1..=2 + LIDS {
            act::sink(bot).await?;
            if n > 2 { act::cap(bot).await?; }
        }
        Ok(())
    }.await;
    // 沒封好就爬出來，順便把洞填回去
    if did.is_err() { for _ in 0..12 { if see::block_at(bot.position()?).y >= top.y { break; } act::up(bot).await?; } }
    did
}

#[cfg(test)]
mod tests {
    use super::*;
    use azalea::{Vec3, core::position::{ChunkBlockPos, ChunkPos}, physics::collision::BlockWithShape, registry::builtin::BlockKind, world::{Chunk, ChunkStorage}};

    /// 一塊地形，和之後改掉的方塊
    struct Rock<'a> { base: &'a (dyn Fn(BlockPos) -> Option<BlockState> + Sync), put: HashMap<BlockPos, BlockState> }
    impl Rock<'_> {
        fn at(&self, p: BlockPos) -> Option<BlockState> { self.put.get(&p).copied().or_else(|| (self.base)(p)) }
        fn is(&self, p: BlockPos, k: BlockKind) -> bool { self.at(p).is_some_and(|s| BlockKind::from(s) == k) }
        fn set(&mut self, p: BlockPos, k: BlockKind) { self.put.insert(p, k.into()); }
        /// 從 w 倒水：同一層流 7 格，水下面的岩漿變成黑曜石，底下是空的就流下去
        fn pour(&mut self, w: BlockPos) {
            let (mut todo, mut n) = (vec![w], 0);
            let mut wet = std::collections::HashSet::from([w]);
            while n <= 7 && !todo.is_empty() {
                let mut next = vec![];
                for p in std::mem::take(&mut todo) {
                    if self.at(p.down(1)).is_some_and(nether::source) { self.set(p.down(1), BlockKind::Obsidian); }
                    if self.at(p.down(1)).is_some_and(|s| s.is_air()) && p != w { continue; }
                    for (x, z) in DIRS { let q = p + BlockPos::new(x, 0, z); if self.at(q).is_some_and(|s| s.is_air()) && wet.insert(q) { next.push(q); } }
                }
                (todo, n) = (next, n + 1);
            }
        }
        /// 站在 me，看得到 p
        fn sees(&self, me: BlockPos, p: BlockPos) -> bool {
            let (mut chunks, mut keep) = (ChunkStorage::default(), vec![]);
            for x in (me.x - 2) >> 4..=(me.x + 2) >> 4 { for z in (me.z - 2) >> 4..=(me.z + 2) >> 4 {
                let mut c = Chunk::default();
                for y in me.y - 2..me.y + 5 { for i in 0..16 { for j in 0..16 { let q = BlockPos::new(x * 16 + i, y, z * 16 + j); if nether::apart(q, me) <= 2 && let Some(s) = self.at(q) { c.set_block_state(&ChunkBlockPos::new(i as u8, y, j as u8), s, -64); } } } }
                keep.push(chunks.upsert(ChunkPos::new(x, z), c));
            } }
            act::sight(&chunks, me.center_bottom() + Vec3::new(0., 1.62, 0.), 4.5, p, false).is_some()
        }
        /// 站在 w 蹲著，真的看得到又挖得到的黑曜石
        fn seen(&self, w: BlockPos) -> Vec<BlockPos> {
            let (mut chunks, mut keep) = (ChunkStorage::default(), vec![]);
            for a in -1..=1 { for b in -1..=1 {
                let (x, z) = ((w.x >> 4) + a, (w.z >> 4) + b);
                let mut c = Chunk::default();
                for y in -58..-48 { for i in 0..16 { for j in 0..16 { if let Some(s) = self.at(BlockPos::new(x * 16 + i, y + w.y + 54, z * 16 + j)) { c.set_block_state(&ChunkBlockPos::new(i as u8, y + w.y + 54, j as u8), s, -64); } } } }
                keep.push(chunks.upsert(ChunkPos::new(x, z), c));
            } }
            let eye = w.center_bottom() + Vec3::new(0., 1.27, 0.);
            (-3..=3).flat_map(|a: i32| (-3..=3).map(move |b: i32| (a, b))).filter(|(a, b)| (1..=10).contains(&(a * a + b * b))).map(|(a, b)| w + BlockPos::new(a, -1, b))
                .filter(|&p| self.is(p, BlockKind::Obsidian) && act::sight(&chunks, eye, 4.5, p, false).is_some()).collect()
        }
    }
    #[derive(Debug, Default, Clone)]
    struct Told { got: i32, /** 花崗岩 */ sold: i32, ticks: i32, stone: i32, cave: i32, /** 挖破了幾格洞穴的牆 */ mouths: i32, along: i32, asks: i32, slow: f64, slowest: f64, pools: Vec<(BlockPos, i32, usize, bool)>, end: String, deep: i32, /** 走的時候頭被擋住幾次 */ bumps: i32, /** 要挖的那塊被擋住、看不到幾次 */ blind: i32, /** 要挖的那塊已經順手挖掉了幾次 */ gone: i32, note: String }

    /// 從 top 挖一趟，直到有 want 個黑曜石。每一步都檢查安不安全。自己補的鵝卵石看起來跟石頭一樣（見 go::spare）
    fn trip(base: &(dyn Fn(BlockPos) -> Option<BlockState> + Sync), top: BlockPos, way: usize, want: i32) -> Told { haul(base, top, Trip::new(0, top, way, None), want) }
    /// 同上，也可以是挖石頭的一趟
    fn haul(base: &(dyn Fn(BlockPos) -> Option<BlockState> + Sync), top: BlockPos, mut t: Trip, want: i32) -> Told {
        let mut r = Rock { base, put: HashMap::new() };
        let (mut me, mut told) = (top, Told::default());
        let dry = |r: &Rock, p: BlockPos| for q in [p.up(1), p.down(1), p.north(1), p.south(1), p.east(1), p.west(1)] { assert!(r.at(q).is_some_and(|s| azalea::block::fluid_state::FluidState::from(s).kind == azalea::block::fluid_state::FluidKind::Empty), "{p:?} 旁邊有水或岩漿"); };
        let drops = |s: BlockState| match s.into() { BlockKind::Deepslate => Some(ItemKind::CobbledDeepslate), BlockKind::Stone => Some(ItemKind::Cobblestone), BlockKind::GoldOre | BlockKind::DeepslateGoldOre => Some(ItemKind::RawGold), BlockKind::AncientDebris => Some(ItemKind::AncientDebris), _ => None };
        for n in 1..=2 + LIDS { me = top.down(n); r.set(me, BlockKind::Air); told.ticks += 16; }
        for n in 1..=LIDS { r.set(top.down(n), BlockKind::Stone); told.ticks += 8; }
        while !t.late(told.ticks as u32) {
            let clock = std::time::Instant::now();
            t.need = want - told.got;
            let next = t.next(|p| r.at(p), me);
            let took = clock.elapsed().as_secs_f64();
            (told.asks, told.slow, told.slowest) = (told.asks + 1, told.slow + took, told.slowest.max(took));
            match next {
                Next::Stuck => { told.end = "挖不過去".into(); return told; }
                Next::Go(path) => {
                    let all = path;
                    let path = &all[..all.len().min(LEG as usize)];
                    for (n, m) in path.iter().enumerate() {
                        let dig = if m.way == Way::Down { vec![m.to] } else { m.dig.clone() };
                        if dig.is_empty() { told.cave += 1; }
                        told.mouths += go::mouths(|p| r.at(p), me, &dig).len() as i32;
                        let leaks = leaks(|p| r.at(p), me, &all[n..]);
                        for p in dig {
                            dry(&r, p);
                            if r.at(p).is_some_and(|s| s.is_air()) { told.gone += 1; continue; }
                            if !r.sees(me, p) { told.blind += 1; told.note = format!("站在 {me:?} 看不到 {p:?}，要去 {:?}", m.to); }
                            if t.rock.is_some() && r.at(p).and_then(drops) == t.rock { told.got += 1; }
                            told.sold += r.at(p).is_some_and(|s| BlockKind::from(s) == BlockKind::Granite) as i32;
                            r.set(p, BlockKind::Air);
                            (told.stone, told.ticks) = (told.stone + 1, told.ticks + if p.y < 0 { 20 } else { 16 });
                        }
                        let full = |p: BlockPos| r.at(p).is_some_and(|s| see::solid(s).is_some());
                        if let Some(p) = [m.to, m.to.up(1)].into_iter().chain(head(me, m)).find(|&p| full(p)) { told.bumps += 1; told.note = format!("{me:?} 到 {:?}，{p:?} 擋住", m.to); }
                        if m.way == Way::Up { r.set(me, BlockKind::Stone); }
                        assert!(r.at(m.to.down(1)).is_some_and(|s| see::solid(s).is_some_and(|b| b != Block::Water)), "{:?} 腳下不能站", m.to);
                        assert!(!nether::beside(|p| r.at(p), m.to), "{:?} 旁邊有岩漿", m.to);
                        for p in leaks { r.set(p, BlockKind::Stone); told.ticks += 8; }
                        if t.rock.is_some() {
                            t.dug.extend([me, me.up(1), m.to, m.to.up(1)]);
                            if widen(n, all.len()) { for p in sides(|p| r.at(p), me, m.to, &all[n + 1..], &t.dug) {
                                dry(&r, p);
                                if r.at(p).and_then(drops) == t.rock { told.got += 1; }
                                r.set(p, BlockKind::Air);
                                t.dug.insert(p);
                                (told.stone, told.ticks) = (told.stone + 1, told.ticks + 30);
                            } }
                        }
                        told.along += (m.way == Way::Walk) as i32;
                        told.ticks += if m.way == Way::Walk { 8 } else { 3 };
                        me = m.to;
                    }
                    if let [.., a, b] = path && b.way == Way::Walk && a.to.y == b.to.y { for p in [a.to, a.to.up(1)] { r.set(p, BlockKind::Stone); } told.ticks += 10; }
                    t.rest = (me, all[path.len()..].to_vec());
                    if t.rock.is_some() && told.got >= want { told.end = "夠了".into(); return told; }
                }
                Next::Work(b) => {
                    assert_eq!(me, b.stand);
                    let guess = nether::banks(|p| r.at(p), t.pool.unwrap(), true).iter().find(|a| a.1 == b).unwrap().0;
                    for p in [b.water.up(1), b.water] { r.set(p, BlockKind::Air); }
                    r.pour(b.water);
                    let hot = (-2..=2).any(|x| (-2..=2).any(|z| (-1..=1).any(|y| { let p = b.water + BlockPos::new(x, y, z); r.at(p).is_none_or(nether::source) && !(y == -1 && r.at(p.up(1)).is_some_and(|s| s.is_collision_shape_full())) })));
                    let seen = if hot { vec![] } else { r.seen(b.water) };
                    let n = (seen.len() as i32).min(want - told.got);
                    for p in &seen[..n as usize] { r.set(*p, BlockKind::Air); }
                    told.pools.push((b.water, guess, seen.len(), hot));
                    (told.got, told.ticks) = (told.got + n, told.ticks + 260 + n * 205);
                    if told.got >= want { told.end = "夠了".into(); return told; }
                    if n == 0 { t.skip(); }
                }
            }
            told.deep = told.deep.min(me.y);
        }
        told.end = "太久".into();
        told
    }

    /// 地面在 64，底下都是石頭。東邊 40 格外有個裝了岩漿的洞穴，家正下方也有一個空的大洞
    fn plain(p: BlockPos) -> Option<BlockState> {
        let hall = (34..50).contains(&p.x) && (-8..8).contains(&p.z) && (-59..-48).contains(&p.y);
        let hollow = (-6..6).contains(&p.x) && (-6..6).contains(&p.z) && (10..24).contains(&p.y);
        Some(if p.y >= 64 || hollow { BlockKind::Air } else if hall { if p.y < -54 { BlockKind::Lava } else { BlockKind::Air } } else if p.y < 0 { BlockKind::Deepslate } else { BlockKind::Stone }.into())
    }
    /// 從地面挖到做好 10 個黑曜石，每一步都安全（檢查寫在 trip 裡），也繞過底下的大洞，不走進去
    #[test]
    fn digs_all_the_way_to_the_lava() {
        let east = (0..4).find(|&w| DIRS[w].0 == 1).unwrap();
        let t = trip(&plain, BlockPos::new(0, 64, 0), east, 10);
        assert_eq!((t.got, t.cave, t.mouths), (10, 0, 0), "{t:?}");
        assert!(t.stone < 300 && t.deep >= -56, "{t:?}");
    }
    /// 挖一趟石頭：到那一層往前挖，連左右和頭上一起，繞開洞穴，每一塊旁邊都沒有岩漿
    #[test]
    fn hauls_stone() {
        for (rock, level) in LAYERS.into_iter().take(2) { for way in 0..4 {
            let told = haul(&plain, BlockPos::new(0, 64, 0), Trip::quarry(0, BlockPos::new(0, 64, 0), way, rock), 640);
            assert!(told.got >= 640 && told.mouths <= 1, "{told:?}"); // 石頭那層下面剛好是大洞，會碰破一格，馬上補
            assert_eq!(told.deep, level.min(0));
            assert!(told.got > told.along * 5, "一格路要挖到五塊以上：{told:?}");
            println!("{rock:?} 往 {way}：{} 塊，走 {} 格，{} 分鐘", told.got, told.along, told.ticks / 1200);
        } }
    }
    /// 固定的亂數：同一個地方每次都一樣
    fn dice(x: i32, z: i32, k: i32) -> f64 {
        let mut h = (x as i64 * 341873128712 + z as i64 * 132897987541 + k as i64 * 42317861) as u64;
        for _ in 0..3 { h ^= h >> 33; h = h.wrapping_mul(0xff51afd7ed558ccd); }
        (h >> 11) as f64 / (1u64 << 53) as f64
    }
    /// 照原版排金礦：y -64 到 32，-16 最多，一個區塊 4 團，一團最多 9 塊
    fn golden(p: BlockPos) -> Option<BlockState> {
        if p.y < 60 { for a in -1..=0 { for b in -1..=0 {
            let (cx, cz) = ((p.x >> 4) + a, (p.z >> 4) + b);
            for n in 0..4 {
                let r = |k| dice(cx, cz, n * 8 + k);
                let at = BlockPos::new(cx * 16 + (r(0) * 16.) as i32, -64 + ((r(1) + r(2)) * 48.) as i32, cz * 16 + (r(3) * 16.) as i32);
                let d = p - at;
                if (0..3).contains(&d.x) && (0..2).contains(&d.y) && (0..2).contains(&d.z) && r(4 + (d.x & 1)) < 0.6 { return Some(if p.y < 0 { BlockKind::DeepslateGoldOre } else { BlockKind::GoldOre }.into()); }
            }
        } } }
        plain(p)
    }
    /// 照原版排地獄：全是地獄岩，y 31 以下的大洞裡是岩漿，另外到處有單格的岩漿；遠古遺骸一個區塊一團 3 塊（y 8 到 24，16 最多）、一團 2 塊（y 8 到 119）
    fn hellish(p: BlockPos) -> Option<BlockState> {
        if !(1..127).contains(&p.y) { return Some(BlockKind::Bedrock.into()); }
        if p.y >= 64 { return Some(BlockState::AIR); }
        for a in -1..=0 { for b in -1..=0 {
            let (cx, cz) = ((p.x >> 4) + a, (p.z >> 4) + b);
            let r = |k| dice(cx, cz, 100 + k);
            let spots = [(BlockPos::new((r(0) * 16.) as i32, 8 + ((r(1) + r(2)) * 8.) as i32, (r(3) * 16.) as i32), 3), (BlockPos::new((r(4) * 16.) as i32, 8 + (r(5) * 111.) as i32, (r(6) * 16.) as i32), 2)];
            for (s, n) in spots { let d = p - BlockPos::new(cx * 16, 0, cz * 16) - s; if (0..n).contains(&d.x) && d.y == 0 && d.z == 0 { return Some(BlockKind::AncientDebris.into()); } }
        } }
        let sea = (p.x + 40).rem_euclid(96) < 40 && (p.z + 60).rem_euclid(110) < 40 && (26..32).contains(&p.y);
        Some(if sea || dice(p.x, p.z, 1000 + p.y) < 0.0015 { BlockKind::Lava } else { BlockKind::Netherrack }.into())
    }
    /// 真的發生過：金礦當成挖不動的牆，所以從來沒有金子。照原版的礦排，一趟 20 分鐘挖得到幾個；
    /// 每一步旁邊都沒有岩漿（檢查寫在 haul 裡）
    #[test]
    fn finds_gold_and_ancient_debris() {
        (FINE.store(true, Relaxed), HARD.store(true, Relaxed));
        for (what, world, top, least) in [(ItemKind::RawGold, &golden as &(dyn Fn(BlockPos) -> Option<BlockState> + Sync), 64, 8), (ItemKind::AncientDebris, &hellish, 64, 1)] {
            let all = act::tests::share(16, |n| { let at = BlockPos::new(100 + n as i32 / 4 * 150, top, 100); haul(world, at, Trip::quarry(0, at, n % 4, what), 64) });
            let mut got: Vec<i32> = all.iter().map(|t| t.got).collect();
            got.sort();
            println!("{what:?}：16 趟各 {got:?} 個，平均 {:.1} 個、{} 分鐘、挖 {} 塊", got.iter().sum::<i32>() as f64 / 16., all.iter().map(|t| t.ticks).sum::<i32>() / 16 / 1200, all.iter().map(|t| t.stone).sum::<i32>() / 16);
            assert!(got[8] >= least, "{got:?}");
        }
    }
    /// 缺錢的時候碰到一團花崗岩，會停下來多挖；不缺就照樣往前
    /// 鐵不夠才順路挖鐵礦；金和鑽石要有鐵鎬以上，煤不夠才挖
    #[test]
    fn digs_iron_when_short() {
        use BlockKind::*;
        let all = [LapisOre, IronOre, DeepslateIronOre, CoalOre, DeepslateGoldOre, AncientDebris, Stone];
        let of = |hard, cold, fine, rust| all.into_iter().filter(|&k| prize(k, hard, cold, fine, rust)).collect::<Vec<_>>();
        assert_eq!(of(false, false, false, false), [LapisOre]);
        assert_eq!(of(false, false, false, true), [LapisOre, IronOre, DeepslateIronOre]);
        assert_eq!(of(true, true, true, false), [LapisOre, CoalOre, DeepslateGoldOre, AncientDebris]);
    }
    #[test]
    fn mines_the_granite_it_finds_when_poor() {
        let world = |p: BlockPos| { let d = p - BlockPos::new(20, 24, 9); if d.length_squared() <= 14 { Some(BlockKind::Granite.into()) } else { plain(p) } };
        let all = (-4i32..=4).flat_map(|x| (-4i32..=4).flat_map(move |y| (-4i32..=4).map(move |z| x * x + y * y + z * z))).filter(|n| *n <= 14).count() as i32;
        let east = (0..4).find(|&w| DIRS[w].0 == 1).unwrap();
        let go = |coins| { let top = BlockPos::new(0, 64, 0); haul(&world, top, Trip { coins, ..Trip::quarry(0, top, east, ItemKind::Cobblestone) }, 256) };
        let (poor, rich) = (go(true), go(false));
        println!("一團 {all} 個，缺錢挖了 {}，不缺挖了 {}，{} 分鐘", poor.sold, rich.sold, poor.ticks / 1200);
        assert!(poor.got >= 256 && poor.sold >= 50 && poor.sold > rich.sold * 3, "{poor:?} {rich:?}");
    }
    /// 專程去挖深板岩：路上整層都是花崗岩也不停下來，先到深板岩那層。還在存錢也一樣
    #[test]
    fn passes_the_granite_on_the_way_to_the_deepslate() {
        let world = |p: BlockPos| if (40..60).contains(&p.y) && (p.x + p.z) % 2 == 0 { Some(BlockKind::Granite.into()) } else { plain(p) };
        let top = BlockPos::new(30, 64, 30);
        let all = act::tests::share(4, |way| haul(&world, top, Trip { coins: true, ..Trip::quarry(0, top, way, ItemKind::CobbledDeepslate) }, 256));
        for t in &all { println!("深板岩 {}、花崗岩 {}，挖 {} 塊、{} 分鐘，{}", t.got, t.sold, t.stone, t.ticks / 1200, t.end); }
        assert!(all.iter().all(|t| t.got >= 256 && t.sold < 60 && t.stone < 700), "{all:?}");
    }
    /// 到處都是小洞穴和花崗岩的地方，邊挖邊找能賣的石頭：補破口不會把自己頭頂補起來，往上跳不撞頭，要挖的也都看得到。照舊的做法會撞
    #[test]
    fn keeps_room_to_jump_between_caves() {
        // 每 5 格一個亂數，中間的平均過去，大的地方是空的
        let noise = |p: BlockPos| {
            let (a, f) = ([p.x, p.y, p.z].map(|v| v.div_euclid(5)), [p.x, p.y, p.z].map(|v| v.rem_euclid(5) as f64 / 5.));
            (0..8).map(|k: i32| { let d = [k & 1, k >> 1 & 1, k >> 2]; (0..3).map(|i| if d[i] == 1 { f[i] } else { 1. - f[i] }).product::<f64>() * dice(a[0] + d[0], a[2] + d[2], 2000 + a[1] + d[1]) }).sum::<f64>()
        };
        let world = |p: BlockPos| if !(-40..52).contains(&p.y) { plain(p) } else { let n = noise(p); if n > 0.64 { Some(BlockState::AIR) } else if n < 0.4 { Some(BlockKind::Granite.into()) } else { plain(p) } };
        let run = |old| act::tests::share(8, |n| { BUMPY.set(old); let top = BlockPos::new(300 + n as i32 * 90, 64, 300); haul(&world, top, Trip { coins: true, ..Trip::quarry(0, top, n % 4, LAYERS[n / 4 % 2].0) }, 1200) });
        let (old, new) = (run(true), run(false));
        for (name, all) in [("舊的", &old), ("現在", &new)] {
            let sum = |f: &dyn Fn(&Told) -> i32| all.iter().map(f).sum::<i32>();
            println!("{name}：8 趟挖到 {} 塊，{} 分鐘，挖破 {} 格牆，撞頭 {} 次，看不到 {} 次，已經挖掉 {} 次，有撞頭的 {} 趟", sum(&|t| t.got), sum(&|t| t.ticks) / 1200, sum(&|t| t.mouths), sum(&|t| t.bumps), sum(&|t| t.blind), sum(&|t| t.gone), sum(&|t| (t.bumps > 0) as i32));
        }
        assert!(old.iter().any(|t| t.bumps > 0), "這個地形試不出來");
        for t in &new { assert_eq!((t.bumps, t.blind), (0, 0), "{}", t.note); }
    }
    /// 直直往東的路旁邊就是一條長長的洞穴：繞開一格挖，不把牆挖破
    #[test]
    fn keeps_a_wall_between_the_tunnel_and_a_cave() {
        let cave = |p: BlockPos| Some(if p.z == 1 && (-54..-50).contains(&p.y) && p.x > 2 { BlockKind::Air } else { BlockKind::Deepslate }.into());
        let me = BlockPos::new(0, -54, 0);
        let east = (0..4).find(|&w| DIRS[w].0 == 1).unwrap();
        let Next::Go(path) = Trip::new(0, me, east, None).next(cave, me) else { panic!("挖得過去") };
        let mut from = me;
        for m in &path { assert_eq!(go::mouths(cave, from, &m.dig), [], "{:?}", m.to); from = m.to; }
        assert!(from.x >= LEG && from.z < 0, "{from:?}");
    }
    /// 真的挖破了就補，腳邊的先補。人來的那邊和之後要走的不補
    #[test]
    fn patches_holes_into_a_cave() {
        let p = |x, y, z| BlockPos::new(x, y, z);
        let at = |q: BlockPos| Some(if q.z == 0 && (0..2).contains(&q.x) && (0..2).contains(&q.y) || q.z < 0 && q.y >= 0 { BlockKind::Air } else { BlockKind::Stone }.into());
        let step = |x| Move { way: Way::Walk, dig: vec![p(x, 1, 0), p(x, 0, 0)], to: p(x, 0, 0) };
        assert_eq!(leaks(at, p(1, 0, 0), &[step(2), step(3)]), [p(2, 0, -1), p(2, 1, -1)]);
        let into = Move { way: Way::Walk, dig: vec![], to: p(2, 0, -1) };
        assert_eq!(leaks(at, p(1, 0, 0), &[step(2), into.clone()]), [], "要走進去的");
        assert_eq!(leaks(at, p(2, 0, 0), &[into]), [], "已經在洞穴裡走");
        // 頭頂是洞穴，下一步要往上跳：先留著，跳上去以後才補
        let high = |q: BlockPos| if q.y >= 2 && q.x == 2 { Some(BlockState::AIR) } else if q.z < 0 { Some(BlockKind::Stone.into()) } else { at(q) };
        let hop = Move { way: Way::Walk, dig: vec![p(3, 2, 0), p(3, 1, 0)], to: p(3, 1, 0) };
        assert_eq!(leaks(high, p(1, 0, 0), &[step(2), step(3)]), [p(2, 2, 0)]);
        assert_eq!(leaks(high, p(1, 0, 0), &[step(2), hop.clone()]), [], "等一下要跳");
        assert!(leaks(high, p(2, 0, 0), std::slice::from_ref(&hop)).contains(&p(2, 2, 0)), "跳上去了");
        assert!(sound(high, p(2, 0, 0), std::slice::from_ref(&hop)) && !sound(at, p(2, 0, 0), &[hop]), "頭頂被堵住就重新找路");
        let pool = |q: BlockPos| if q.z < 0 && q.y == -1 { Some(BlockKind::Lava.into()) } else { at(q) };
        assert_eq!(leaks(pool, p(1, 0, 0), &[step(2)]), [], "岩漿池上面");
    }
    /// 把自己封起來以後，四面都是自己放的鵝卵石：認得，挖得出去。別人放的就不挖
    #[test]
    fn digs_out_of_its_own_shell() {
        let me = BlockPos::new(700, -54, 700); // 別的測試用不到的地方
        let shell = |p: BlockPos| Some(if p == me || p == me.up(1) { BlockKind::Air } else if nether::apart(p, me) == 1 && (0..2).contains(&(p.y - me.y)) || p == me.up(2) { BlockKind::Cobblestone } else if p.y < me.y { BlockKind::Bedrock } else { BlockKind::Deepslate }.into());
        let out = || Trip::new(0, me, 0, None).next(|p| go::spare(shell, &Fence::default(), &[], p), me);
        assert!(matches!(out(), Next::Stuck), "不知道是誰放的");
        for p in [me.up(2)].into_iter().chain((-1..=1).flat_map(|x| (-1..=1).flat_map(move |z| [0, 1].map(|y| me + BlockPos::new(x, y, z))))) { act::mark_own(p); }
        assert!(matches!(out(), Next::Go(_)));
    }
    /// 做黑曜石做到一半被怪物打斷，還站在原地就接著做；走開了就重新找
    #[test]
    fn goes_back_to_the_same_bank() {
        let spot = Bank { stand: BlockPos::new(0, -54, 0), water: BlockPos::new(1, -54, 0) };
        for me in [spot.stand, BlockPos::new(3, -54, 0)] {
            let mut t = Trip::new(0, me, 0, None);
            t.again = Some(spot);
            let next = t.next(plain, me);
            assert!(matches!(next, Next::Work(b) if b == spot) == (me == spot.stand) && t.again.is_none());
        }
    }
    /// 岩漿露在空氣裡才會冒泡：埋在石頭裡、太遠、太少的都聽不到，去過不行的不再去
    #[test]
    fn hears_only_bubbling_lava() {
        let ear = |x: i32, bad: &[BlockPos]| hear(plain, BlockPos::new(x, -54, 0), bad);
        assert_eq!((ear(10, &[]), ear(17, &[])), (None, None), "太遠，或只聽到一點點");
        let (p, n) = ear(24, &[]).expect("10 格外聽得到");
        assert!((p.x, p.y) == (34, -55) && n >= LOUD);
        assert_eq!(ear(24, &[p]).map(|a| nether::same(a.0, p)), None, "去過不行的");
        let shut = |p: BlockPos| plain(p).map(|s| if s.is_air() && p.y < 0 { BlockKind::Deepslate.into() } else { s });
        assert_eq!(hear(shut, BlockPos::new(24, -54, 0), &[]), None, "埋在石頭裡沒有聲音");
    }
    /// 挖不過去先換左右，最後才回頭；四面都不行就說不行
    #[test]
    fn turns_before_going_back() {
        let mut t = Trip::new(0, BlockPos::new(0, 0, 0), 0, None);
        let ways: Vec<usize> = (0..3).map(|_| { assert!(t.turn()); t.way }).collect();
        assert_eq!((ways[2], ways.contains(&0), t.turn()), (1, false, false));
        let mut t = Trip::new(0, BlockPos::new(0, 0, 0), 0, Some(BlockPos::new(20, -55, 0)));
        t.avoid(BlockPos::new(60, -55, 0));
        assert!(t.pool.is_some(), "精英怪離池子很遠");
        t.avoid(BlockPos::new(30, -55, 0));
        assert!(t.pool.is_none() && t.bad.len() == 1, "池子旁邊有精英怪就不去");
    }
    /// 不在房子、水旁邊往下挖，也不挖在樹下和領地外面
    #[test]
    fn picks_a_clear_spot() {
        let world = |p: BlockPos| if p.y == 64 && p.x.abs() <= 2 && p.z.abs() <= 2 { Some(BlockKind::OakPlanks.into()) } else if (60..64).contains(&p.y) && p.x > 7 { Some(BlockKind::Water.into()) } else { plain(p + BlockPos::new(100, 0, 0)) };
        let p = hole(world, BlockPos::new(0, 65, 0), 12, |_| true).expect("有地方");
        assert!(p.y == 64 && nether::apart(p, BlockPos::new(0, 64, 0)) > 5 && p.x < 7, "{p:?}");
        assert!(hole(world, BlockPos::new(0, 65, 0), 12, |p| p.x > 6).is_none(), "只剩水邊");
    }

    /// 給我看用：ROCK=檔案 cargo test real_rock，在真的地形上從很多地方往四邊各挖一趟。
    /// 檔案是一個區塊接一個區塊：x、z（各 4 位元組），再來是 y -64 到 90 每一格的方塊編號（各 2 位元組，先 x 再 z 再 y）
    #[test]
    fn real_rock() {
        let Ok(file) = std::env::var("ROCK") else { return };
        const TALL: usize = 155;
        let all: HashMap<(i32, i32), Vec<BlockState>> = std::fs::read(file).unwrap().chunks(8 + TALL * 512).map(|c| {
            let n = |i: usize| i32::from_le_bytes(c[i..i + 4].try_into().unwrap());
            ((n(0), n(4)), c[8..].chunks(2).map(|b| BlockState::try_from(u16::from_le_bytes([b[0], b[1]]) as u32).unwrap()).collect())
        }).collect();
        let base = |p: BlockPos| if p.y > 90 { Some(BlockState::AIR) } else { all.get(&(p.x >> 4, p.z >> 4)).filter(|_| p.y >= -64).map(|c| c[(p.y + 64) as usize * 256 + ((p.z & 15) * 16 + (p.x & 15)) as usize]) };
        let step = std::env::var("STEP").map_or(20, |n| n.parse().unwrap());
        let home = BlockPos::new(-294, 64, -36);
        let mut tops: Vec<BlockPos> = vec![];
        let wide = std::env::var("WIDE").map_or(3, |n| n.parse().unwrap());
        for a in -wide..=wide { for b in -wide..=wide {
            let near = home + BlockPos::new(a * step, 0, b * step);
            let near = (50..90).rev().map(|y| BlockPos::new(near.x, y, near.z)).find(|p| base(p.down(1)).is_some_and(|s| s.is_collision_shape_full())).unwrap_or(near);
            match hole(base, near, 24, |_| true) { Some(p) if !tops.contains(&p) => tops.push(p), Some(_) => {} None => println!("{near:?} 附近沒有地方可以挖") }
        } }
        tops.truncate(std::env::var("MOST").map_or(99, |n| n.parse().unwrap()));
        // 深暗之域有伏守者，和礦有多少（伺服器有防透視的話會多得不合理）
        let mut kinds: HashMap<&str, usize> = HashMap::new();
        for c in all.values() { for s in &c[..64 * 256] { let k = BlockKind::from(*s).to_str(); if k.contains("sculk") || k.ends_with("_ore") || k.contains("reinforced") { *kinds.entry(k).or_default() += 1; } } }
        println!("y 0 以下，{} 個區塊：{kinds:?}", all.len());
        println!("家旁邊會從哪裡挖：{:?}", crate::build::land().map(|l| hole(base, home, 24, |p| l.free(p))));
        let begin = std::time::Instant::now();
        let told = act::tests::share(tops.len() * 4, |n| trip(&base, tops[n / 4], n % 4, 10));
        for (n, t) in told.iter().enumerate() { println!("{:?} 往 {:?} {}：黑曜石 {}，{:.1} 分，挖 {} 塊，橫的 {} 步，洞穴 {} 步，破 {} 格，最深 {}，池子 {:?}", tops[n / 4], DIRS[n % 4], t.end, t.got, t.ticks as f64 / 1200., t.stone, t.along, t.cave, t.mouths, t.deep, t.pools); }
        let ok: Vec<&Told> = told.iter().filter(|t| t.got >= 10).collect();
        let mut mins: Vec<f64> = ok.iter().map(|t| t.ticks as f64 / 1200.).collect();
        mins.sort_by(f64::total_cmp);
        println!("{} 趟成功 {} 趟，花 {:.1} 秒。成功的中位數 {:.1} 分，最久 {:.1} 分；平均走過洞穴 {:.1} 步，挖破洞穴的牆 {:.1} 格，{} 趟完全沒破", told.len(), ok.len(), begin.elapsed().as_secs_f64(), mins.get(mins.len() / 2).unwrap_or(&0.), mins.last().unwrap_or(&0.), told.iter().map(|t| t.cave).sum::<i32>() as f64 / told.len() as f64, told.iter().map(|t| t.mouths).sum::<i32>() as f64 / told.len() as f64, told.iter().filter(|t| t.mouths == 0).count());
        println!("找路 {} 次，平均 {:.0} 毫秒，最久 {:.0} 毫秒", told.iter().map(|t| t.asks).sum::<i32>(), told.iter().map(|t| t.slow).sum::<f64>() * 1000. / told.iter().map(|t| t.asks).sum::<i32>() as f64, told.iter().map(|t| t.slowest).fold(0., f64::max) * 1000.);
    }
}
