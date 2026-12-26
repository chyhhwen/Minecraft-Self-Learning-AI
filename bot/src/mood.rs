//! 把 bot 的 OS 寫進遊戲聊天室：做每個動作時在想什麼，和當下的心情。
//! 每換一個動作就講一句。伺服器講太快會踢人，所以兩句之間隔幾秒，來不及講的只在即時畫面上看得到
use azalea::prelude::*;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 兩句話至少隔這麼久
const GAP: Duration = Duration::from_secs(90);
static LAST: Mutex<Option<(Instant, Mood)>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mood { Start, Scared, Hurt, Won, Magic, Hungry, Made, Lost, Home, Robbed, Gone, Broken, Short, Rebuilt, Taller, Changed, Solid, Trapped }
impl Mood {
    fn lines(self) -> &'static [&'static str] {
        match self {
            Mood::Start => &["又要出門工作了…好想待在家", "今天應該不會死吧，應該", "深呼吸，出發"],
            Mood::Scared => &["【大喊】那隻有名字的不要過來啊啊啊！！！", "先跑再說，面子不重要", "為什麼每次都追我"],
            Mood::Hurt => &["好痛，心情很差", "血剩好少，我想回家", "再打我就要哭了"],
            Mood::Won => &["打贏了，心情好一點", "哼，知道怕了吧", "原來我也滿強的嘛"],
            Mood::Magic => &["火球伺候，別靠近我", "離我遠一點，我會放火喔"],
            Mood::Hungry => &["肚子好餓，什麼都不想做", "沒東西吃，心情好不起來"],
            Mood::Made => &["新裝備！今天心情不錯", "做好了，誇我一下"],
            Mood::Lost => &["怎麼又走回來了…好煩", "我是不是在繞圈圈"],
            Mood::Home => &["回到家了，還是家裡舒服", "整理一下箱子，心情平靜"],
            Mood::Gone => &["【大喊】我的房子呢？！！整間不見了！！！我要蓋回來！！！", "【大喊】我家怎麼變成空地了啊啊啊！！！"],
            Mood::Broken => &["我家牆壁怎麼破了，誰弄的啦", "房子有洞，好冷，先補起來"],
            Mood::Short => &["想修房子，可是石頭不夠…再去挖一點"],
            Mood::Rebuilt => &["房子修好了，又有家了", "蓋好了，這次不要再弄壞喔"],
            Mood::Taller => &["【大喊】我家怎麼突然變這麼高？！！誰幫我加蓋的！！！", "【大喊】等等！！我的房子長高了？！我走錯家了嗎！！"],
            Mood::Changed => &["牆壁怎麼換材料了，這還是我家嗎", "外表變得不一樣了，誰裝潢的"],
            Mood::Solid => &["誰在我家放基岩…敲了半天一點痕跡都沒有，這個我真的拆不掉", "這塊硬到鎬都快斷了，好吧，就當作是裝潢"],
            Mood::Trapped => &["【大喊】我被關在家裡了！！！誰來開門啊！！！", "【大喊】四面都是牆！！！放我出去！！！"],
            Mood::Robbed => &["誰動了我的箱子？不開心", "我的東西怎麼不一樣了…難過"],
        }
    }
    /// 房子的事一定要講
    fn urgent(self) -> bool { matches!(self, Mood::Gone | Mood::Broken | Mood::Short | Mood::Rebuilt | Mood::Taller | Mood::Changed | Mood::Solid | Mood::Trapped) }
    /// 比較急的心情可以早一點講
    fn wait(self) -> Duration { if self.urgent() { PACE } else if matches!(self, Mood::Robbed | Mood::Hurt) { GAP / 3 } else { GAP } }
}
/// 該不該講：同一種心情不連講，太近也不講
fn due(last: Option<(Duration, Mood)>, mood: Mood) -> bool { last.is_none_or(|(ago, was)| ago >= mood.wait() && (was != mood || mood.urgent() || ago >= GAP * 3)) }

/// 兩句 OS 至少隔這麼久
const PACE: Duration = Duration::from_secs(5);
/// 現在在想什麼，給即時畫面看
pub static MIND: Mutex<String> = Mutex::new(String::new());
static SAID: Mutex<Option<(Instant, String)>> = Mutex::new(None);

