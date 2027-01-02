//! 把 bot 的 OS 寫進遊戲聊天室：做每個動作時在想什麼，和當下的心情。
//! 每句都短，花樣多，最近講過的不重講。句子在 words.rs，跟玩家聊天在 talk.rs
use crate::words;
use azalea::prelude::*;
use std::sync::{Mutex, atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed}};
use std::time::{Duration, Instant};

/// 兩句話至少隔這麼久
const GAP: Duration = Duration::from_secs(90);
static LAST: Mutex<Option<(Instant, Mood)>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mood { Start, Scared, Hurt, Won, Magic, Hungry, Made, Lost, Home, Robbed, Gone, Broken, Short, Rebuilt, Taller, Changed, Solid, Trapped, Poor }
impl Mood {
    fn lines(self) -> &'static [&'static str] {
        match self {
            Mood::Start => &["又要出門工作了…好想待在家", "今天應該不會死吧，應該", "深呼吸，出發", "鞋帶綁好，出門", "今天要做一件厲害的事", "先數一數東西帶齊了沒"],
            Mood::Scared => &["【大喊】那隻有名字的不要過來啊啊啊！！！", "先跑再說，面子不重要", "為什麼每次都追我", "心臟要跳出來了", "借過借過，有急事", "你有名字了不起喔！"],
            Mood::Hurt => &["好痛，心情很差", "血剩好少，我想回家", "再打我就要哭了", "護甲是紙做的嗎", "誰來幫我包紮", "這下要休息好久"],
            Mood::Won => &["打贏了，心情好一點", "哼，知道怕了吧", "原來我也滿強的嘛", "下一個！", "剛剛那招幫我取個名字", "收工，擦擦劍"],
            Mood::Magic => &["火球伺候，別靠近我", "離我遠一點，我會放火喔", "魔杖，靠你了", "燒起來囉，閃開"],
            Mood::Hungry => &["肚子好餓，什麼都不想做", "沒東西吃，心情好不起來", "肚子在打鼓", "看到雞腿會流口水"],
            Mood::Made => &["新裝備！今天心情不錯", "做好了，誇我一下", "亮晶晶的，捨不得用", "又進步一點點了", "拿起來剛剛好"],
            Mood::Lost => &["怎麼又走回來了…好煩", "我是不是在繞圈圈", "這棵樹怎麼又是你", "導航壞了嗎"],
            Mood::Home => &["回到家了，還是家裡舒服", "整理一下箱子，心情平靜", "脫鞋子，開箱子", "家裡的味道", "我回來了～沒有人回我", "東西放好，喝口水"],
            Mood::Gone => &["【大喊】我的房子呢？！！整間不見了！！！我要蓋回來！！！", "【大喊】我家怎麼變成空地了啊啊啊！！！"],
            Mood::Broken => &["我家牆壁怎麼破了，誰弄的啦", "房子有洞，好冷，先補起來", "牆壁破了，風一直灌進來"],
            Mood::Short => &["想修房子，可是石頭不夠…再去挖一點", "材料又不夠了，家好會吃石頭"],
            Mood::Poor => &["金幣不夠買地…去挖花崗岩來賣好了", "想買地，錢包空空的，先去賺錢", "地好貴，石頭好便宜"],
            Mood::Rebuilt => &["房子修好了，又有家了", "蓋好了，這次不要再弄壞喔", "補好了，比原本還漂亮"],
            Mood::Taller => &["【大喊】我家怎麼突然變這麼高？！！誰幫我加蓋的！！！", "【大喊】等等！！我的房子長高了？！我走錯家了嗎！！"],
            Mood::Changed => &["牆壁怎麼換材料了，這還是我家嗎", "外表變得不一樣了，誰裝潢的"],
            Mood::Solid => &["誰在我家放基岩…敲了半天一點痕跡都沒有，這個我真的拆不掉", "這塊硬到鎬都快斷了，好吧，就當作是裝潢"],
            Mood::Trapped => &["【大喊】我被關在家裡了！！！誰來開門啊！！！", "【大喊】四面都是牆！！！放我出去！！！"],
            Mood::Robbed => &["誰動了我的箱子？不開心", "我的東西怎麼不一樣了…難過", "箱子裡少了東西，是誰…"],
        }
    }
    /// 房子的事一定要講
    fn urgent(self) -> bool { matches!(self, Mood::Gone | Mood::Broken | Mood::Short | Mood::Rebuilt | Mood::Taller | Mood::Changed | Mood::Solid | Mood::Trapped) }
    /// 比較急的心情可以早一點講
    fn wait(self) -> Duration { if self.urgent() { PACE } else if matches!(self, Mood::Robbed | Mood::Hurt) { GAP / 3 } else { GAP } }
}
/// 該不該講：同一種心情不連講，太近也不講
fn due(last: Option<(Duration, Mood)>, mood: Mood) -> bool { last.is_none_or(|(ago, was)| ago >= mood.wait() && (was != mood || mood.urgent() || ago >= GAP * 3)) }

