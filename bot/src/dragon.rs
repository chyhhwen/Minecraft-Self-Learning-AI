//! 打終界龍：從平台走到島上，用弓把水晶一顆一顆打掉，龍停在中間的時候才靠近用劍打頭，牠噴紫色的霧就繞到後面。
//! 有弓和箭就自己來，見 will.rs，也可以用 menu dragon 叫。照原版的規則寫的，沒有在真伺服器試過；伺服器改過龍的話，不一定打得贏。
//! 有兩顆水晶外面有鐵欄杆。留著的話龍一直補血，打不完，所以最後才在旁邊墊高上去，拆開一面，下來再射
use crate::{act::{self, Try}, blaze, bow, hell, mood, potion::{self, Plight}, see, trek};
use azalea::block::BlockState;
use azalea::core::entity_id::MinecraftEntityId;
use azalea::ecs::query::{With, Without};
use azalea::entity::{LocalEntity, LookDirection, metadata::{Creepy, EnderDragon, EndCrystal, Phase}};
use azalea::prelude::*;
use azalea::protocol::packets::game::{ServerboundAttack, ServerboundPunch};
use azalea::registry::builtin::{BlockKind, EntityKind};
use azalea::world::ChunkStorage;
use azalea::{BlockPos, EntityRef, Vec3};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// 開打要有幾支箭、幾塊搭橋的方塊、幾份吃的。模擬裡 10 顆水晶用不到一半的箭
const NEED: (i32, usize, i32) = (ARROWS, 64, 8);
pub const ARROWS: i32 = 48;
/// 箭剩這麼多就不射飛在天上的龍，留給水晶
const SAVE: i32 = 16;
/// 離中間這麼遠算在島上，不用再往裡面走
const ISLE: f64 = 48.;
/// 射水晶站多遠。太近會被炸到，太遠射不準
const RANGE: std::ops::RangeInclusive<f64> = 14. ..=44.;
const HOME: &str = "太危險，先回家";

/// 龍現在在做什麼。伺服器送來的編號：3 是降落，5 到 7 是停在中間（5 在噴霧），9 是死掉
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode { Fly, Land, Breathe, Sit, Dying }
fn mode(phase: i32) -> Mode { match phase { 3 => Mode::Land, 5 => Mode::Breathe, 6 | 7 => Mode::Sit, 9 => Mode::Dying, _ => Mode::Fly } }
/// 接下來做什麼
#[derive(Clone, Copy, Debug, PartialEq)]
enum Turn { Leave, Dodge, Heal, Crystal, Head, Back, Shoot, Wait }
/// hp 是血剩幾成，healing 是正在補，fog 是腳邊有龍的霧或火球，left 是打得到的水晶還有幾顆，arrows 是幾支箭
fn choose(hp: f32, healing: bool, fog: bool, left: usize, arrows: i32, dragon: Option<Mode>) -> Turn {
    if hp <= 0.3 { return Turn::Leave; }
    if fog { return Turn::Dodge; }
    if hp < if healing { 0.85 } else { 0.55 } { return Turn::Heal; }
    match dragon {
        Some(Mode::Sit) => Turn::Head,
        Some(Mode::Breathe) => Turn::Back,
        _ if left > 0 && arrows > 0 => Turn::Crystal,
        Some(Mode::Fly) if arrows > SAVE => Turn::Shoot,
        _ => Turn::Wait,
    }
}
/// 龍的身體中間在 at、面向 yaw 度的時候，頭在哪裡。龍的模型是反過來的，頭在背後那邊 6.5 格，停下來會低 1 格
fn head(at: Vec3, yaw: f32) -> Vec3 { let y = (yaw as f64).to_radians(); at + Vec3::new(y.sin() * 6.5, -1., -y.cos() * 6.5) }
fn flat(a: Vec3, b: Vec3) -> f64 { (a.x - b.x).hypot(a.z - b.z) }
/// 找路。先只走現成的地面，走不到才挖終界石、墊高或搭橋
pub fn route(chunks: &ChunkStorage, me: BlockPos, aim: BlockPos, done: impl Fn(BlockPos) -> bool, blocks: usize) -> Option<Vec<trek::Step>> {
    let find = |blocks, soft| trek::plan(|p| chunks.get_block_state(p), me, aim, &done, &trek::Rules { blocks, keep: &|_| false, shun: &|_| false, low: 40, high: 250, soft });
    find(0, |_| false).or_else(|| find(blocks, |s| BlockKind::from(s) == BlockKind::EndStone || trek::soft(s)))
}
/// 這一段先走到離中間多遠。一次走 20 格，免得一次搭太長
fn leg(far: f64) -> f64 { (far - 20.).max(ISLE - 4.) }
/// 站得住：腳下是實的，身體過得去。底下是虛空的地方一定不會選
fn ground(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, p: BlockPos) -> bool { trek::stands(at, p) }

