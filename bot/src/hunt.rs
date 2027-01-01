//! 地底狩獵點：伺服器一直是中午，普通怪都在洞穴裡。躲在石頭裡，只開一格窗，用火球打。
//! 小房間有三格：f 是射擊的位置，c 是從窗外看不到的死角。技能模式裡不能放方塊，戰鬥中又離不開，
//! 所以有危險先躲進 c，離開技能模式以後才把窗戶封起來
use crate::{act::{self, Try}, build, dig, go::{self, Move, Rules}, magic, nether, see::{self, Fence}};
use azalea::{BlockPos, EntityRef, Vec3, block::BlockState, physics::collision::BlockWithShape, prelude::*, registry::builtin::ItemKind, world::ChunkStorage};
use mc_self_learn::world::{Block, DIRS, Kind};
use std::{collections::HashSet, sync::atomic::{AtomicU32, Ordering::Relaxed}, time::{Duration, Instant}};

/// 打幾格到幾格遠的
const RANGE: std::ops::RangeInclusive<f64> = 6. ..=20.;
/// 幾格內聽得到怪物的聲音，跟遊戲一樣
const EAR: f64 = 16.;
/// 找幾格內的洞穴牆
const WIDE: i32 = 10;
/// 窗戶至少要看得到幾格怪物站得住的地方
const VIEW: usize = 16;
/// 挖到這個高度就不再往下，改往旁邊找
const FLOOR: i32 = 8;
/// 要帶幾塊補牆的方塊
const BLOCKS: i32 = 48;
const HOME: &str = "太危險，先回家";
/// 精英怪這麼近就回家，隔著石頭也一樣，牠們的技能會穿牆
const NEAR: f64 = 6.;
/// 隔著石頭的精英怪這麼近，就換個方向挖，不要靠過去。
/// 真的發生過：以前 10 格內有就回家，地底到處都是，1 分半就回來了
const SHY: f64 = 10.;
/// 一趟最多繞開幾次
const DODGES: u32 = 8;

#[derive(Clone, Copy, PartialEq, Debug)]
struct Post { f: BlockPos, b: BlockPos, c: BlockPos, win: BlockPos, d: (i32, i32) }
fn after(p: BlockPos, d: (i32, i32), n: i32) -> BlockPos { p + BlockPos::new(d.0 * n, 0, d.1 * n) }
fn eye(f: BlockPos) -> Vec3 { f.center_bottom().up(1.62) }

/// 站在 f，往哪邊開窗、往哪邊挖死角
fn posts(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, f: BlockPos) -> Vec<Post> {
    let rock = |p: BlockPos| at(p).and_then(see::solid).is_some_and(|b| matches!(b, Block::Dirt | Block::Stone));
    let hard = |p: BlockPos| at(p).is_some_and(|s| s.is_collision_shape_full());
    let open = |p: BlockPos| at(p).is_some_and(|s| see::dry(s) == s && s.is_collision_shape_empty()) && !nether::beside(at, p);
    if !hard(f.down(1)) || !hard(f.up(2)) || nether::beside(at, f) { return vec![]; }
    DIRS.iter().flat_map(|&d| [(d.1, d.0), (-d.1, -d.0)].map(|s| (d, s))).filter_map(|(d, s)| {
        let (win, b, c) = (after(f, d, 1).up(1), after(f, s, 1), after(f, s, 2));
        // 窗外要是空的，窗戶上下都是石頭，怪物才擠不進來
        if !rock(win) || !hard(win.up(1)) || !hard(win.down(1)) || !(1..=5).all(|n| open(after(win, d, n))) { return None; }
        let room = [b, c];
        let dug: Vec<BlockPos> = room.iter().flat_map(|&p| [p.up(1), p]).collect();
        if !dug.iter().all(|&p| rock(p)) || go::clear(at, &[&dug[..], &[win]].concat(), |_| false).is_none() { return None; }
        // 房間四周和上下都要是實的
        let shut = room.iter().all(|&p| hard(p.down(1)) && hard(p.up(2)) && !nether::beside(at, p) && DIRS.iter().map(|&w| after(p, w, 1)).filter(|q| *q != f && !room.contains(q)).all(|q| hard(q) && hard(q.up(1))));
        shut.then_some(Post { f, b, c, win, d })
    }).collect()
}
/// 從窗戶看得到幾格怪物站得住、打得到的地方
fn view(at: impl Fn(BlockPos) -> Option<BlockState>, p: &Post) -> usize {
    let from = eye(p.f);
    let empty = |q: BlockPos| at(q).is_some_and(|s| s.is_collision_shape_empty());
    let mut all = HashSet::new();
    for a in -10..=10 { for b in -8..=6 {
        let (side, up) = (a as f64 * 0.08, b as f64 * 0.1);
        let v = Vec3::new(p.d.0 as f64 + p.d.1 as f64 * side, up, p.d.1 as f64 + p.d.0 as f64 * side);
        let v = v * (1. / v.length());
        for n in 1..(RANGE.end() * 3.) as i32 {
            let far = n as f64 / 3.;
            let q = BlockPos::from(from + v * far);
            if q != p.win && q != p.f.up(1) && !empty(q) { break; } // 這兩格之後會挖開
            if far < *RANGE.start() { continue; }
            if let Some(q) = [q, q.down(1)].into_iter().find(|&q| empty(q) && empty(q.up(1)) && at(q.down(1)).is_some_and(|s| s.is_collision_shape_full())) { all.insert(q); }
        }
    } }
    all.len()
}