/// 房子出事時，兩句至少隔這麼久
const PACE: Duration = Duration::from_secs(5);
/// 平常的 OS 隔這麼久才講一句，才不會洗版
const CALM: Duration = Duration::from_secs(12);
/// 最近幾句講過的不重講
const FRESH: usize = 600;
/// 現在在想什麼，給即時畫面看
pub static MIND: Mutex<String> = Mutex::new(String::new());
static SAID: Mutex<Option<(Instant, String)>> = Mutex::new(None);

/// 現在的心情：先看身體，再看剛才發生的事，最後看天色
fn feel(hp: f32, food: u32, night: bool, last: Option<Mood>) -> &'static [&'static str] {
    if hp <= 6. { return &["快嚇哭了", "腿軟"]; }
    if hp <= 10. { return &["很差，全身都痛", "想回家躺著"]; }
    if food <= 6 { return &["餓到不想講話", "餓到沒力"]; }
    match last {
        Some(Mood::Won) => &["得意", "走路有風", "超有自信"],
        Some(Mood::Made) => &["開心", "心花開"],
        Some(Mood::Home) => &["放鬆", "很安心", "懶洋洋"],
        Some(Mood::Scared) => &["還在發抖", "驚魂未定"],
        Some(Mood::Lost) => &["煩躁", "懷疑自己"],
        Some(Mood::Robbed) => &["難過", "想查監視器"],
        Some(Mood::Gone) => &["崩潰"],
        Some(Mood::Broken) => &["生氣"],
        Some(Mood::Short) => &["無奈"],
        Some(Mood::Poor) => &["想賺大錢"],
        Some(Mood::Rebuilt) => &["安心", "滿足"],
        Some(Mood::Taller) => &["嚇一跳"],
        Some(Mood::Solid) => &["無言"],
        Some(Mood::Trapped) => &["驚慌"],
        Some(Mood::Changed) => &["困惑"],
        Some(Mood::Hurt) => &["有點委屈", "想抱抱"],
        Some(Mood::Magic) => &["緊張又興奮", "熱血"],
        Some(Mood::Hungry) => &["低落", "想吃大餐"],
        _ if night => &["有點怕黑", "想睡覺", "安靜", "小心翼翼"],
        _ if food <= 12 => &["普通，有點餓", "想吃點心"],
        _ => &["還不錯", "輕鬆", "平靜", "想唱歌", "專心", "有點無聊", "充滿幹勁", "好奇"],
    }
}
/// 剛才的事影響心情多久
const LINGER: Duration = Duration::from_secs(120);
/// 現在的心情怎麼說。同一種心情兩分鐘換一種說法
pub fn feeling(bot: &Client) -> &'static str {
    let last = LAST.lock().unwrap().filter(|l| l.0.elapsed() < LINGER).map(|l| l.1);
    let (Ok(hp), Ok(hunger)) = (bot.health(), bot.hunger()) else { return "說不上來" };
    let all = feel(hp, hunger.food, (13000..23000).contains(&crate::clock()), last);
    all[crate::TICKS.load(Relaxed) as usize / 2400 % all.len()]
}

