//! 跟玩家聊天：什麼時候講、跟誰講、記得聊到哪。要回什麼句子在 gab.rs。
//! 認識的玩家寫在 runs/friends.txt，遇到會叫名字打招呼，還會看著他蹲蹲
use crate::{act::{self, Try}, gab::{self, Ask, Said, greets, has}, go::{self, Move}, mood, see::{self, Fence}};
use azalea::{BlockPos, Vec3, block::BlockState, ecs::query::Without, entity::{LocalEntity, LookDirection, Pose}, player::GameProfileComponent, prelude::*, registry::builtin::{BlockKind, EntityKind}};
use std::sync::{Mutex, atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed}};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 一個聊過的人：上次什麼時候、聊了幾句、在等什麼回答
struct Pal { who: String, last: Instant, turns: usize, ask: Option<Ask> }
static PALS: Mutex<Vec<Pal>> = Mutex::new(vec![]);
/// 這麼久沒說話就算聊完了
const OVER: Duration = Duration::from_secs(90);
/// 連續聊這麼多句就先去忙，隔 REST 再聊。對方也是 bot 的話才不會聊不完
const MANY: usize = 20;
const REST: Duration = Duration::from_secs(180);
/// 幾秒內不連回兩句；同一分鐘最多回這麼多句，免得洗版
const TALK: (Duration, usize) = (Duration::from_secs(3), 8);
fn may_talk(ago: &[Duration]) -> bool { ago.iter().all(|&a| a >= TALK.0) && ago.iter().filter(|a| a.as_secs() < 60).count() < TALK.1 }
/// 最近講話的時間，回話和主動開口一起算
static TIMES: Mutex<Vec<Instant>> = Mutex::new(vec![]);
fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

/// 講過的話，新的在後面。記在檔案裡，重連也記得。
/// 真的發生過：每次重連都從第一句講起，「這句我聽不太懂」就講了 5 次
const TOLD: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/told.txt");
const KEEP: usize = 300;
static USED: Mutex<Option<Vec<String>>> = Mutex::new(None);
/// 一句話拆成一段一段記。「回答。再問」的前半和後半分開算，才不會只換後半就當成新的
fn parts(l: &str) -> impl Iterator<Item = String> { l.split('。').map(mood::plain).collect::<Vec<_>>().into_iter() }
pub fn note_used(used: &mut Vec<String>, l: &str) { for p in parts(l) { used.retain(|u| *u != p); used.push(p); } if used.len() > KEEP { used.drain(..used.len() - KEEP); } }
/// 同一件事有很多種說法，挑沒講過的；都講過就挑最久以前講的。從第 n 種開始找
pub fn fresh(used: &[String], n: usize, say: impl Fn(usize) -> Option<Said>) -> Option<Said> {
    (n..n + 120).map_while(say).min_by_key(|(l, _)| parts(l).filter_map(|p| used.iter().rposition(|u| *u == p)).max().map_or(0, |i| i + 1))
}
/// 挑一句沒講過的，講完記起來
fn choose(n: usize, say: impl Fn(usize) -> Option<Said>) -> Option<Said> {
    let mut used = USED.lock().unwrap();
    let used = used.get_or_insert_with(|| std::fs::read_to_string(TOLD).unwrap_or_default().lines().map(String::from).collect());
    let said = fresh(used, n, say)?;
    note_used(used, &said.0);
    if let Err(e) = crate::trial::save(TOLD, used.join("\n")) { println!("        講過的話記不下來：{e}"); }
    Some(said)
}