/// 接下來：去這個射擊點，或先照這條路挖
enum Next { Post(Post, Vec<Move>), Go(Vec<Move>) }
struct Mole { way: usize, bad: Vec<BlockPos> }
impl Mole {
    /// 往離 foe 遠的那邊挖一段
    fn away(&mut self, at: impl Fn(BlockPos) -> Option<BlockState> + Copy, me: BlockPos, foe: BlockPos) -> Option<Next> {
        let d = me - foe;
        let mut ways: Vec<usize> = (0..4).collect();
        ways.sort_by_key(|&w| -(DIRS[w].0 * d.x + DIRS[w].1 * d.z));
        self.bad.push(foe);
        ways.into_iter().take(3).find_map(|w| {
            let d = DIRS[w];
            let path = go::seek(at, me, me, after(me, d, dig::LEG), |p| (p.x - me.x) * d.0 + (p.z - me.z) * d.1 >= dig::LEG && (p.y - me.y).abs() <= 4 && p.distance_squared_to(foe) > me.distance_squared_to(foe), &Rules { dig: WIDE, room: 12, cave: 30, mouth: 80, shun: &|at, p| nether::beside(at, p) })?;
            self.way = w;
            Some(Next::Go(path))
        })
    }
    /// 往 to 挖被怪物嚇回來：那附近不再去。連續兩次就先往反方向挖，回傳要離哪裡遠一點。
    /// 真的發生過：連續 6 次挖向同一個狩獵點，每次都被嚇回來，8 分鐘就回家了
    fn balk(&mut self, to: BlockPos, fails: i32) -> Option<BlockPos> {
        self.bad.push(to);
        (fails >= 2).then_some(to)
    }
    /// sound 是聽到怪物在哪裡，marks 是附近聽得到的怪物身體在哪裡
    fn next(&mut self, at: impl Fn(BlockPos) -> Option<BlockState> + Copy, me: BlockPos, sound: Option<BlockPos>, marks: &[Vec3]) -> Option<Next> {
        let seek = |goal: BlockPos, wide: i32, done: &dyn Fn(BlockPos) -> bool| go::seek(at, me, me, goal, done, &Rules { dig: wide, room: 12, cave: 30, mouth: 80, shun: &|at, p| nether::beside(at, p) });
        let r = |n: i32| -n..=n;
        let mut near: Vec<BlockPos> = r(WIDE).flat_map(|x| r(8).flat_map(move |y| r(WIDE).map(move |z| me + BlockPos::new(x, y, z)))).filter(|p| p.y < 56 && !self.bad.iter().any(|b| nether::apart(*b, *p) <= 6 && (b.y - p.y).abs() <= 4)).collect();
        near.sort_by_key(|p| (p.distance_squared_to(sound.unwrap_or(me)), p.x, p.z));
        let mut good: Vec<(usize, Post)> = near.into_iter().flat_map(|p| posts(at, p)).take(80).map(|p| (view(at, &p), p)).filter(|p| p.0 >= VIEW).map(|(n, p)| {
            // 開了窗馬上就有得打的先去。真的發生過：只挑看得最廣的，守了兩分多鐘，怪物都在別的地方
            let open = |q: BlockPos| if q == p.win || q == p.f.up(1) { Some(BlockState::AIR) } else { at(q) };
            (n + 200 * marks.iter().filter(|m| RANGE.contains(&m.distance_to(eye(p.f))) && magic::clear(open, eye(p.f), **m)).count(), p)
        }).collect();
        good.sort_by_key(|p| std::cmp::Reverse(p.0));
        // 看得最廣的先試，路上不能走進洞穴
        for (_, p) in good.into_iter().take(4) {
            let room = [p.b, p.c, p.win.down(1)];
            if let Some(path) = seek(p.f, WIDE + 2, &|q| q == p.f).filter(|path| dig::bare(at, me, path) == 0 && !path.iter().any(|m| room.contains(&m.to) || m.dig.iter().any(|q| *q == p.win || room.iter().any(|r| q == r || *q == r.up(1))))) { return Some(Next::Post(p, path)); }
            self.bad.push(p.f);
        }
        // 還沒有就往聲音那邊挖，沒聲音就往下
        let leg = dig::LEG;
        if me.y > FLOOR && sound.is_none_or(|s| s.y < me.y - 3) && let Some(path) = seek(me.down(leg), WIDE, &|p| p.y <= me.y - leg) { return Some(Next::Go(path)); }
        if let Some(s) = sound { let d = s - me; self.way = (0..4).max_by_key(|&w| DIRS[w].0 * d.x + DIRS[w].1 * d.z).unwrap(); }
        for _ in 0..4 {
            let d = DIRS[self.way];
            if let Some(path) = seek(after(me, d, leg), WIDE, &|p| (p.x - me.x) * d.0 + (p.z - me.z) * d.1 >= leg && (p.y - me.y).abs() <= 4) { return Some(Next::Go(path)); }
            self.way = (self.way + 1) % 4;
        }
        None
    }
}