/// 站在哪裡射得到這顆水晶、往哪邊看。from 是走得到的地方和要走幾步，近的先試 400 格，都不行再試四個正方向的，
/// 拆開的欄杆只有正對著才射得進去
fn post(chunks: &ChunkStorage, from: &[(BlockPos, i32)], crystal: Vec3, speed: f64) -> Option<(BlockPos, (f32, f32))> {
    let at = |p| chunks.get_block_state(p);
    let mid = crystal.up(1.);
    let far = || from.iter().map(|a| a.0).filter(|p| RANGE.contains(&flat(p.center_bottom(), crystal)));
    let ahead = far().filter(|p| { let d = p.center_bottom() - crystal; d.x.abs().min(d.z.abs()) < 4. });
    far().take(400).chain(ahead).find_map(|p| Some((p, bow::clean(at, p.center_bottom().up(1.62), mid, 1., speed)?)))
}
/// 水晶外面有沒有鐵欄杆
fn caged(at: impl Fn(BlockPos) -> Option<BlockState>, c: Vec3) -> bool { let b = BlockPos::from(c); [(2, 0), (-2, 0), (0, 2), (0, -2)].iter().any(|d| at(b + BlockPos::new(d.0, 0, d.1)).is_some_and(|s| BlockKind::from(s) == BlockKind::IronBars)) }
/// 拆欄杆：從地上哪一格往上墊、墊幾格、拆哪 9 根。柱子外面隔一格，from 裡最近的那一邊
fn window(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, from: &[(BlockPos, i32)], c: Vec3) -> Option<(BlockPos, i32, Vec<BlockPos>)> {
    let b = BlockPos::from(c);
    from.iter().find_map(|&(p, _)| {
        let d = [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().find(|d| (p.x, p.z) == (b.x + d.0 * 4, b.z + d.1 * 4))?;
        let high = b.y - p.y;
        if high < 1 || !(0..=high + 1).all(|y| trek::free(at, p.up(y))) { return None; }
        Some((p, high, (-1..=1).flat_map(|y| (-1..=1).map(move |k| b + BlockPos::new(d.0 * 2 + d.1 * k, -y, d.1 * 2 + d.0 * k))).collect()))
    })
}
/// 從 me 走得到哪裡，近的在前面
fn walk(chunks: &ChunkStorage, me: BlockPos, wide: i32) -> Vec<(BlockPos, i32)> {
    let at = |p| chunks.get_block_state(p);
    let mut seen = HashMap::from([(me, 0)]);
    let mut all = vec![(me, 0)];
    let mut n = 0;
    while n < all.len() {
        let (p, steps) = all[n];
        n += 1;
        for (x, z) in [(1, 0), (-1, 0), (0, 1), (0, -1)] { for y in [0, 1, -1] {
            let q = p + BlockPos::new(x, y, z);
            if (q.x - me.x).abs().max((q.z - me.z).abs()) > wide || seen.contains_key(&q) || !ground(at, q) || y == 1 && !trek::free(at, p.up(2)) || y == -1 && !trek::free(at, q.up(2)) { continue; }
            seen.insert(q, steps + 1);
            all.push((q, steps + 1));
        } }
    }
    all
}

struct Fight<'a> { bot: &'a Client, begin: Instant, healing: bool, /** 射過幾箭都沒破、先不管的水晶 */ skip: Vec<Vec3>, /** 每顆射了幾箭 */ shots: HashMap<(i32, i32, i32), u32>, /** 上次揮劍 */ hit: Instant, fails: u32, dealt: f32 }
impl Fight<'_> {
    fn chunks(&self) -> azalea::Result<ChunkStorage> { Ok(self.bot.world()?.read().chunks.clone()) }
    fn dragon(&self) -> azalea::Result<Option<(EntityRef, Mode)>> { Ok(see::near::<With<EnderDragon>>(self.bot)?.into_iter().next().map(|e| { let m = mode(e.get_component::<Phase>().map_or(0, |p| p.0)); (e, m) })) }
    fn crystals(&self) -> azalea::Result<Vec<Vec3>> {
        let mut all: Vec<Vec3> = see::near::<With<EndCrystal>>(self.bot)?.iter().filter_map(|e| e.position().ok()).filter(|p| !self.skip.iter().any(|s| s.distance_to(*p) < 1.)).collect();
        let me = self.bot.position()?;
        // 有欄杆的最後才打
        let chunks = self.chunks()?;
        all.sort_by(|a, b| { let shut = |c: &Vec3| caged(|p| chunks.get_block_state(p), *c); shut(a).cmp(&shut(b)).then(flat(*a, me).total_cmp(&flat(*b, me))) });
        Ok(all)
    }
    /// 龍的霧和火球在哪裡
    fn fog(&self) -> azalea::Result<Vec<Vec3>> { Ok(see::near::<Without<LocalEntity>>(self.bot)?.iter().filter(|e| e.kind().is_ok_and(|k| matches!(k, EntityKind::AreaEffectCloud | EntityKind::DragonFireball))).filter_map(|e| e.position().ok()).collect()) }
    /// 走到 done 說可以的地方。踩空的地方不會走
    async fn go(&self, aim: BlockPos, done: impl Fn(BlockPos) -> bool) -> Try {
        let (bot, chunks) = (self.bot, self.chunks()?);
        let path = route(&chunks, see::block_at(bot.position()?), aim, done, trek::blocks(bot)?).ok_or("找不到路")?;
        let hp = bot.health()?;
        // 被打或腳邊有霧就停下來重想
        let watch = || -> Try { let me = bot.position()?; if bot.health()? < hp - 2.5 || self.fog()?.iter().any(|f| flat(*f, me) < 4.) { Err(act::DISTURBED.into()) } else { Ok(()) } };
        trek::follow(bot, &path, &watch).await
    }

    async fn turn(&mut self) -> Try<bool> {
        let bot = self.bot;
        if bot.health()? <= 0. { return Err("死了".into()); }
        let (me, hp) = (bot.position()?, bot.health()? / *crate::MOST.lock().unwrap());
        let dragon = self.dragon()?;
        if let Some((d, Mode::Dying)) = &dragon { return self.won(d).await.map(|_| true); }
        // 終界使者生氣了就先打牠
        if let Some(e) = see::near::<Without<LocalEntity>>(bot)?.into_iter().find(|e| e.kind().is_ok_and(|k| k == EntityKind::Enderman) && e.get_component::<Creepy>().is_some_and(|c| c.0) && e.position().is_ok_and(|p| p.distance_to(me) < 3.5)) { self.slash(&e).await?; return Ok(false); }
        if let Err(e) = act::ward(bot).await { println!("        {e}"); }
        let (fog, crystals) = (self.fog()?, self.crystals()?);
        let near = fog.iter().any(|f| flat(*f, me) < 5.5 && (f.y - me.y).abs() < 6.);
        let turn = choose(hp, self.healing, near, crystals.len(), bow::arrows(bot)?, dragon.as_ref().map(|d| d.1));
        self.healing = turn == Turn::Heal;
        let here = see::block_at(me);
        match turn {
            Turn::Leave => return Err(HOME.into()),
            Turn::Dodge => self.go(here, |p| p != here && !fog.iter().any(|f| flat(*f, p.center_bottom()) < 7.)).await?,
            Turn::Heal => {
                // 離中間遠一點再吃
                if flat(me, Vec3::ZERO) < 24. { self.go(here, |p| flat(p.center_bottom(), Vec3::ZERO) >= 26.).await?; }
                potion::sip(bot, Plight { weak: true, tough: true, ..Default::default() }).await?;
                act::drink(bot).await?;
                if bot.hunger()?.food <= 19 { act::eat(bot).await?; }
                bot.wait_ticks(20).await;
            }
            Turn::Crystal => {
                let c = crystals[0];
                if let Err(e) = self.pop(c).await { println!("        水晶 {:.0} {:.0} {:.0}：{e}", c.x, c.y, c.z); if e.to_string() != act::DISTURBED { self.skip.push(c); } }
            }
            Turn::Shoot => {
                let (d, _) = dragon.ok_or("龍不見了")?;
                let far = d.position()?.distance_to(me);
                if far > 40. { bot.wait_ticks(10).await; return Ok(false); }
                let was = d.health().unwrap_or(0.);
                bow::at(bot, &d).await?;
                bot.wait_ticks(far as usize / 3 + 2).await;
                self.count(was, &d, "射龍");
            }
            Turn::Head | Turn::Back => { let (d, m) = dragon.ok_or("龍不見了")?; self.melee(&d, m).await?; }
            // 等牠降落：站在離中間十幾格的地方，不要看終界使者的眼睛
            Turn::Wait => {
                if !(10. ..=20.).contains(&flat(me, Vec3::ZERO)) { self.go(here, |p| (11. ..=18.).contains(&flat(p.center_bottom(), Vec3::ZERO))).await?; }
                bot.set_direction(bot.direction()?.y_rot(), 60.);
                bot.wait_ticks(10).await;
                if dragon.is_none() && crystals.is_empty() && self.begin.elapsed() > Duration::from_secs(60) { crate::will::mark("won"); return Err("沒看到龍，可能已經有人打倒了".into()); }
            }
        }
        Ok(false)
    }
    /// 打掉一顆水晶。20 箭還沒破就先不管
    async fn pop(&mut self, c: Vec3) -> Try {
        let bot = self.bot;
        let key = BlockPos::from(c);
        let n = self.shots.entry((key.x, key.y, key.z)).or_default();
        *n += 1;
        if *n > 20 { return Err("射了 20 箭還沒破，先不管".into()); }
        let here = see::block_at(bot.position()?);
        let chunks = self.chunks()?;
        let mut from = walk(&chunks, here, 56);
        from.sort_by_key(|a| a.1);
        let speed = bow::speed(bow::gun(bot)?.ok_or("沒有弓也沒有弩")?);
        let Some((spot, _)) = post(&chunks, &from, c, speed) else {
            if !caged(|p| chunks.get_block_state(p), c) { return Err("擋住了，射不到".into()); }
            return self.open(&chunks, &from, c).await;
        };
        if spot != here {
            println!("        走到 {} {} {}，射 {:.0} {:.0} {:.0} 的水晶", spot.x, spot.y, spot.z, c.x, c.y, c.z);
            return self.go(spot, |p| p == spot).await;
        }
        act::halt(bot, spot).await?;
        let mid = c.up(1.);
        bow::loose(bot, || Ok(bow::clean(|p| chunks.get_block_state(p), bot.eye_position()?, mid, 1., speed).ok_or("擋住了")?)).await?;
        for _ in 0..120 { bot.wait_ticks(1).await; if !self.crystals()?.iter().any(|p| p.distance_to(c) < 1.) { println!("        打掉一顆水晶，剩 {} 支箭", bow::arrows(bot)?); mood::say(bot, mood::Mood::Won); return Ok(()); } }
        Ok(())
    }
    /// 墊高到水晶旁邊，拆開一面欄杆再下來。會離地十幾格，血夠才上去；站在旁邊不能打水晶，會被炸死
    async fn open(&mut self, chunks: &ChunkStorage, from: &[(BlockPos, i32)], c: Vec3) -> Try {
        let bot = self.bot;
        if bot.health()? / *crate::MOST.lock().unwrap() < 0.85 { self.healing = true; return Ok(()); }
        let (base, high, bars) = window(|p| chunks.get_block_state(p), from, c).ok_or("欄杆旁邊沒地方墊高")?;
        if trek::blocks(bot)? < high as usize + 4 { return Err(format!("方塊不夠墊 {high} 格").into()); }
        if see::block_at(bot.position()?) != base { return self.go(base, |p| p == base).await; }
        println!("        墊高 {high} 格去拆欄杆");
        act::halt(bot, base).await?;
        let key = BlockPos::from(c);
        let did: Try = async {
            for n in 0..high { act::up(bot).await?; if see::block_at(bot.position()?).y < base.y + n { return Err("被打下來了".into()); } }
            for b in bars { if BlockKind::from(act::block(bot, b)?) == BlockKind::IronBars { act::break_block(bot, b).await?; } }
            Ok(())
        }.await;
        // 失敗最多再試三次
        if did.is_err() { *self.shots.entry((key.x, key.y, key.z)).or_default() += 5; }
        // 掉下去的話喝緩降，還站在上面就一格一格拆下來
        if !bot.physics()?.on_ground() { potion::sip(bot, Plight { falling: true, ..Default::default() }).await?; }
        for _ in 0..high { let me = see::block_at(bot.position()?); if (me.x, me.z) != (base.x, base.z) || me.y <= base.y { break; } act::down(bot).await?; }
        if let Err(e) = did { println!("        欄杆沒拆成：{e}"); }
        Ok(())
    }
    /// 停在中間的時候：平常打頭；噴霧的時候站到另一邊打身體
    async fn melee(&mut self, d: &EntityRef, m: Mode) -> Try {
        let bot = self.bot;
        let (at, yaw) = (d.position()?, d.get_component::<LookDirection>().map_or(0., |l| l.y_rot()));
        let h = head(at, yaw);
        let way = (h - at) * (1. / flat(h, at).max(0.1));
        // 頭底下，或背後 5 格
        let to = if m == Mode::Breathe { at - Vec3::new(way.x, 0., way.z) * 5. } else { h };
        let me = bot.position()?;
        let reach = if m == Mode::Breathe { flat(me, to) < 3.5 } else { bot.eye_position()?.distance_to(h) < 3.4 };
        if !reach {
            let goal = BlockPos::from(Vec3::new(to.x, me.y, to.z));
            return self.go(goal, |p| flat(p.center_bottom(), to) < 2.2).await;
        }
        if let Err(e) = potion::sip(bot, Plight { tough: true, ..Default::default() }).await { println!("        {e}"); }
        act::wield(bot)?;
        let look = azalea::bot::direction_looking_at(bot.eye_position()?, if m == Mode::Breathe { at.up(1.) } else { h });
        bot.set_direction(look.y_rot(), look.x_rot());
        // 跳起來往下掉的時候打，傷害 1.5 倍
        bot.set_jumping(true);
        let was = d.health().unwrap_or(0.);
        for _ in 0..24 {
            bot.wait_ticks(1).await;
            let body = bot.physics()?;
            if self.hit.elapsed() >= Duration::from_millis(650) && !body.on_ground() && body.velocity.y < 0. {
                bot.set_jumping(false);
                // 頭、脖子、身體是分開算的，編號接在龍後面：頭是 1，身體是 3。打頭才是全部的傷害
                let id = d.minecraft_id()?;
                bot.write_packet(ServerboundAttack { entity_id: MinecraftEntityId(*id + if m == Mode::Breathe { 3 } else { 1 }) });
                bot.write_packet(ServerboundPunch);
                self.hit = Instant::now();
                break;
            }
        }
        bot.set_jumping(false);
        bot.wait_ticks(2).await;
        self.count(was, d, if m == Mode::Breathe { "砍身體" } else { "砍頭" });
        Ok(())
    }
    async fn slash(&mut self, e: &EntityRef) -> Try {
        let bot = self.bot;
        act::wield(bot)?;
        let look = azalea::bot::direction_looking_at(bot.eye_position()?, e.position()?.up(1.));
        bot.set_direction(look.y_rot(), look.x_rot());
        if bot.attack_cooldown_remaining_ticks() == 0 { e.attack(); }
        bot.wait_ticks(2).await;
        Ok(())
    }
    fn count(&mut self, was: f32, d: &EntityRef, how: &str) {
        let now = d.health().unwrap_or(0.);
        if now < was { self.dealt += was - now; println!("        {how}：龍的血 {was:.0} → {now:.0}，自己 {:.0}", self.bot.health().unwrap_or(0.)); }
    }
    /// 等牠死透，站遠一點撿經驗
    async fn won(&self, d: &EntityRef) -> Try {
        println!("        終界龍倒下了！打了 {} 秒", self.begin.elapsed().as_secs());
        mood::tell(self.bot, "我打倒終界龍了！".into());
        crate::trace::mark("打倒終界龍");
        crate::will::mark("won");
        for _ in 0..300 { self.bot.wait_ticks(1).await; if !d.is_alive() || d.position().is_err() { break; } }
        self.bot.wait_ticks(100).await;
        Ok(())
    }
}