/// 想事情的時候看得到的狀況
#[derive(Clone, Default)]
pub struct Scene {
    pub hp: f32, pub food: u32, pub y: i32, /** 最近的怪物幾格 */ pub foe: Option<i32>, pub beast: &'static str, /** 有名字的精英怪 */ pub boss: bool,
    pub wood: i32, pub stone: i32, pub coal: i32, pub iron: i32, pub gem: i32, pub eat: i32, pub torch: i32,
    /** 穿了幾件 */ pub gear: usize, pub level: i32, pub night: bool, pub wet: bool, pub hell: bool, pub biome: String, /** 這場玩了幾分鐘 */ pub minutes: u32, /** 正在做的事還差幾個 */ pub left: i32,
}
/// 正在下雨，看伺服器的通知
pub static RAIN: AtomicBool = AtomicBool::new(false);
pub fn scene(bot: &Client) -> azalea::Result<Scene> {
    let bag = crate::bag(bot)?;
    let n = |all: &[&str]| bag.iter().filter(|(k, _)| all.iter().any(|w| *k == w || w.starts_with('_') && k.ends_with(w))).map(|b| b.1).sum();
    let me = bot.position()?;
    let foe = crate::see::foes(bot)?.into_iter().filter_map(|(e, _)| Some((e.position().ok()?.distance_to(me) as i32, e))).filter(|f| f.0 <= 16).min_by_key(|f| f.0);
    let biome = { let world = bot.world()?; let world = world.read(); world.get_biome(crate::see::block_at(me)).map_or(String::new(), |b| format!("{b:?}").to_lowercase()) };
    let menu = bot.menu()?;
    Ok(Scene {
        hp: bot.health()?, food: bot.hunger()?.food, y: me.y as i32,
        beast: foe.as_ref().and_then(|f| f.1.kind().ok()).map_or("", |k| words::beast(k.to_str().trim_start_matches("minecraft:"))), boss: foe.as_ref().is_some_and(|f| crate::see::named(&f.1)), foe: foe.map(|f| f.0),
        wood: n(&["_log"]), stone: n(&["cobblestone"]), coal: n(&["coal", "charcoal"]), iron: n(&["iron_ingot", "raw_iron"]), gem: n(&["diamond"]), eat: n(&["bread", "_beef", "_porkchop", "_mutton", "_chicken"]), torch: n(&["torch"]),
        gear: azalea::inventory::Player::ARMOR_SLOTS.into_iter().filter(|&i| menu.slot(i).is_some_and(|s| s.is_present())).count(), level: bot.experience()?.level as i32,
        night: (13000..23000).contains(&crate::clock()), wet: RAIN.load(Relaxed) && !crate::hell::inside(bot)?, hell: crate::hell::inside(bot)?, biome, minutes: crate::TICKS.load(Relaxed) as u32 / 1200, left: 0,
    })
}
/// 激動到會喊出來的時候：怪物貼上來、快死了、一下子掉很多血。before 是上次想事情時的血
fn shout(s: &Scene, before: f32, n: usize) -> Option<String> {
    let of = |all: &[&str]| Some(all[n % all.len()].to_string());
    if before - s.hp >= 5. { return of(&["好痛啊啊啊啊！！！", "誰打我！！！痛死了！！！", "哇啊啊啊你給我記住！！！"]); }
    if s.hp <= 6. { return of(&["救命啊啊啊！！！我快死了！！！", "不要！！我還不想死！！！"]); }
    if s.foe.is_some_and(|d| d <= 3) { return of(&["走開！！！不要過來！！！", "啊啊啊啊牠在我旁邊！！！", "來啊！！！怕你喔！！！"]); }
    None
}