/// 一隻怪物：離射擊的位置多遠、身體中間、哪一種
#[derive(Clone)]
struct Foe { far: f64, body: Vec3, kind: Kind, who: EntityRef, elite: bool }
fn foes(bot: &Client, from: Vec3) -> azalea::Result<Vec<Foe>> {
    let mut all: Vec<Foe> = see::foes(bot)?.into_iter().filter_map(|(e, kind)| {
        let body = e.position().ok()?.up(e.dimensions().ok()?.height as f64 / 2.);
        Some(Foe { far: body.distance_to(from), body, kind, elite: see::named(&e), who: e })
    }).collect();
    all.sort_by(|a, b| a.far.total_cmp(&b.far));
    Ok(all)
}
fn chunks(bot: &Client) -> azalea::Result<ChunkStorage> { Ok(bot.world()?.read().chunks.clone()) }

#[derive(Clone, Copy, PartialEq, Debug)]
enum Turn { /** 封窗回家 */ Leave, /** 躲進死角 */ Cover, /** 開窗 */ Open, /** 關窗 */ Shut, Shoot, Wait }
/// hp 是剩幾成血，elite 是有過得來的精英怪；seen 是窗外看得到的普通怪多遠、哪一種，近的在前；
/// heard 是聽得到普通怪，idle 是窗外幾秒沒東西可以打
fn choose(hp: f32, elite: bool, open: bool, seen: &[(f64, Kind)], heard: bool, idle: u64) -> Turn {
    if hp < 0.8 || elite { return Turn::Leave; }
    if !open { return if heard { Turn::Open } else { Turn::Wait }; }
    // 太近的躲起來，牠看不到人就會走開。苦力怕要更遠
    if seen.iter().any(|s| s.0 < if s.1 == Kind::Creeper { 8. } else { *RANGE.start() }) { return Turn::Cover; }
    if seen.first().is_some_and(|s| RANGE.contains(&s.0)) { return Turn::Shoot; }
    if idle >= 20 { Turn::Shut } else { Turn::Wait }
}