/// 認識的玩家，一行一個：帳號、空一格、要叫他什麼。沒寫就叫帳號。放在 runs/，名字才不會公開
const FRIENDS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/friends.txt");
fn listed(all: &str, who: &str) -> Option<String> {
    all.lines().find_map(|l| { let (name, nick) = l.trim().split_once(char::is_whitespace).unwrap_or((l.trim(), "")); (!who.is_empty() && name == who).then(|| if nick.trim().is_empty() { name } else { nick.trim() }.to_string()) })
}
/// 認識這個玩家的話，要叫他什麼。帳號要完全一樣
pub fn friend(who: &str) -> Option<String> { listed(&std::fs::read_to_string(FRIENDS).ok()?, who) }
/// 認識的人不一定馬上回，等他久一點
const WAIT: Duration = Duration::from_secs(300);
/// 遇到認識的人主動開口，最多這幾次，每次要離上次幾秒。他不理就越隔越久，講完就不吵他了
const OPEN: [u64; 4] = [0, WAIT.as_secs(), 900, 1800];
/// 幾秒沒看到，下次遇到才重新打招呼
const AWAY: u64 = 1800;
/// 幾秒沒看到，下次遇到就再蹲一輪。比打招呼短，蹲蹲不會洗版
const GONE: u64 = 60;
/// 這麼近才算遇到：水平幾格、上下幾格。不然在地底也會跟地面上的人打招呼
const MEET: (f64, f64) = (20., 6.);
/// 遇到過的認識的人：上次看到、上次開口（1970 年起的秒數）、這次遇到以後開口過幾次、蹲過了沒
#[derive(Clone, Debug, PartialEq)]
struct Met { who: String, seen: u64, said: u64, times: usize, bowed: bool }
const MET: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/met.txt");
static BOOK: Mutex<()> = Mutex::new(());
fn read(all: &str) -> Vec<Met> {
    all.lines().filter_map(|l| { let v: Vec<&str> = l.split(' ').collect(); let [who, seen, said, times, bowed] = v[..] else { return None }; Some(Met { who: who.into(), seen: seen.parse().ok()?, said: said.parse().ok()?, times: times.parse().ok()?, bowed: bowed == "1" }) }).collect()
}
fn write(all: &[Met]) -> String { all.iter().map(|m| format!("{} {} {} {} {}\n", m.who, m.seen, m.said, m.times, m.bowed as u8)).collect() }
impl Met {
    /// 又看到他了。一分鐘沒看到就再蹲一輪，太久沒看到才重新打招呼
    fn again(old: Option<Met>, who: &str, now: u64) -> Met {
        old.filter(|m| now.saturating_sub(m.seen) < AWAY).map_or_else(|| Met { who: who.into(), seen: now, said: now, times: 0, bowed: false }, |m| Met { bowed: m.bowed && now.saturating_sub(m.seen) < GONE, seen: now, ..m })
    }
    /// 輪到蹲了嗎。問過就算蹲過了，同一次遇到只有第一次是 true
    fn bow(&mut self) -> bool { !std::mem::replace(&mut self.bowed, true) }
    /// 現在可以主動開口嗎
    fn due(&self, now: u64) -> bool { OPEN.get(self.times).is_some_and(|w| now.saturating_sub(self.said) >= *w) }
}
/// 改一個人的紀錄，HELLO 也要在裡面改。走路的和記錄重播的會同時改，所以整個鎖起來
fn book(who: &str, change: impl FnOnce(&mut Met)) -> Met {
    let _one = BOOK.lock().unwrap();
    let mut all = read(&std::fs::read_to_string(MET).unwrap_or_default());
    let old = all.iter().position(|m| m.who == who).map(|i| all.remove(i));
    let mut m = Met::again(old, who, now());
    change(&mut m);
    all.push(m.clone());
    if let Err(e) = crate::trial::save(MET, write(&all)) { println!("        遇到誰記不下來：{e}"); }
    m
}
/// 跟認識的人聊天，隔一句叫一次名字
fn call(line: String, who: &str, turns: usize) -> String { if turns % 2 == 1 || line.contains(who) { line } else { format!("{who}，{line}") } }
/// 太久沒講話的重新開始算。聊滿了的要休息久一點
fn forget(pals: &mut Vec<Pal>) { pals.retain(|p| p.last.elapsed() < if p.turns >= MANY { REST } else if friend(&p.who).is_some() { WAIT } else { OVER }); }
/// 旁邊的認識的人：帳號、要叫他什麼、站在哪裡、面向幾度
struct Near { who: String, nick: String, at: Vec3, yaw: f32 }
/// 旁邊最近的那一個
fn beside(bot: &Client) -> azalea::Result<Option<Near>> {
    let me = bot.position()?;
    for e in crate::see::near::<Without<LocalEntity>>(bot)? {
        let at = e.position()?;
        if (at.x - me.x).hypot(at.z - me.z) > MEET.0 || (at.y - me.y).abs() > MEET.1 || e.kind()? != EntityKind::Player { continue; }
        if let Ok(who) = e.query_self::<&GameProfileComponent, _>(|p| p.0.name.clone()) && let Some(nick) = friend(&who) && real(bot, &who) { return Ok(Some(Near { who, nick, at, yaw: e.query_self::<&LookDirection, _>(|l| l.y_rot())? })); }
    }
    Ok(None)
}
/// 沒在打怪，也沒有快死
fn calm(bot: &Client) -> bool { mood::scene(bot).is_ok_and(|s| s.hp > 10. && s.foe.is_none_or(|d| d > 8)) }
/// 遇到認識的人就主動找他聊。打怪、快死、正在跟人聊的時候先等
pub fn meet(bot: &Client, doing: &str) {
    if !crate::playing() { return; }
    let Ok(Some(Near { who, nick, .. })) = beside(bot) else { return };
    let met = book(&who, |m| if !m.bowed { HELLO.store(true, Relaxed); });
    if !met.due(now()) || !calm(bot) { return; }
    let Ok(s) = mood::scene(bot) else { return };
    let mut pals = PALS.lock().unwrap();
    forget(&mut pals);
    let mut times = TIMES.lock().unwrap();
    if !pals.is_empty() || !may_talk(&times.iter().map(|t| t.elapsed()).collect::<Vec<_>>()) { return; }
    let left = crate::build::CHECK.lock().unwrap().map_or(0, |[right, all]| all.saturating_sub(right));
    let Some((line, ask)) = choose(now() as usize, |n| Some(gab::open(&nick, doing, &s, left, met.times == 0, n))) else { return };
    book(&who, |m| (m.said, m.times) = (now(), m.times + 1));
    pals.push(Pal { who: who.clone(), last: Instant::now(), turns: 1, ask });
    times.push(Instant::now());
    println!("        找人聊：{line}");
    mood::spoke(shown("跟玩家說", &[&who, &nick], &line));
    bot.chat(line);
}