/// 同一句換了數字也算講過
pub fn plain(l: &str) -> String { l.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect::<String>().replace("##", "#").replace("##", "#") }
/// 想到什麼。doing 是「為什麼：做什麼」，n 用來換話題，used 是最近講過的，event 是剛才發生的事
fn thought(doing: &str, s: &Scene, n: usize, used: &[String], event: Option<Mood>) -> String {
    let (why, what) = doing.split_once('：').unwrap_or((doing, ""));
    let all = |l: &[&str]| l.iter().map(|l| l.to_string()).collect::<Vec<_>>();
    let (see, why, act, aside) = (words::notice(s), words::reason(why, s), words::action(what), all(&words::ASIDE));
    let past = || event.map_or(vec![], |m| all(words::recall(m)));
    // 有怪物或快死了就先講那個，不聊別的
    let tense = s.foe.is_some() || s.hp <= 10.;
    let topics = match n % 7 { 0 | 4 => [see, why, act, aside], _ if tense => [see, why, act, aside], 1 | 5 => [why, act, see, aside], 2 => [act, see, why, aside], 3 => [past(), aside, see, why], _ => [words::tired(s.minutes), aside, why, see] };
    let all: Vec<String> = topics.into_iter().flat_map(|t| { let k = n / 7 % t.len().max(1); t[k..].iter().chain(&t[..k]).cloned().collect::<Vec<_>>() }).collect();
    // 沒講過的先講，都講過就挑最久以前講的
    all.iter().min_by_key(|l| { let l = plain(l); used.iter().rposition(|u| *u == l).map_or(0, |i| i + 1) }).cloned().unwrap_or_default()
}
fn remember(used: &mut Vec<String>, line: &str) { let l = plain(line); used.retain(|u| *u != l); used.push(l); if used.len() > FRESH { used.remove(0); } }
/// 正在講的小故事：第幾個、講到第幾句、中間有沒有被打斷
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tale { which: usize, at: usize, cut: bool }
/// 小故事的下一句。沒事的時候隔幾句開始一個，開始了就一直講到完；有怪物先停。told 是這場講過幾個
fn tale(now: &mut Option<Tale>, told: &mut usize, s: &Scene, n: usize) -> Option<String> {
    if s.foe.is_some() || s.hp <= 10. || s.food <= 6 { if let Some(t) = now { t.cut = true; } return None; }
    if now.is_none() && n % 9 == 8 && *told < words::TALES.len() { *now = Some(Tale { which: 0, at: 0, cut: false }); }
    let t = now.as_mut()?;
    if t.at == 0 { t.which = (START.load(Relaxed) + *told) % words::TALES.len(); }
    let all = words::TALES[t.which];
    let line = if t.cut && t.at > 0 { format!("{}{}", words::AGAIN[n % words::AGAIN.len()], all[t.at]) } else { all[t.at].to_string() };
    (t.at, t.cut) = (t.at + 1, false);
    if t.at >= all.len() { *now = None; *told += 1; }
    Some(line)
}
/// 每場從不同的地方開始講，不然一上線都是同樣那幾句
static START: AtomicUsize = AtomicUsize::new(0);
fn with_mood(line: String, mood: &str) -> String { format!("{line}（{mood}）") }