/// 窗戶開著沒、有沒有過得來的精英怪、聽不聽得到普通怪，和窗外看得到的普通怪
struct Look { open: bool, elite: bool, heard: bool, marks: Vec<Foe> }
fn look(bot: &Client, p: &Post) -> azalea::Result<Look> {
    let world = chunks(bot)?;
    let at = |q: BlockPos| world.get_block_state(q);
    let open = at(p.win).is_some_and(|s| s.is_collision_shape_empty());
    let all = foes(bot, eye(p.f))?;
    let sees = |f: &Foe| open && magic::clear(at, eye(p.f), f.body);
    // 精英怪的技能會穿牆，所以很近的不管看不看得到都算
    let elite = all.iter().any(|f| f.elite && (f.far < NEAR || f.far < act::HORDE && sees(f)));
    let heard = all.iter().any(|f| !f.elite && f.kind != Kind::Creeper && f.far < EAR);
    let marks = all.into_iter().filter(|f| !f.elite && f.far < 32. && sees(f)).collect();
    Ok(Look { open, elite, heard, marks })
}

async fn stand(bot: &Client, p: &Post, to: BlockPos) -> Try {
    for _ in 0..4 {
        let me = see::block_at(bot.position()?);
        if me == to { break; }
        act::walk(bot, if me == p.b || to == p.b { to } else { p.b }).await?;
    }
    act::halt(bot, to).await
}
/// 離開技能模式，再把窗戶封起來
async fn shut(bot: &Client, p: &Post) -> Try {
    let begin = Instant::now();
    if magic::on(bot)? { stand(bot, p, p.c).await?; }
    while !magic::switch(bot, false).await? { if begin.elapsed() > Duration::from_secs(90) { return Err("離不開技能模式，窗戶封不起來".into()); } bot.wait_ticks(20).await; }
    for _ in 0..5 {
        if act::block(bot, p.win)?.is_collision_shape_full() { return Ok(()); }
        stand(bot, p, p.f).await?;
        if act::stuff(bot, p.win).await? { return Ok(()); }
        stand(bot, p, p.c).await?;
        bot.wait_ticks(20).await;
    }
    Err("窗戶封不起來".into())
}
/// 在射擊點守著，打到時間到或附近沒怪。回傳打倒幾隻
async fn guard(bot: &Client, p: &Post, until: Instant) -> (u32, Try) {
    let mut kills = 0;
    let did = watch(bot, p, until, &mut kills).await;
    let shut = shut(bot, p).await;
    (kills, did.and(shut))
}
async fn watch(bot: &Client, p: &Post, until: Instant, kills: &mut u32) -> Try {
    let (mut target, mut quiet, mut said, mut seen) = (Instant::now(), Instant::now(), false, Instant::now());
    while Instant::now() < until {
        let hp = bot.health()?;
        if hp <= 0. { return Err("死了".into()); }
        let me = see::block_at(bot.position()?);
        if ![p.f, p.b, p.c].contains(&me) { return Err("不在小房間裡了".into()); }
        let Look { open, elite, heard, marks } = look(bot, p)?;
        if marks.iter().any(|f| RANGE.contains(&f.far)) { (target, seen) = (Instant::now(), Instant::now()); }
        if heard || open { quiet = Instant::now(); }
        if quiet.elapsed() > Duration::from_secs(40) { println!("        這裡沒有怪了，換地方"); return Ok(()); }
        // 真的發生過：牆後面一直聽得到，可是沒有一隻走到窗前，在同一個地方空等了兩分多鐘
        if said && seen.elapsed() > Duration::from_secs(60) { println!("        聽得到但看不到，換地方"); return Ok(()); }
        let turn = choose(hp / *crate::MOST.lock().unwrap(), elite, open, &marks.iter().map(|f| (f.far, f.kind)).collect::<Vec<_>>(), heard, target.elapsed().as_secs());
        match turn {
            Turn::Leave => { println!("        {}，血 {hp:.1}", if elite { "有精英怪" } else { "受傷了" }); return Err(HOME.into()); }
            Turn::Open => {
                if magic::on(bot)? { shut(bot, p).await?; }
                stand(bot, p, p.f).await?;
                act::break_block(bot, p.win).await?;
                target = Instant::now();
                if !said { (said, seen) = (true, Instant::now()); println!("        開窗了，在 {} {} {}", p.win.x, p.win.y, p.win.z); }
            }
            Turn::Shut => shut(bot, p).await?,
            Turn::Cover => { stand(bot, p, p.c).await?; bot.wait_ticks(60).await; }
            Turn::Wait => { bot.wait_ticks(10).await; }
            Turn::Shoot => {
                if !magic::switch(bot, true).await? { bot.wait_ticks(20).await; continue; }
                if !magic::charged() {
                    // 等冷卻的時候，會射箭的在外面就躲一下
                    stand(bot, p, if marks.iter().any(|f| f.kind == Kind::Archer) { p.c } else { p.f }).await?;
                    bot.wait_ticks(5).await;
                    continue;
                }
                stand(bot, p, p.f).await?;
                // 走過來的時候牠會動，再看一次
                let now = look(bot, p)?;
                if now.elite { continue; }
                let Some(f) = now.marks.into_iter().find(|f| RANGE.contains(&f.far)) else { continue };
                magic::shoot(bot, f.body).await;
                bot.wait_ticks(8).await;
                let dead = !f.who.is_alive() || f.who.health().is_ok_and(|h| h <= 0.);
                *kills += dead as u32;
                KILLED.fetch_add(dead as u32, Relaxed);
                println!("        從窗戶放火球，{:.1} 格，{}，血 {:.1}", f.far, if dead { "打倒了" } else { "還沒倒" }, bot.health()?);
            }
        }
    }
    println!("        時間到了");
    Ok(())
}