/// 帶的東西夠不夠打
pub fn ready(bot: &Client) -> Try {
    if bow::gun(bot)?.is_none() { return Err("沒有弓也沒有弩".into()); }
    let (n, b, f) = (bow::arrows(bot)?, trek::blocks(bot)?, act::count(bot, &act::food())?);
    if n < NEED.0 { return Err(format!("只有 {n} 支箭，打龍要 {} 支", NEED.0).into()); }
    if b < NEED.1 { return Err(format!("只有 {b} 塊搭橋的方塊，要 {} 塊", NEED.1).into()); }
    if f < NEED.2 { return Err(format!("只有 {f} 份吃的，要 {} 份", NEED.2).into()); }
    if !act::strong(bot)? { return Err("沒有好的劍，或血不夠".into()); }
    Ok(())
}
/// 剛到終界：走到島上，開始打，打到贏、太危險或 until。不管怎樣結束，外面都會傳送回家
pub async fn slay(bot: &Client, until: Instant) -> Try {
    ready(bot)?;
    let mut f = Fight { bot, begin: Instant::now(), healing: false, skip: vec![], shots: HashMap::new(), hit: Instant::now(), fails: 0, dealt: 0. };
    let did = loop {
        if Instant::now() > until { break Err("時間到了".into()); }
        if !crate::end::inside(bot)? { break Err("不在終界了".into()); }
        if f.fails >= 25 { break Err("一直走不動".into()); }
        let me = bot.position()?;
        let far = flat(me, Vec3::ZERO);
        // 還在外面的平台上：往中間走，沒有路就搭橋
        let step = async {
            if far > ISLE { return f.go(BlockPos::new(0, me.y as i32, 0), |p| flat(p.center_bottom(), Vec3::ZERO) <= leg(far)).await.map(|_| false); }
            f.turn().await
        };
        match tokio::time::timeout(Duration::from_secs(180), step).await {
            Ok(Ok(true)) => break Ok(()),
            Ok(Ok(false)) => f.fails = 0,
            Ok(Err(e)) => { let s = e.to_string(); if s == HOME || bot.health()? <= 0. { break Err(e); } if s != act::DISTURBED { println!("        {s}"); f.fails += 1; } }
            Err(_) => { println!("        這一步做太久"); f.fails += 1; }
        }
        blaze::still(bot);
    };
    blaze::still(bot);
    println!("        打龍打了 {} 秒，一共扣牠 {:.0} 滴血，自己血 {:.1}", f.begin.elapsed().as_secs(), f.dealt, bot.health()?);
    if bot.health()? > 0. && crate::end::inside(bot)? { hell::recall(bot).await?; }
    did
}
/// 中間那座小噴泉最高的基岩在哪裡，龍會停在上面
#[cfg(test)]
fn perch(at: impl Fn(BlockPos) -> Option<BlockState>) -> Option<i32> { (40..90).rev().find(|&y| at(BlockPos::new(0, y, 0)).is_some_and(|s| BlockKind::from(s) == BlockKind::Bedrock)) }