/// 現在的心情：先看身體，再看剛才發生的事，最後看天色
fn feel(hp: f32, food: u32, night: bool, last: Option<Mood>) -> &'static str {
    if hp <= 6. { return "快嚇哭了"; }
    if hp <= 10. { return "很差，全身都痛"; }
    if food <= 6 { return "餓到不想講話"; }
    match last {
        Some(Mood::Won) => "得意",
        Some(Mood::Made) => "開心",
        Some(Mood::Home) => "放鬆",
        Some(Mood::Scared) => "還在發抖",
        Some(Mood::Lost) => "煩躁",
        Some(Mood::Robbed) => "難過",
        Some(Mood::Gone) => "崩潰",
        Some(Mood::Broken) => "生氣",
        Some(Mood::Short) => "無奈",
        Some(Mood::Rebuilt) => "安心",
        Some(Mood::Taller) => "嚇一跳",
        Some(Mood::Solid) => "無言",
        Some(Mood::Trapped) => "驚慌",
        Some(Mood::Changed) => "困惑",
        Some(Mood::Hurt) => "有點委屈",
        Some(Mood::Magic) => "緊張又興奮",
        Some(Mood::Hungry) => "低落",
        _ if night => "有點怕黑",
        _ if food <= 12 => "普通，有點餓",
        _ => "還不錯",
    }
}
/// 剛才的事影響心情多久
const LINGER: Duration = Duration::from_secs(120);
fn feeling(bot: &Client) -> &'static str {
    let last = LAST.lock().unwrap().filter(|l| l.0.elapsed() < LINGER).map(|l| l.1);
    let (Ok(hp), Ok(hunger)) = (bot.health(), bot.hunger()) else { return "說不上來" };
    feel(hp, hunger.food, (13000..23000).contains(&crate::clock()), last)
}