/// 花很久的事講給 OS 聽：在做什麼、還差幾個。過了 STALE 就當成做完了
static TOPIC: Mutex<Option<(Instant, &'static str, i32)>> = Mutex::new(None);
const STALE: Duration = Duration::from_secs(90);
pub fn topic(what: &'static str, left: usize) { *TOPIC.lock().unwrap() = Some((Instant::now(), what, left as i32)); }
/// 現在在做什麼，給畫面、重播和聊天看。真的發生過：蓋房子蓋了很久，畫面一直寫「站著」
pub fn current(doing: &str) -> String {
    static BASE: Mutex<Option<(Instant, String)>> = Mutex::new(None);
    let topic = *TOPIC.lock().unwrap();
    pick(&mut BASE.lock().unwrap(), doing, topic, Instant::now())
}
/// 花很久的事要比 doing 新才算，不然換了別的事還會寫著剛才那件。base 是 doing 什麼時候換成這樣的
fn pick(base: &mut Option<(Instant, String)>, doing: &str, topic: Option<(Instant, &'static str, i32)>, now: Instant) -> String {
    if base.as_ref().is_none_or(|b| b.1 != doing) { *base = Some((now, doing.into())); }
    let since = base.as_ref().map_or(now, |b| b.0);
    topic.filter(|t| t.0 >= since && now.duration_since(t.0) < STALE).map_or(doing, |t| t.1).into()
}
/// 換了動作就講出來。同一句不重講
pub fn think(bot: &Client, doing: &str) { *TOPIC.lock().unwrap() = None; muse(bot, doing, CALM); }
/// 蓋房子、挖隧道、逛地獄的時候不會換動作，每隔一陣子自己想一下。
/// 真的發生過：12 小時裡有一半以上的時間，超過一分鐘沒有講話
pub fn drift(bot: &Client, doing: &str) { muse(bot, doing, QUIET); }
const QUIET: Duration = Duration::from_secs(40);
fn muse(bot: &Client, doing: &str, gap: Duration) {
    static BEFORE: Mutex<f32> = Mutex::new(0.);
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    static TOLD: Mutex<(Option<Tale>, usize)> = Mutex::new((None, 0));
    // 正在跟人聊天就不插嘴。要在鎖 SAID 以前問，talk.rs 鎖的順序是反的
    if crate::talk::busy() { return; }
    let mut said = SAID.lock().unwrap();
    // 太快就先不想，等講得出來再想，才不會有想法沒人聽到
    if said.as_ref().is_some_and(|(t, _)| t.elapsed() < gap) { return; }
    let Some(mut s) = scene(bot).ok().filter(|s| s.hp > 0.) else { return };
    let long = TOPIC.lock().unwrap().filter(|t| t.0.elapsed() < STALE);
    let doing = long.map_or(doing, |t| t.1);
    s.left = long.map_or(0, |t| t.2);
    static USED: Mutex<Vec<String>> = Mutex::new(vec![]);
    let mut used = USED.lock().unwrap();
    let n = COUNT.fetch_add(1, Relaxed);
    if n == 0 { START.store(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as usize) / 60, Relaxed); }
    let before = std::mem::replace(&mut *BEFORE.lock().unwrap(), s.hp);
    let loud = shout(&s, before, n);
    let event = LAST.lock().unwrap().filter(|l| l.0.elapsed() < LINGER * 4).map(|l| l.1);
    // 喊過一次就先冷靜一下，不然怪物在旁邊會一直喊
    let line = match loud.filter(|_| said.as_ref().is_none_or(|(_, was)| !was.starts_with("【大喊】"))) {
        Some(l) => with_mood(format!("【大喊】{l}"), feeling(bot)),
        None => {
            let line = { let mut t = TOLD.lock().unwrap(); let (now, told) = &mut *t; tale(now, told, &s, n) }.unwrap_or_else(|| thought(doing, &s, START.load(Relaxed) + n, &used, event));
            remember(&mut used, &line);
            with_mood(line, feeling(bot))
        }
    };
    *MIND.lock().unwrap() = line.clone();
    if said.as_ref().is_some_and(|(_, was)| *was == line) { return; }
    println!("        OS：{line}");
    bot.chat(if line.starts_with('【') { line.clone() } else { format!("OS：{line}") });
    *said = Some((Instant::now(), line));
}
/// 記下剛講了什麼，OS 才不會馬上接著講
pub fn spoke(line: String) { *MIND.lock().unwrap() = line.clone(); *SAID.lock().unwrap() = Some((Instant::now(), line)); }

/// 直接講一句，例如接下來想蓋什麼
pub fn tell(bot: &Client, line: String) {
    let line = with_mood(line, feeling(bot));
    println!("        說：{line}");
    *MIND.lock().unwrap() = line.clone();
    *SAID.lock().unwrap() = Some((Instant::now(), line.clone()));
    bot.chat(format!("OS：{line}"));
}

pub fn say(bot: &Client, mood: Mood) {
    if !crate::playing() && !crate::menu::asked().is_some_and(|a| a.iter().any(|w| w == "visit")) { return; }
    let mut last = LAST.lock().unwrap();
    if !due(last.map(|(t, m)| (t.elapsed(), m)), mood) { return; }
    *last = Some((Instant::now(), mood));
    let lines = mood.lines();
    drop(last); // 下面看心情也要用
    let line = lines[crate::TICKS.load(Relaxed) as usize % lines.len()];
    let line = with_mood(line.into(), feeling(bot));
    println!("        說：{line}");
    *MIND.lock().unwrap() = line.clone();
    *SAID.lock().unwrap() = Some((Instant::now(), line.clone()));
    bot.chat(if line.starts_with('【') { line } else { format!("OS：{line}") });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn calm() -> Scene { Scene { hp: 20., food: 20, y: 16, iron: 5, ..Default::default() } }
    /// 每件事配每個動作、每種狀況都有話講，不會是指令，也不會太長
    #[test]
    fn thinks_about_every_action() {
        use mc_self_learn::{task::TASK_NAMES, world::ACTION_NAMES};
        let long = ["回家", "練等級", "射箭", "上去打怪物", "用魔法打怪物", "找材料", "跟村民交易", "去終界城找鞘翅", "地底狩獵", "回收工作台和熔爐", "抽獎", "挖石頭", "挖金子", "挖遺骸", "做黑曜石", "拆莊園", "蓋莊園", "蓋城鎮", "整理箱子", "收成大田", "進地獄看一眼", "去地獄找要塞", "去地獄找終界珍珠", "去地獄挖遠古遺骸", "去堡壘遺跡找升級模板", "找終界傳送門", "去打終界龍", "保命"];
        let moods = [Mood::Scared, Mood::Won, Mood::Hurt, Mood::Made, Mood::Robbed, Mood::Home, Mood::Lost, Mood::Hungry];
        let scenes = [calm(), Scene { y: 70, biome: "cherrygrove".into(), night: true, minutes: 130, ..calm() }, Scene { y: 70, wet: true, minutes: 50, left: 1234, ..calm() }, Scene { hell: true, ..calm() }, Scene { foe: Some(9), beast: "殭屍豬布林", ..calm() }, Scene { foe: Some(9), beast: "殭屍豬布林", boss: true, ..calm() }, Scene { food: 5, ..calm() }, Scene { hp: 8., ..calm() }];
        let mut lines = std::collections::BTreeSet::new();
        for why in TASK_NAMES.into_iter().chain(long) { assert!(!words::reason(why, &calm()).is_empty(), "{why} 沒有話講"); for what in ACTION_NAMES { for s in &scenes { for n in 0..14 {
            let line = with_mood(thought(&format!("{why}：{what}"), s, n * 5, &[], Some(moods[n % moods.len()])), "緊張又興奮");
            assert!(line.chars().count() < 32, "太長：{line}");
            assert!(!line.starts_with('/'), "{line}");
            lines.insert(plain(&line));
        } } } }
        for l in words::TALES.iter().flat_map(|t| t.iter()) { assert!(l.chars().count() < 20, "{l}"); }
        assert!(lines.len() > 150, "{}", lines.len());
        assert_eq!(thought("沒聽過的事", &calm(), 1, &[], None).is_empty(), false);
        let s = Scene { foe: Some(9), ..calm() };
        assert!(shout(&s, 20., 0).is_none() && shout(&s, 26., 0).is_some(), "一下掉 6 滴才喊");
        assert!(shout(&Scene { foe: Some(2), ..s.clone() }, 20., 0).is_some() && shout(&Scene { hp: 5., ..s }, 5., 0).is_some());
        assert_eq!(feel(5., 20, false, Some(Mood::Won))[0], "快嚇哭了", "快死了就不得意");
        assert_eq!((feel(20., 20, true, None)[0], feel(20., 20, true, Some(Mood::Won))[0]), ("有點怕黑", "得意"));
    }
    #[test]
    fn shows_the_long_job_until_something_else_starts() {
        let (t, s) = (Instant::now(), Duration::from_secs);
        let mut base = None;
        assert_eq!(pick(&mut base, "回家", None, t), "回家");
        let topic = Some((t + s(5), "蓋莊園", 484));
        assert_eq!(pick(&mut base, "回家", topic, t + s(6)), "蓋莊園");
        assert_eq!(pick(&mut base, "地底狩獵", topic, t + s(8)), "地底狩獵", "換了別的事就不寫蓋莊園");
        assert_eq!(pick(&mut base, "地底狩獵", topic, t + s(9)), "地底狩獵");
        assert_eq!(pick(&mut base, "地底狩獵", Some((t + s(10), "挖石頭", 9)), t + s(11)), "挖石頭");
        assert_eq!(pick(&mut base, "地底狩獵", Some((t + s(10), "挖石頭", 9)), t + s(10) + STALE), "地底狩獵", "太久沒更新就當成做完了");
    }
    /// 一直做同一件事，講 40 句都不重複，換了數字的同一句也算重複
    #[test]
    fn keeps_finding_new_things_to_say() {
        for (doing, s) in [("找鐵礦：往腳下挖", calm()), ("燒鐵錠：等", calm()), ("蓋莊園", Scene { y: 65, ..calm() }), ("去地獄找要塞", Scene { hell: true, ..calm() })] {
            let (mut used, mut same): (Vec<String>, i32) = (vec![], 0);
            for n in 0..40 { let l = plain(&thought(doing, &Scene { left: 500 - n as i32, iron: n as i32, ..s.clone() }, n, &used, None)); same += used.contains(&l) as i32; used.push(l); }
            assert_eq!(same, 0, "{doing}");
        }
    }
    /// 照 12 月 29 日以前 12 小時真的做過的事，講一樣多的 1,433 句：以前只有 186 種
    #[test]
    fn says_more_different_things() {
        let day = [("燒鐵錠：燒鐵錠", 830, 64), ("做鐵鎬：往下", 442, 20), ("找煤：挖／攻擊", 422, 30), ("找鐵礦：往右", 301, 16), ("換個方向走", 184, 64), ("找石頭：往上", 153, 64), ("找鑽石：往腳下挖", 113, -40), ("準備裝備", 71, 64), ("蓋莊園", 900, 65), ("挖石頭", 400, 24), ("顧田", 40, 64), ("探險", 60, 68)];
        let total: usize = day.iter().map(|d| d.1).sum();
        let (mut used, mut all, mut near, mut tales): (Vec<String>, std::collections::BTreeSet<String>, usize, (Option<Tale>, usize)) = (vec![], Default::default(), 0, (None, 0));
        for n in 0..1433 {
            // 一件事做 15 句左右再換
            let mut k = (n / 15 * 7919) % total;
            let d = day.iter().find(|d| if k < d.1 { true } else { k -= d.1; false }).unwrap();
            let s = Scene { y: d.2, left: 900 - n as i32 / 3, iron: n as i32 % 40, minutes: n as u32 / 2 % 240, night: n / 100 % 2 == 1, foe: (n % 37 == 0).then_some(8), beast: "殭屍", biome: ["plains", "birchforest", "river"][n / 200 % 3].into(), ..calm() };
            let l = plain(&tale(&mut tales.0, &mut tales.1, &s, n).unwrap_or_else(|| thought(d.0, &s, n, &used, [None, Some(Mood::Won), Some(Mood::Home)][n / 30 % 3])));
            near += used.iter().rev().take(24).any(|u| *u == l) as usize;
            all.insert(l.clone());
            remember(&mut used, &l);
        }
        println!("1,433 句裡有 {} 種，24 句內重複 {near} 次", all.len());
        assert!(all.len() > 372 && near < 15, "{} {near}", all.len());
    }
    /// 小故事照順序講完，有怪物就先停，之後接得回來
    #[test]
    fn tells_a_story_to_the_end() {
        let (mut now, mut told, mut heard) = (None, 0, vec![]);
        for n in 0..40 { let s = if n == 10 { Scene { foe: Some(5), ..calm() } } else { calm() }; if let Some(l) = tale(&mut now, &mut told, &s, n) { heard.push((n, l)); } }
        let first = words::TALES[0];
        assert_eq!((heard[0].0, heard[0].1.as_str(), heard[1].1.as_str()), (8, first[0], first[1]));
        assert!(heard[2].0 == 11 && heard[2].1.ends_with(first[2]) && heard[2].1 != first[2], "{heard:?}");
        assert_eq!(heard[3].1, first[3]);
        assert!(heard[4].0 == 17 && heard[4].1 == words::TALES[1][0], "{heard:?}");
    }
    #[test]
    fn does_not_spam() {
        let ago = |s| Duration::from_secs(s);
        assert!(due(None, Mood::Start));
        assert!(!due(Some((ago(20), Mood::Start)), Mood::Hurt) && due(Some((ago(31), Mood::Start)), Mood::Hurt));
        assert!(!due(Some((ago(31), Mood::Start)), Mood::Won) && due(Some((ago(91), Mood::Start)), Mood::Won));
        assert!(!due(Some((ago(91), Mood::Hurt)), Mood::Hurt), "同一種不連講");
    }
}