#[cfg(test)]
mod tests {
    use super::*;
    use azalea::registry::builtin::ItemKind;
    use azalea::core::position::ChunkPos;
    use azalea::physics::collision::BlockWithShape;
    use azalea::world::{Chunk, PartialChunkStorage};
    use BlockKind::*;

    /// 照原版做一座島：半徑 70 的終界石、中間的噴泉、一圈 10 根黑曜石柱，第 1、2 根的水晶外面有鐵欄杆。
    /// 回傳水晶在哪裡、有沒有欄杆
    fn isle(turn: usize) -> (PartialChunkStorage, ChunkStorage, Vec<(Vec3, bool)>) {
        let (mut near, mut chunks) = (PartialChunkStorage::new(9), ChunkStorage::default());
        for x in -7..=7 { for z in -7..=7 { near.set(&ChunkPos::new(x, z), Some(Chunk::default()), &mut chunks); } }
        let set = |x: i32, y: i32, z: i32, k: BlockKind| { chunks.set_block_state(BlockPos::new(x, y, z), k.into()); };
        let top = |x: i32, z: i32| 60 + (((x as f64) / 11.).sin() * 1.5 + ((z as f64) / 13.).cos() * 1.5).round() as i32;
        for x in -70..=70i32 { for z in -70..=70i32 { if x * x + z * z <= 4900 { for y in 50..=top(x, z) { set(x, y, z, EndStone); } } } }
        for y in 58..=65 { set(0, y, 0, Bedrock); }
        for x in -3..=3i32 { for z in -3..=3i32 { if x * x + z * z <= 12 { set(x, 61, z, Bedrock); for y in 62..66 { if (x, z) != (0, 0) { set(x, y, z, Air); } } } } }
        let mut all = vec![];
        for i in 0..10usize {
            let size = (i + turn) % 10;
            let a = 2. * (-std::f64::consts::PI + std::f64::consts::PI / 10. * i as f64);
            let (cx, cz) = ((42. * a.cos()).floor() as i32, (42. * a.sin()).floor() as i32);
            let (r, high, caged) = (2 + size as i32 / 3, 76 + size as i32 * 3, size == 1 || size == 2);
            for x in -r..=r { for z in -r..=r { if x * x + z * z <= r * r + 1 { for y in 50..high { set(cx + x, y, cz + z, Obsidian); } } } }
            set(cx, high, cz, Bedrock);
            if caged { for x in -2..=2i32 { for z in -2..=2i32 { for y in 0..=3 { if x.abs() == 2 || z.abs() == 2 || y == 3 { set(cx + x, high + y, cz + z, IronBars); } } } } }
            all.push((Vec3::new(cx as f64 + 0.5, high as f64 + 1., cz as f64 + 0.5), caged));
        }
        (near, chunks, all)
    }
    /// 沒有欄杆的 8 顆都找得到地方射；有欄杆的 2 顆先射不到，墊高拆開一面以後就射得到。用原版的誤差射射看要幾支箭
    #[test]
    fn finds_a_spot_for_every_crystal() {
        let mut seed = 7u64;
        let mut rand = || { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed >> 11) as f64 / (1u64 << 53) as f64 };
        let (mut most, mut sum) = (0, 0);
        for turn in 0..3 {
            let (_near, chunks, all) = isle(turn);
            let at = |p| chunks.get_block_state(p);
            let mut me = BlockPos::new(40, 0, 6);
            me.y = (50..80).find(|&y| ground(at, BlockPos::new(me.x, y, me.z))).unwrap();
            let mut used = 0;
            for (c, caged) in all {
                let from = walk(&chunks, me, 56);
                let got = post(&chunks, &from, c, bow::speed(ItemKind::Bow));
                assert_eq!(super::caged(at, c), caged);
                let got = if caged {
                    assert!(got.is_none(), "欄杆裡的不該射得到 {c:?}");
                    let (base, high, bars) = window(at, &from, c).unwrap_or_else(|| panic!("{c:?} 旁邊沒地方墊高"));
                    println!("水晶 {c:?}：站 {base:?} 墊高 {high} 格");
                    for &b in &bars {
                        assert_eq!(BlockKind::from(at(b).unwrap()), IronBars);
                        // 從柱子上搆得到：中心離眼睛不超過 4 格
                        assert!(b.center().distance_to(base.up(high).center_bottom().up(1.62)) < 4.);
                    }
                    for b in bars { chunks.set_block_state(b, Air.into()); }
                    post(&chunks, &from, c, bow::speed(ItemKind::Bow))
                } else { got };
                let (p, look) = got.unwrap_or_else(|| panic!("找不到地方射 {c:?}"));
                me = p;
                // 原版的箭每一軸會偏一點，平均 0、標準差 0.0075
                let eye = p.center_bottom().up(1.62);
                let mut n = 0;
                loop {
                    n += 1;
                    let mut g = || (0..12).map(|_| rand()).sum::<f64>() - 6.;
                    let off = 0.0172275f64.to_degrees() / 2.; // 三角分布換成差不多寬的角度
                    if bow::hits(at, eye, (look.0 + (g() * off) as f32, look.1 + (g() * off) as f32), c.up(1.), 1., 0., bow::speed(ItemKind::Bow)) { break; }
                    assert!(n < 60, "射了 60 箭都沒中 {c:?}，仰角 {}", look.1);
                }
                used += n;
            }
            (most, sum) = (most.max(used), sum + used);
        }
        println!("10 顆水晶平均用 {:.1} 支箭，最多 {most} 支", sum as f64 / 3.);
        assert!(most < NEED.0, "帶的箭不夠：{most}");
    }
    /// 頭在龍的背後那邊。站在頭底下打得到頭；從哪邊停下來都找得到地方站
    #[test]
    fn stands_under_the_head() {
        let (_near, chunks, _) = isle(0);
        let at = |p| chunks.get_block_state(p);
        let y = perch(at).unwrap() + 1;
        let from = walk(&chunks, BlockPos::new(12, (50..80).find(|&y| ground(at, BlockPos::new(12, y, 0))).unwrap(), 0), 30);
        for k in 0..16 {
            let yaw = k as f32 * 22.5;
            let mid = Vec3::new(0.5, y as f64, 0.5);
            let h = head(mid, yaw);
            assert!((flat(h, mid) - 6.5).abs() < 0.01 && h.y < mid.y);
            let spot = from.iter().filter(|(p, _)| flat(p.center_bottom(), h) < 2.2).map(|(p, _)| p.center_bottom().up(1.62).distance_to(h)).min_by(|a, b| a.total_cmp(b));
            assert!(spot.is_some_and(|d| d < 3.4), "{yaw} 度打不到頭：{spot:?}");
            let back = mid - (h - mid) * (5. / 6.5);
            assert!(from.iter().any(|(p, _)| flat(p.center_bottom(), back) < 2.2), "{yaw} 度背後沒地方站");
        }
    }
    /// 太危險先走，有霧先躲，血少先補，停下來才近身，不然先打水晶再射龍
    #[test]
    fn decides_in_order() {
        use Mode::*;
        assert_eq!(choose(0.25, false, true, 8, 64, Some(Sit)), Turn::Leave);
        assert_eq!(choose(0.5, false, true, 8, 64, Some(Sit)), Turn::Dodge);
        assert_eq!(choose(0.5, false, false, 8, 64, Some(Sit)), Turn::Heal);
        assert_eq!(choose(0.7, true, false, 8, 64, Some(Sit)), Turn::Heal, "補到夠才出來");
        assert_eq!(choose(0.7, false, false, 8, 64, Some(Sit)), Turn::Head);
        assert_eq!(choose(0.9, false, false, 0, 64, Some(Breathe)), Turn::Back);
        assert_eq!(choose(0.9, false, false, 8, 64, Some(Fly)), Turn::Crystal);
        assert_eq!(choose(0.9, false, false, 0, 64, Some(Fly)), Turn::Shoot);
        assert_eq!(choose(0.9, false, false, 0, SAVE, Some(Fly)), Turn::Wait);
        assert_eq!(choose(0.9, false, false, 0, 64, Some(Land)), Turn::Wait);
        assert_eq!(choose(0.9, false, false, 0, 64, None), Turn::Wait);
        assert_eq!([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map(mode), [Fly, Fly, Fly, Land, Fly, Breathe, Sit, Sit, Fly, Dying, Fly]);
    }
    /// 從外面的平台走得到島上：搭橋、墊高，一路都有東西踩，方塊也夠
    #[test]
    fn bridges_to_the_island() {
        let (_near, chunks, _) = isle(0);
        for y in 48..53 { for x in 98..=102 { for z in -2..=2 { chunks.set_block_state(BlockPos::new(x, y, z), if y == 48 { Obsidian } else { Air }.into()); } } }
        let mut me = BlockPos::new(100, 49, 0);
        let (mut used, mut legs) = (0, 0);
        while flat(me.center_bottom(), Vec3::ZERO) > ISLE {
            let far = flat(me.center_bottom(), Vec3::ZERO);
            let path = route(&chunks, me, BlockPos::new(0, me.y, 0), |p| flat(p.center_bottom(), Vec3::ZERO) <= leg(far), 120 - used).expect("找不到路");
            used += path.iter().filter(|s| s.put.is_some() || s.up).count();
            let mut now = HashMap::new();
            let (to, done) = trek::tests::act_out(|p| chunks.get_block_state(p), &mut now, me, &path);
            for (p, s) in now { chunks.set_block_state(p, s); }
            assert!(done || to != me, "走不動");
            (me, legs) = (to, legs + 1);
            assert!(legs < 12);
        }
        println!("從平台到島上走 {legs} 段，用 {used} 塊方塊");
        assert!(used <= NEED.1, "{used}");
    }
    /// 不走到虛空旁邊外面：島的邊緣都是站得住的格子
    #[test]
    fn never_walks_into_the_void() {
        let (_near, chunks, _) = isle(1);
        let at = |p| chunks.get_block_state(p);
        let me = BlockPos::new(60, (50..80).find(|&y| ground(at, BlockPos::new(60, y, 0))).unwrap(), 0);
        for (p, _) in walk(&chunks, me, 40) { assert!(at(p.down(1)).is_some_and(|s| !s.is_collision_shape_empty()), "{p:?} 底下是空的"); }
    }
}