/// 想事情的時候看得到的狀況
#[derive(Clone, Default)]
struct Scene { hp: f32, food: u32, y: i32, foe: Option<i32>, wood: i32, stone: i32, coal: i32, iron: i32, gem: i32, eat: i32 }
fn scene(bot: &Client) -> azalea::Result<Scene> {
    let bag = crate::bag(bot)?;
    let n = |all: &[&str]| bag.iter().filter(|(k, _)| all.iter().any(|w| *k == w || w.starts_with('_') && k.ends_with(w))).map(|b| b.1).sum();
    let me = bot.position()?;
    let foe = crate::see::foes(bot)?.iter().filter_map(|(e, _)| e.position().ok()).map(|p| p.distance_to(me) as i32).min().filter(|d| *d <= 16);
    Ok(Scene { hp: bot.health()?, food: bot.hunger()?.food, y: me.y as i32, foe, wood: n(&["_log"]), stone: n(&["cobblestone"]), coal: n(&["coal", "charcoal"]), iron: n(&["iron_ingot", "raw_iron"]), gem: n(&["diamond"]), eat: n(&["bread", "_beef", "_porkchop", "_mutton", "_chicken"]) })
}
/// 先說看到了什麼：最要緊的排前面
fn notice(s: &Scene, n: usize) -> String {
    let of = |all: &[&str]| all[n % all.len()].to_string();
    if let Some(d) = s.foe { return match d { ..=4 => of(&["有東西貼到我旁邊了", "我聽到牠的呼吸聲了，就在旁邊"]), _ => format!("{d} 格外有怪物，{}", of(&["牠應該還沒發現我吧", "我先假裝沒看到", "手心都是汗"])) }; }
    if s.hp <= 10. { return format!("血只剩 {:.0}，{}", s.hp, of(&["隨便被打一下就完了", "走路都會痛"])); }
    if s.food <= 8 { return if s.eat > 0 { "肚子在叫，還好包包裡有吃的".into() } else { "肚子在叫，包包裡又沒吃的".into() }; }
    if s.gem > 0 && n % 3 == 0 { return format!("身上有 {} 顆鑽石，現在千萬不能死", s.gem); }
    if s.y < 50 { return format!("這裡是地下 {} 層左右的地方，{}", 63 - s.y, of(&["安靜得有點可怕", "空氣悶悶的", "不知道回去的路還記不記得"])); }
    of(&["太陽一直停在頭上，都不知道過了多久", "樹林裡很安靜", "天氣很好，可惜我在上班", "風吹過來有點舒服"])
}
/// 為什麼要做這件事，看手上有多少東西
fn reason(why: &str, s: &Scene) -> String {
    match why {
        "找樹" => format!("木頭只有 {} 根，不夠做工具", s.wood),
        "找石頭" => format!("石頭只有 {} 個，修房子跟做鎬都要用", s.stone),
        "找煤" => format!("煤剩 {} 個，沒煤就不能燒鐵、也不能做火把", s.coal),
        "找鐵礦" => format!("鐵才 {} 個，離整套鐵甲還差得遠", s.iron),
        "找鑽石" => format!("鑽石現在 {} 顆，我就是想要更多", s.gem),
        "找食物" | "先找食物" => format!("吃的剩 {} 份，不先解決肚子，後面什麼都不用談", s.eat),
        "做木鎬" | "做石鎬" | "做鐵鎬" | "補鎬" => "鎬是吃飯的傢伙，沒有它我哪裡都去不了".into(),
        "燒鐵錠" => "生鐵不能直接穿在身上，得先燒過".into(),
        "準備裝備" => format!("裝備還沒齊，鐵只有 {} 個，得一件一件來", s.iron),
        "休息回血" => "現在硬撐只會死得更快，先休息才聰明".into(),
        "種田" => "與其到處找吃的，不如自己種".into(),
        "保命" => "東西沒了可以再挖，命沒了就全部重來".into(),
        "回家" => "東西背在身上不安心，放回家裡比較好，順便看看房子還在不在".into(),
        "插火把" => "太暗的地方會生怪物，花一支火把換安全很划算".into(),
        "燒炭" => "沒有煤，但木頭燒一燒也能當炭".into(),
        "煮肉" => "生吃會拉肚子，多等幾秒煮熟才值得".into(),
        "換個方向走" => "這棵樹我看過三次了，再走下去只是浪費時間，換條路".into(),
        "用魔法打怪物" => "靠近打我會輸，拉開距離用火球慢慢燒才是法師的打法".into(),
        other => other.into(),
    }
}
/// 激動到會喊出來的時候：怪物貼上來、快死了、一下子掉很多血。before 是上次想事情時的血
fn shout(s: &Scene, before: f32, n: usize) -> Option<String> {
    let of = |all: &[&str]| Some(all[n % all.len()].to_string());
    if before - s.hp >= 5. { return of(&["好痛啊啊啊啊！！！", "誰打我！！！痛死了！！！", "哇啊啊啊你給我記住！！！"]); }
    if s.hp <= 6. { return of(&["救命啊啊啊！！！我快死了！！！", "不要！！我還不想死！！！"]); }
    if s.foe.is_some_and(|d| d <= 3) { return of(&["走開！！！不要過來！！！", "啊啊啊啊牠在我旁邊！！！", "來啊！！！怕你喔！！！"]); }
    None
}