/// 從地底傳送回家。戰鬥中不能傳，就等一下再試
async fn home(bot: &Client) -> Try {
    let door = build::door().ok_or("沒有家")?;
    for _ in 0..45 {
        crate::ticket::run(bot, "/home estate");
        for _ in 0..40 {
            bot.wait_ticks(1).await;
            if bot.health()? <= 0. { return Err("死了".into()); }
            let me = see::block_at(bot.position()?);
            if nether::apart(me, door) <= 12 && me.y >= door.y - 2 { bot.wait_ticks(20).await; return Ok(()); }
        }
    }
    Err("傳送不回家".into())
}
fn ready(bot: &Client) -> Try {
    let of = |k: Vec<ItemKind>| act::count(bot, &k.into());
    if !magic::learned() { return Err("還沒學技能".into()); }
    if bot.health()? < *crate::MOST.lock().unwrap() * 0.8 || bot.hunger()?.food < 12 { return Err("血或飽食不夠".into()); }
    if act::count(bot, &act::filler())? < BLOCKS { return Err(format!("補牆的方塊不到 {BLOCKS} 塊").into()); }
    if see::lasts(bot, ItemKind::DiamondPickaxe)? < 150 && of(vec![ItemKind::StonePickaxe, ItemKind::IronPickaxe])? < 2 { return Err("鎬不夠".into()); }
    Ok(())
}
/// 這次開程式到現在在地底打倒幾隻
pub static KILLED: AtomicU32 = AtomicU32::new(0);
/// 平常玩的時候，一次狩獵幾分鐘
pub const LONG: u64 = 10;
/// 隔幾 tick 再去：平常 30 分鐘；沒去成 10 分鐘；受傷回來的 60 分鐘。一隻都沒打到的另外記在 will.txt，一次比一次晚去
const EVERY: u32 = 36_000;
/// 平常什麼時候去狩獵
#[derive(Default)]
pub struct Habit { next: u32 }
impl Habit {
    pub fn due(&self, now: u32) -> bool { now >= self.next }
    /// 去過了。went 是真的下去了，hp 是回來剩幾成血
    pub fn done(&mut self, now: u32, went: bool, hp: f32) { self.next = now + if !went { EVERY / 3 } else if hp < 0.6 { EVERY * 2 } else { EVERY }; }
}
/// 能不能出發，不能的話是為什麼
pub fn able(bot: &Client) -> Try { ready(bot) }