/// 遇到了認識的人，還沒跟他蹲蹲
static HELLO: AtomicBool = AtomicBool::new(false);
/// 蹲下、站起來幾次，每個動作幾個 tick。真的發生過：站在 17 格外、每個動作 5 個 tick，朋友說看不出來有蹲下；站到面前、10 個 tick 又太慢
const BOBS: (usize, usize) = (10, 6);
/// 伺服器回報她蹲下幾次。別人看到的就是這個
static SQUATS: AtomicUsize = AtomicUsize::new(0);
/// 伺服器說她換了姿勢
pub fn posed(p: Pose) { if p == Pose::Crouching { SQUATS.fetch_add(1, Relaxed); } }
fn bobs() -> Vec<bool> { [true, false].repeat(BOBS.0) }
/// 面前是離他幾格到幾格；為了蹲蹲最多走幾步；走不到的話隔多久再試
const FRONT: (f64, f64) = (1.5, 3.6);
const WALK: usize = 60;
const RETRY: Duration = Duration::from_secs(60);
/// p 在他面前嗎：他站在 at、面向 yaw，左右差 wide 度以內。遊戲的 0 度是南，順時針增加
fn faces(at: BlockPos, yaw: f32, p: BlockPos, wide: f64) -> bool {
    let (x, z, a) = ((p.x - at.x) as f64, (p.z - at.z) as f64, (yaw as f64).to_radians());
    let far = x.hypot(z);
    far >= FRONT.0 && far <= FRONT.1 && (p.y - at.y).abs() <= 1 && (z * a.cos() - x * a.sin()) / far >= wide.to_radians().cos()
}
/// 走到他面前的路，他看得到她才算。先找正面，沒有地方站才找旁邊一點。已經在面前就是空的。不挖東西，也不從他身上走過去
fn approach(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, fence: &Fence, doors: &[Vec<BlockPos>], me: BlockPos, pal: Vec3, yaw: f32) -> Option<Vec<Move>> {
    let cell = see::block_at(pal);
    let map = |p: BlockPos| if p == cell || p == cell.up(1) { Some(BlockKind::Cactus.into()) } else { at(p) };
    [45., 80.].iter().find_map(|&wide| {
        let good = |p: BlockPos| faces(cell, yaw, p, wide) && crate::magic::clear(at, p.center_bottom().up(HEAD), pal.up(HEAD));
        if good(me) { return Some(vec![]); }
        doors.iter().find_map(|d| go::tour(map, fence, d, me, cell, good)).filter(|p| p.len() <= WALK)
    })
}
/// 走到認識的人面前，看著他蹲下、站起來十次。
/// 真的發生過：站在 17 格外蹲，他說沒看到。放方塊放到一半不能走開，所以只在做完一件事、下一件還沒開始的時候叫；被打到就停
pub async fn bob(bot: &Client, fence: &Fence) -> Try {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    if !HELLO.load(Relaxed) || LAST.lock().unwrap().is_some_and(|t| t.elapsed() < RETRY) { return Ok(()); }
    let Some(Near { who, .. }) = beside(bot)? else { return Ok(()) };
    if !calm(bot) || !act::menace(bot, act::WARY)?.is_empty() { return Ok(()); }
    *LAST.lock().unwrap() = Some(Instant::now());
    let mut there = false;
    for _ in 0..4 {
        let Some(pal) = beside(bot)? else { break };
        let (me, doors) = (see::block_at(bot.position()?), go::ways()); // 要在拿地圖之前，不然會互等鎖死
        let path = { let world = bot.world()?; let world = world.read(); approach(|p| world.get_block_state(p), fence, &doors, me, pal.at, pal.yaw) };
        let Some(path) = path else { println!("        走不到朋友面前，等一下再試"); break };
        if path.is_empty() { there = true; break; }
        println!("        走到朋友面前，{} 步", path.len());
        if let Err(e) = go::tread(bot, &path, false).await { println!("        {e}"); break; }
        act::halt(bot, see::block_at(bot.position()?)).await?;
    }
    if !there || !bot.physics()?.on_ground() || !calm(bot) { return Ok(()); }
    // 先記成蹲過了再開始。真的發生過：蹲到一半，meet 又看到還沒蹲過，就連續蹲了兩輪
    if !bow(&who) { return Ok(()); }
    SQUATS.store(0, Relaxed);
    let mut times = 0;
    bot.walk(azalea::WalkDirection::None);
    bot.set_jumping(false);
    let hp = bot.health()?;
    let did = async {
        for down in bobs() {
            if let Some(pal) = beside(bot)? { let d = azalea::bot::direction_looking_at(bot.eye_position()?, pal.at.up(HEAD)); bot.set_direction(d.y_rot(), d.x_rot()); }
            bot.set_crouching(down);
            times += down as usize;
            bot.wait_ticks(BOBS.1).await;
            if bot.health()? < hp { break; }
        }
        Try::Ok(())
    }.await;
    bot.set_crouching(false);
    println!("        在朋友面前蹲了 {times} 次，伺服器看到 {} 次", SQUATS.load(Relaxed));
    bot.wait_ticks(3).await; // 站直了眼睛才回到原來的高度，放方塊才會準
    did
}
/// 輪到她蹲了嗎。記成蹲過了，同一次遇到只會有一次是 true
fn bow(who: &str) -> bool { let mut first = false; book(who, |m| { first = m.bow(); HELLO.store(false, Relaxed); }); first }
/// 眼睛離腳多高
const HEAD: f64 = 1.62;