/// 想到什麼。doing 是「為什麼：做什麼」，n 用來換句子
fn thought(doing: &str, s: &Scene, n: usize) -> String {
    let (why, what) = doing.split_once('：').unwrap_or((doing, ""));
    let of = |all: &[&str]| all[n % all.len()].to_string();
    let step = match what {
        "往上" | "往下" | "往左" | "往右" => of(&["先走過去看看", "往這邊走應該對吧", "走走走"]),
        "往上游" | "往下游" | "往左游" | "往右游" => of(&["衣服都濕了啦", "游過去比較快"]),
        "挖／攻擊" => of(&["挖這個，手好痠", "敲敲敲", "這塊我要了"]),
        "合成木板" => "把原木切成木板".into(),
        "合成木棒" => "做點木棒，等等要當握把".into(),
        "放工作台" => "擺個工作台好做事".into(),
        "合成木鎬" => "先做把木鎬，總比用手挖好".into(),
        "合成石鎬" => "換石鎬，終於不寒酸了".into(),
        "放熔爐" => "放個熔爐".into(),
        "燒鐵錠" => "等鐵燒好，順便發個呆".into(),
        "合成鐵鎬" => "鐵鎬！我出息了".into(),
        "往腳下挖" => of(&["往下挖，希望不要掉進岩漿", "越挖越黑，有點怕"]),
        "墊高" => of(&["墊高一點，我要上去", "爬上去透透氣"]),
        "封住頭頂" => "把頭頂封起來，誰都別進來".into(),
        "等" => "先停一下，喘口氣".into(),
        other => other.into(),
    };
    let aside = of(&["", "希望這次順利", "", "做完這個我想回家躺著", "", "如果有人在看，幫我加油一下", "", "人生就是一直挖一直挖"]);
    // 每句先說看到什麼、為什麼，再說要做什麼
    [notice(s, n / 3), reason(why, s), if step.is_empty() { step } else { format!("所以{step}") }, aside].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("。")
}
fn with_mood(line: String, mood: &str) -> String { format!("{line}（心情：{mood}）") }
/// 換了動作就講出來。同一句不重講
pub fn think(bot: &Client, doing: &str) {
    static BEFORE: Mutex<f32> = Mutex::new(0.);
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let Ok(s) = scene(bot) else { return };
    let mut said = SAID.lock().unwrap();
    // 太快就先不想，等講得出來再想，才不會有想法沒人聽到
    if said.as_ref().is_some_and(|(t, _)| t.elapsed() < PACE) { return; }
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let before = std::mem::replace(&mut *BEFORE.lock().unwrap(), s.hp);
    let loud = shout(&s, before, n);
    // 喊過一次就先冷靜一下，不然怪物在旁邊會一直喊
    let line = match loud.filter(|_| said.as_ref().is_none_or(|(_, was)| !was.starts_with("【大喊】"))) {
        Some(l) => with_mood(format!("【大喊】{l}"), feeling(bot)),
        None => with_mood(thought(doing, &s, n), feeling(bot)),
    };
    *MIND.lock().unwrap() = line.clone();
    if said.as_ref().is_some_and(|(_, was)| *was == line) { return; }
    println!("        OS：{line}");
    bot.chat(if line.starts_with('【') { line.clone() } else { format!("OS：{line}") });
    *said = Some((Instant::now(), line));
}

pub fn say(bot: &Client, mood: Mood) {
    if !crate::playing() && !crate::menu::asked().is_some_and(|a| a.iter().any(|w| w == "visit")) { return; }
    let mut last = LAST.lock().unwrap();
    if !due(last.map(|(t, m)| (t.elapsed(), m)), mood) { return; }
    *last = Some((Instant::now(), mood));
    let lines = mood.lines();
    drop(last); // 下面看心情也要用
    let line = lines[crate::TICKS.load(std::sync::atomic::Ordering::Relaxed) as usize % lines.len()];
    let line = with_mood(line.into(), feeling(bot));
    println!("        說：{line}");
    *MIND.lock().unwrap() = line.clone();
    *SAID.lock().unwrap() = Some((Instant::now(), line.clone()));
    bot.chat(if line.starts_with('【') { line } else { format!("OS：{line}") });
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 每個任務配每個動作都有話講，而且不會是指令，也不會太長
    #[test]
    fn thinks_about_every_action() {
        use mc_self_learn::{task::TASK_NAMES, world::ACTION_NAMES};
        for why in TASK_NAMES { for what in ACTION_NAMES { for n in 0..3 {
            let s = Scene { hp: 20., food: 20, y: 16 * n as i32, foe: (n == 1).then_some(9), ..Default::default() };
            let line = with_mood(thought(&format!("{why}：{what}"), &s, n), "普通");
            assert!(line.chars().count() < 200, "太長，伺服器不收：{line}");
            assert!(line.contains("所以") && !reason(why, &s).eq(why), "{line}");
        } } }
        let s = Scene { hp: 20., food: 20, y: 16, foe: Some(9), iron: 5, ..Default::default() };
        assert_eq!(thought("找鐵礦：往腳下挖", &s, 0), "9 格外有怪物，牠應該還沒發現我吧。鐵才 5 個，離整套鐵甲還差得遠。所以往下挖，希望不要掉進岩漿");
        assert!(shout(&s, 20., 0).is_none() && shout(&s, 26., 0).is_some(), "一下掉 6 滴才喊");
        assert!(shout(&Scene { foe: Some(2), ..s.clone() }, 20., 0).is_some() && shout(&Scene { hp: 5., ..s }, 5., 0).is_some());
        assert_eq!(feel(5., 20, false, Some(Mood::Won)), "快嚇哭了", "快死了就不得意");
        assert_eq!((feel(20., 20, true, None), feel(20., 20, true, Some(Mood::Won))), ("有點怕黑", "得意"));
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