/// 從家門口出發，往地底挖一個狩獵點，總共 minutes 分鐘，最後一定回家
pub async fn trip(bot: &Client, fence: &Fence, minutes: u64) -> Try {
    ready(bot)?;
    let (begin, until) = (Instant::now(), Instant::now() + Duration::from_secs(minutes * 60));
    let mut kills = 0;
    let did = tokio::time::timeout(Duration::from_secs(minutes * 60 + 120), async {
        nether::down(bot, fence).await?;
        let mut mole = Mole { way: (begin.elapsed().subsec_nanos() % 4) as usize, bad: vec![] };
        let (mut fails, mut dodges, mut flee) = (0, 0, None);
        while Instant::now() < until {
            let me = see::block_at(bot.position()?);
            if bot.health()? < *crate::MOST.lock().unwrap() * 0.8 { println!("        血剩 {:.1}", bot.health()?); return Err(HOME.into()); }
            // 石鎬快斷了就先做，做不出來又沒有鑽石鎬可以用就回家
            if let Err(e) = crate::trek::picks(bot, me).await && see::lasts(bot, ItemKind::DiamondPickaxe)? < 150 { println!("        {e}"); return Err(HOME.into()); }
            let elite = act::elites(bot, SHY)?.into_iter().min_by_key(|p| p.distance_squared_to(me));
            if let Some(p) = elite {
                let far = p.center().distance_to(me.center());
                println!("        精英怪在 {} {} {}，{far:.1} 格", p.x, p.y, p.z);
                dodges += 1;
                if far < NEAR || dodges > DODGES { return Err(HOME.into()); }
            }
            let near: Vec<Vec3> = foes(bot, me.center())?.into_iter().filter(|f| !f.elite && f.kind != Kind::Creeper && f.far < EAR).map(|f| f.body).collect();
            let sound = near.first().map(|&b| see::block_at(b));
            let next = { let world = chunks(bot)?; let at = |p| world.get_block_state(p); let built = nether::others(at, me, WIDE, fence); let at = |p| go::spare(at, fence, &built, p); match elite.or(flee.take()) { Some(foe) => mole.away(at, me, foe), None => mole.next(at, me, sound, &near) } }.ok_or("四面都挖不過去")?;
            let (path, post) = match next { Next::Post(p, path) => (path, Some(p)), Next::Go(path) => (path, None) };
            let to = path.last().map_or(me, |m| m.to);
            println!("        在 {} {} {}，挖到 {} {} {}{}{}", me.x, me.y, me.z, to.x, to.y, to.z, if sound.is_some() { "，聽到怪物" } else { "" }, if post.is_some() { "，當狩獵點" } else { "" });
            let did = tokio::select! { d = async { for leg in path.chunks(dig::LEG as usize) { dig::bore(bot, leg, None).await?; } dig::plug(bot, &path).await } => d, d = dig::alarm(bot) => d };
            act::press(bot, (None, false));
            if let Err(e) = did {
                println!("        {e}");
                fails += 1;
                if dig::scary(&e) { flee = mole.balk(to, fails); dig::hide(bot).await?; }
                if fails >= 6 { return Err("連續沒做成".into()); }
                continue;
            }
            let Some(p) = post else { fails = 0; continue };
            for q in [p.b.up(1), p.b, p.c.up(1), p.c] { if act::block(bot, q)?.is_collision_shape_full() { act::break_block(bot, q).await?; } }
            let (n, did) = guard(bot, &p, until).await;
            kills += n;
            did?;
            mole.bad.push(p.f);
        }
        Ok(())
    }).await.unwrap_or_else(|_| Err("時間到了還沒收好".into()));
    act::press(bot, (None, false));
    bot.set_crouching(false);
    for _ in 0..30 { if magic::switch(bot, false).await? { break; } }
    println!("        狩獵 {:.1} 分鐘，打倒 {kills} 隻，血 {:.1}", begin.elapsed().as_secs_f64() / 60., bot.health()?);
    home(bot).await?;
    did
}