/// 正在跟人聊天，OS 先不要插嘴
pub fn busy() -> bool { PALS.lock().unwrap().iter().any(|p| p.turns > 0 && p.last.elapsed() < Duration::from_secs(25)) }
/// 這句是不是在跟她說：叫到她、正在跟她聊、只有兩個人在線上，或是打招呼。別人在互相聊天就不插嘴
pub fn mine(t: &str, me: &str, talking: bool, alone: bool) -> bool { talking || alone || greets(t) || has(t, &["bot", "機器人"]) || !me.is_empty() && t.contains(&me.to_lowercase()) }

/// 聽不懂的句子記在這裡，之後好加新的回答。只記句子，不記是誰說的
const UNHEARD: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/unheard.txt");
fn note(text: &str) {
    if std::fs::metadata(UNHEARD).is_ok_and(|m| m.len() > 200_000) { return; }
    let line = format!("{}\n", text.replace(['\n', '\r'], " "));
    if crate::trial::on() { return; }
    if let Err(e) = std::fs::OpenOptions::new().append(true).create(true).open(UNHEARD).and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes())) { println!("        聽不懂的句子記不下來：{e}"); }
}

/// 線上真的有這個玩家嗎。伺服器的公告有時候長得像有人在講話
pub fn real(bot: &Client, who: &str) -> bool { bot.tab_list().is_ok_and(|l| l.values().any(|p| p.profile.name == who)) }
/// 回了什麼，給畫面和重播看的。重播會公開，所以對方的名字換掉，回話裡面的也要
fn shown(how: &str, names: &[&str], line: &str) -> String { format!("{how}：{}", names.iter().fold(line.to_string(), |l, n| l.replace(n, "玩家"))) }
/// 聊天室有人講話。伺服器的公告和自己講的不理；悄悄話就用悄悄話回
pub fn hear(bot: &Client, who: &str, text: &str, doing: &str, whisper: bool) {
    let me = bot.query_self::<&azalea::player::GameProfileComponent, _>(|p| p.name.clone()).unwrap_or_default();
    let Ok(list) = bot.tab_list() else { return };
    if !crate::playing() || who == me || text.starts_with("OS：") || !real(bot, who) { return; }
    println!("        {who} 說：{text}");
    let mut pals = PALS.lock().unwrap();
    forget(&mut pals);
    let old = pals.iter().position(|p| p.who == who);
    if old.is_some_and(|i| pals[i].turns >= MANY) { return; }
    if !whisper && !mine(&text.to_lowercase(), &me, old.is_some(), list.len() <= 2) { return; }
    let mut times = TIMES.lock().unwrap();
    if !may_talk(&times.iter().map(|t| t.elapsed()).collect::<Vec<_>>()) { return; }
    let Ok(s) = mood::scene(bot) else { return };
    let i = old.unwrap_or_else(|| { pals.push(Pal { who: who.into(), last: Instant::now(), turns: 0, ask: None }); pals.len() - 1 });
    let pal = &mut pals[i];
    let nick = friend(who).unwrap_or_else(|| who.into());
    let (line, ask) = if pal.turns + 1 >= MANY { ("我先去忙囉，等等再聊～".to_string(), None) }
        else if s.foe.is_some_and(|d| d <= 6) { ("等一下，我在打怪！".to_string(), pal.ask) }
        else { choose(now() as usize, |n| gab::reply(text, &nick, &s, doing, mood::feeling(bot), pal.ask, n)).or_else(|| { note(text); choose(now() as usize, |n| Some(gab::lost(n))) }).unwrap_or_default() };
    let line = if friend(who).is_some() { call(line, &nick, pal.turns) } else { line };
    (pal.last, pal.turns, pal.ask) = (Instant::now(), pal.turns + 1, ask);
    times.retain(|t| t.elapsed().as_secs() < 60);
    times.push(Instant::now());
    println!("        回話：{line}");
    if whisper { bot.chat(format!("/msg {who} {line}")); return; } // 悄悄話不寫進重播
    mood::spoke(shown("回玩家", &[who, &nick], &line));
    bot.chat(line);
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 遇到認識的人：只認名單上的帳號；他不理就越隔越久，四次以後不再吵他；重連也記得
    #[test]
    fn greets_friends_by_name() {
        let all = "Aa 阿明\r\n\n Bb \nCc  小 華 ";
        assert_eq!(["Aa", "Bb", "Cc"].map(|w| listed(all, w).unwrap()), ["阿明", "Bb", "小 華"]);
        assert!(["", "A", "aa", "阿明", "Aab"].iter().all(|w| listed(all, w).is_none()) && listed("", "Aa").is_none());
        let s = shown("跟玩家說", &["Aa", "阿明"], "嗨 阿明！");
        assert!(s.contains("玩家") && !s.contains("阿明"), "重播會公開：{s}");
        let m = Met::again(None, "Aa", 1000);
        assert!(m.due(1000) && !m.bowed);
        let m = Met { said: 1000, times: 1, bowed: true, ..m };
        assert_eq!(read(&write(&[m.clone()])), [m.clone()], "重連以後讀回來一樣");
        assert!(!m.due(1299) && m.due(1300) && !Met { times: 2, ..m.clone() }.due(1300) && Met { times: 3, ..m.clone() }.due(2800) && !Met { times: 4, ..m.clone() }.due(99999));
        assert_eq!(Met::again(Some(m.clone()), "Aa", 1059), Met { seen: 1059, ..m.clone() }, "剛剛才看到，不重新打招呼，也不再蹲一次");
        assert_eq!(Met::again(Some(m.clone()), "Aa", 1060), Met { seen: 1060, bowed: false, ..m.clone() }, "一分鐘沒看到就再蹲一輪，可是不重新打招呼");
        assert_eq!(Met::again(Some(m.clone()), "Aa", 2799), Met { seen: 2799, bowed: false, ..m.clone() });
        assert_eq!(Met::again(Some(m), "Aa", 2800), Met::again(None, "Aa", 2800), "三十分鐘沒看到就重新算");
        // 蹲的時候 meet 每 2 秒還會再看一次，不能又叫她蹲
        let mut m = Met::again(None, "Aa", 1000);
        let times = (0..30).filter(|i| { m = Met::again(Some(m.clone()), "Aa", 1000 + i * 2); m.bow() }).count();
        assert_eq!((times, Met::again(Some(m.clone()), "Aa", m.seen + 59).bow(), Met::again(Some(m.clone()), "Aa", m.seen + 60).bow()), (1, false, true), "一次遇到只蹲一輪，離開一分鐘再遇到才再蹲");
        assert!(read("壞掉的\nAa 1 2\nAa x 2 3 1").is_empty());
        assert!(OPEN[1] >= WAIT.as_secs() && OVER < WAIT, "還在等他回答的時候不再開口");
        assert_eq!((call("嘿嘿，謝謝".into(), "阿明", 2), call("嘿嘿，謝謝".into(), "阿明", 3), call("嗨 阿明！".into(), "阿明", 2)), ("阿明，嘿嘿，謝謝".into(), "嘿嘿，謝謝".into(), "嗨 阿明！".into()));
    }
    /// 蹲下、起立剛好十次，最後是站著的，六秒左右做完，每次至少蹲 0.3 秒才看得出來
    #[test]
    fn bobs_ten_times() {
        let all = bobs();
        assert!(all.iter().filter(|d| **d).count() == 10 && all.windows(2).all(|w| w[0] != w[1]) && all.last() == Some(&false));
        assert!((100..=140).contains(&(all.len() * BOBS.1)) && BOBS.1 >= 6);
    }
    /// 走到他面前：他面向哪邊就繞到哪邊，不從他身上走過去，隔著牆就走到看得到的那一邊，被圍起來就不去
    #[test]
    fn walks_to_the_front() {
        let at = |x, y, z| BlockPos::new(x, y, z);
        assert!(faces(at(0, 0, 0), 0., at(0, 0, 2), 45.) && faces(at(0, 0, 0), 90., at(-2, 0, 0), 45.) && faces(at(0, 0, 0), 180., at(0, 0, -3), 45.) && faces(at(0, 0, 0), -90., at(3, 0, 1), 45.));
        assert!(!faces(at(0, 0, 0), 0., at(0, 0, -2), 80.) && !faces(at(0, 0, 0), 0., at(0, 0, 1), 45.) && !faces(at(0, 0, 0), 0., at(0, 0, 5), 45.) && !faces(at(0, 0, 0), 0., at(2, 0, 0), 45.));
        let (me, pal) = (at(0, 0, 0), at(12, 0, 0));
        let walk = |yaw: f32, wall: &dyn Fn(BlockPos) -> bool| {
            let land = |p: BlockPos| Some(if p.y < 0 || wall(p) { BlockKind::Stone } else { BlockKind::Air }.into());
            let path = approach(land, &Fence::default(), &[vec![]], me, pal.center_bottom(), yaw)?;
            assert!(path.iter().all(|m| m.dig.is_empty() && m.to != pal), "不挖東西，也不走過他身上");
            Some(path.last().map_or(me, |m| m.to))
        };
        let open = |_: BlockPos| false;
        for (yaw, side) in [(90., (-1, 0)), (-90., (1, 0)), (0., (0, 1)), (180., (0, -1)), (450., (-1, 0))] {
            let to = walk(yaw, &open).unwrap();
            assert!(faces(pal, yaw, to, 45.) && (to.x - pal.x) * side.0 + (to.z - pal.z) * side.1 >= 1, "面向 {yaw} 度，走到 {to:?}");
        }
        // 他正前方是一道牆：改站在牆的這一邊，旁邊一點的地方
        let to = walk(-90., &|p: BlockPos| p.x == 13 && p.y < 3 && p.z.abs() <= 40);
        assert!(to.is_none_or(|p| p.x <= 12), "{to:?}");
        assert!(walk(90., &|p: BlockPos| (p.x - 12).abs().max(p.z.abs()) == 5 && p.y < 5).is_none(), "被牆圍起來，進不去");
        let land = |p: BlockPos| Some(if p.y < 0 { BlockKind::Stone } else { BlockKind::Air }.into());
        assert!(approach(land, &Fence::default(), &[vec![]], at(10, 0, 0), pal.center_bottom(), 90.).unwrap().is_empty(), "已經在他面前就不用走");
    }
    /// 不會洗版，不會跟另一個 bot 聊不完
    #[test]
    fn does_not_flood_the_chat() {
        let ago = |s| Duration::from_secs(s);
        assert!(may_talk(&[]) && may_talk(&[ago(4)]) && !may_talk(&[ago(2)]) && !may_talk(&[ago(10); 8]) && may_talk(&[ago(61); 9]));
        let mut used = vec![];
        for i in 0..KEEP * 2 { note_used(&mut used, &format!("句子{}", char::from_u32(0x4e00 + i as u32).unwrap())); }
        assert_eq!(used.len(), KEEP);
    }
}