#[cfg(test)]
mod tests {
    use super::*;
    use azalea::registry::builtin::BlockKind;
    /// 東邊 6 格外有一個大洞穴
    fn cave(p: BlockPos) -> Option<BlockState> { Some(if (6..26).contains(&p.x) && (-8..8).contains(&p.z) && (20..27).contains(&p.y) || p.y >= 64 { BlockKind::Air } else { BlockKind::Stone }.into()) }
    fn dug(p: &Post) -> impl Fn(BlockPos) -> Option<BlockState> + Copy + use<> {
        let p = *p;
        move |q| if [p.f, p.b, p.c].iter().any(|r| q == *r || q == r.up(1)) || q == p.win { Some(BlockKind::Air.into()) } else { cave(q) }
    }
    /// 找得到射擊點，挖過去不會挖破洞穴；開窗以後洞穴裡每一個地方都看不到死角
    #[test]
    fn hides_beside_the_window() {
        let me = BlockPos::new(0, 24, 0);
        let mut m = Mole { way: 0, bad: vec![] };
        let Some(Next::Post(p, path)) = m.next(cave, me, None, &[]) else { panic!("找得到") };
        assert_eq!(path.last().unwrap().to, p.f);
        assert_eq!(dig::bare(cave, me, &path), 0);
        let at = dug(&p);
        let mut seen = 0;
        for x in 6..26 { for z in -8..8 { for y in 20..27 { for (a, b, h) in [(0.5, 0.5, 0.5), (0.05, 0.05, 0.05), (0.95, 0.95, 0.95), (0.05, 0.95, 0.5), (0.95, 0.05, 0.5)] {
            let q = Vec3::new(x as f64 + a, y as f64 + h, z as f64 + b);
            seen += magic::clear(at, eye(p.f), q) as u32;
            for (i, j) in [(-0.3, -0.3), (-0.3, 0.3), (0.3, -0.3), (0.3, 0.3), (0., 0.)] { for h in [0.1, 0.9, 1.7] {
                let body = p.c.center_bottom() + Vec3::new(i, h, j);
                assert!(!magic::clear(at, q, body), "{q:?} 看得到死角 {p:?}");
            } }
        } } } }
        assert!(seen > 500, "窗戶看得到洞穴裡 {seen} 個點");
    }
    /// 附近沒有洞穴就先往下挖，聽到聲音就往那邊
    #[test]
    fn digs_towards_the_noise() {
        let solid = |p: BlockPos| Some(if p.y >= 64 { BlockKind::Air } else { BlockKind::Stone }.into());
        let me = BlockPos::new(0, 40, 0);
        let mut m = Mole { way: 0, bad: vec![] };
        let Some(Next::Go(path)) = m.next(solid, me, None, &[]) else { panic!() };
        assert!(path.last().unwrap().to.y <= 32);
        let Some(Next::Go(path)) = m.next(solid, me, Some(BlockPos::new(0, 40, -14)), &[]) else { panic!() };
        assert!(path.last().unwrap().to.z <= -8, "往聲音那邊");
        let wet = |p: BlockPos| if p.x > 5 { Some(BlockKind::Lava.into()) } else { solid(p) };
        assert!((-9..9).flat_map(|z| (0..9).map(move |x| BlockPos::new(x, 40, z))).all(|p| posts(wet, p).is_empty()), "岩漿旁邊不開窗");
    }
    /// 被嚇回來的地方不再選，連續兩次就往反方向挖
    #[test]
    fn does_not_go_back_to_what_scared_it() {
        // 東邊一個大洞穴
        let cave = |p: BlockPos| Some(if p.y >= 64 || (6..22).contains(&p.x) && (24..29).contains(&p.y) && (-14..15).contains(&p.z) { BlockKind::Air } else { BlockKind::Stone }.into());
        let me = BlockPos::new(0, 24, 0);
        let mut m = Mole { way: 0, bad: vec![] };
        let mut last: Vec<BlockPos> = vec![];
        for n in 1..=2 {
            let Some(next) = m.next(cave, me, Some(BlockPos::new(12, 24, 0)), &[]) else { panic!() };
            let to = match next { Next::Post(p, _) => p.f, Next::Go(path) => path.last().unwrap().to };
            assert!(last.iter().all(|l| nether::apart(*l, to) > 6 || (l.y - to.y).abs() > 4), "又去 {to:?}");
            last.push(to);
            assert_eq!(m.balk(to, n).is_some(), n == 2);
        }
        let Some(Next::Go(path)) = m.away(cave, me, BlockPos::new(8, 24, 0)) else { panic!() };
        assert!(path.last().unwrap().to.x <= 0, "要往反方向");
    }
    /// 隔著石頭有精英怪就往另一邊挖，每一步都離牠更遠；開窗就看得到怪物的地方先選
    #[test]
    fn digs_away_from_elites_and_picks_a_window_with_prey() {
        let solid = |p: BlockPos| Some(if p.y >= 64 { BlockKind::Air } else { BlockKind::Stone }.into());
        let me = BlockPos::new(0, 40, 0);
        for foe in [BlockPos::new(8, 40, 0), BlockPos::new(-7, 42, 2), BlockPos::new(1, 38, -8)] {
            let Some(Next::Go(path)) = (Mole { way: 0, bad: vec![] }).away(solid, me, foe) else { panic!("{foe:?}") };
            let mut far = me.distance_squared_to(foe);
            for m in &path { assert!(m.to.distance_squared_to(foe) >= far - 9, "{foe:?} {path:?}"); far = far.max(m.to.distance_squared_to(foe)); }
            assert!(far > me.distance_squared_to(foe));
        }
        let me = BlockPos::new(0, 24, 0);
        for z in [-6., 6.] {
            let prey = Vec3::new(14., 20.9, z);
            let mut m = Mole { way: 0, bad: vec![] };
            let Some(Next::Post(p, _)) = m.next(cave, me, None, &[prey]) else { panic!("找得到") };
            assert!(magic::clear(dug(&p), eye(p.f), prey), "看不到 {prey:?}：{p:?}");
        }
    }
    /// 平常 30 分鐘去一次，沒去成早點再試，受重傷就隔久一點
    #[test]
    fn hunts_now_and_then() {
        let mut h = Habit::default();
        assert!(h.due(0));
        for (went, hp, wait) in [(true, 1., 36_000), (false, 1., 12_000), (true, 0.4, 72_000)] {
            h.done(1000, went, hp);
            assert!(!h.due(999 + wait) && h.due(1000 + wait));
        }
    }
    /// 精英怪和受傷最優先；太近的躲，6 到 20 格的才打
    #[test]
    fn safety_first() {
        let z = |d: f64| [(d, Kind::Melee)];
        assert_eq!(choose(1., true, true, &z(10.), true, 0), Turn::Leave);
        assert_eq!(choose(0.7, false, true, &z(10.), true, 0), Turn::Leave);
        assert_eq!(choose(1., false, false, &[], true, 0), Turn::Open);
        assert_eq!(choose(1., false, false, &[], false, 0), Turn::Wait);
        assert_eq!((choose(1., false, true, &z(10.), true, 0), choose(1., false, true, &z(3.), true, 0)), (Turn::Shoot, Turn::Cover));
        assert_eq!(choose(1., false, true, &[(7., Kind::Creeper)], true, 0), Turn::Cover);
        assert_eq!(choose(1., false, true, &[(4., Kind::Melee), (10., Kind::Melee)], true, 0), Turn::Cover);
        assert_eq!((choose(1., false, true, &z(25.), true, 5), choose(1., false, true, &[], true, 20)), (Turn::Wait, Turn::Shut));
    }
    /// 在亂數做的洞穴裡，從 16 個地方往下找：大多找得到，挖過去都沒挖破洞穴，也不靠近岩漿
    #[test]
    fn finds_posts_in_random_caves() {
        // 幾個平滑的波疊起來，很接近真的洞穴：有大廳也有細長的通道
        let rough = |p: BlockPos, n: i32| { let (x, y, z) = (p.x as f64 + n as f64 * 71., p.y as f64, p.z as f64 - n as f64 * 37.); (x / 9.).sin() * (z / 11.).cos() + (y / 5.).sin() * (x / 13. + z / 7.).cos() + (z / 6. + y / 9.).sin() * 0.6 };
        let world = |p: BlockPos, n: i32| Some(if p.y >= 64 { BlockKind::Air } else if p.y < 56 && rough(p, n) > 0.95 { if p.y < 10 { BlockKind::Lava } else { BlockKind::Air } } else { BlockKind::Stone }.into());
        let told = act::tests::share(16, |n| {
            let n = n as i32;
            let mut me = BlockPos::new(0, 58, 0);
            let (mut m, mut slow) = (Mole { way: n as usize % 4, bad: vec![] }, 0);
            let mut dug: HashSet<BlockPos> = [me, me.up(1)].into();
            for step in 0..14 {
                let begin = Instant::now();
                let next = m.next(|p| if dug.contains(&p) { Some(BlockState::AIR) } else { world(p, n) }, me, None, &[]);
                slow = slow.max(begin.elapsed().as_millis());
                match next {
                    Some(Next::Post(p, path)) => {
                        assert_eq!(dig::bare(|p| if dug.contains(&p) { Some(BlockState::AIR) } else { world(p, n) }, me, &path), 0);
                        assert!(!nether::beside(|p| world(p, n), p.f));
                        return Some((step, view(|q| world(q, n), &p), slow));
                    }
                    Some(Next::Go(path)) => { for q in path.iter().flat_map(|s| s.dig.clone()) { dug.insert(q); } me = path.last().unwrap().to; }
                    None => return None,
                }
            }
            None
        });
        println!("{told:?}");
        assert!(told.iter().flatten().count() >= 13, "{told:?}");
    }
}
