//! 把 bot 的 OS 寫進遊戲聊天室：做每個動作時在想什麼，和當下的心情。
//! 每換一個動作就講一句。伺服器講太快會踢人，所以兩句之間隔幾秒，來不及講的只在即時畫面上看得到
use azalea::prelude::*;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 兩句話至少隔這麼久
const GAP: Duration = Duration::from_secs(90);
static LAST: Mutex<Option<(Instant, Mood)>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mood { Start, Scared, Hurt, Won, Magic, Hungry, Made, Lost, Home, Robbed, Gone, Broken, Short, Rebuilt, Taller, Changed }
impl Mood {
    fn lines(self) -> &'static [&'static str] {
        match self {
            Mood::Start => &["又要出門工作了…好想待在家", "今天應該不會死吧，應該", "深呼吸，出發"],
            Mood::Scared => &["那隻有名字的不要過來啊啊啊", "先跑再說，面子不重要", "為什麼每次都追我"],
            Mood::Hurt => &["好痛，心情很差", "血剩好少，我想回家", "再打我就要哭了"],
            Mood::Won => &["打贏了，心情好一點", "哼，知道怕了吧", "原來我也滿強的嘛"],
            Mood::Magic => &["火球伺候，別靠近我", "離我遠一點，我會放火喔"],
            Mood::Hungry => &["肚子好餓，什麼都不想做", "沒東西吃，心情好不起來"],
            Mood::Made => &["新裝備！今天心情不錯", "做好了，誇我一下"],
            Mood::Lost => &["怎麼又走回來了…好煩", "我是不是在繞圈圈"],
            Mood::Home => &["回到家了，還是家裡舒服", "整理一下箱子，心情平靜"],
            Mood::Gone => &["我的房子呢？！整間不見了…我要蓋回來", "我家怎麼變成空地了，好想哭"],
            Mood::Broken => &["我家牆壁怎麼破了，誰弄的啦", "房子有洞，好冷，先補起來"],
            Mood::Short => &["想修房子，可是石頭不夠…再去挖一點"],
            Mood::Rebuilt => &["房子修好了，又有家了", "蓋好了，這次不要再弄壞喔"],
            Mood::Taller => &["我家怎麼突然變這麼高？！誰幫我加蓋的", "等等，我的房子長高了？我走錯家了嗎"],
            Mood::Changed => &["牆壁怎麼換材料了，這還是我家嗎", "外表變得不一樣了，誰裝潢的"],
            Mood::Robbed => &["誰動了我的箱子？不開心", "我的東西怎麼不一樣了…難過"],
        }
    }
    /// 房子的事一定要講
    fn urgent(self) -> bool { matches!(self, Mood::Gone | Mood::Broken | Mood::Short | Mood::Rebuilt | Mood::Taller | Mood::Changed) }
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

/// 想到什麼。doing 是「為什麼：做什麼」，n 用來換句子
fn thought(doing: &str, n: usize) -> String {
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
    let goal = match why {
        "找樹" => "缺木頭", "找石頭" => "缺石頭", "找煤" => "想找煤", "找鐵礦" => "想要鐵", "找鑽石" => "夢想是鑽石", "找食物" | "先找食物" => "肚子餓，要找吃的",
        "做木鎬" | "做石鎬" | "做鐵鎬" | "補鎬" => "需要一把鎬", "燒鐵錠" => "要鐵錠做裝備", "準備裝備" => "裝備還沒齊", "休息回血" => "好痛，要休息",
        "種田" => "種田養活自己", "保命" => "先保住小命", "回家" => "想家了", "插火把" => "太暗了，插支火把", "燒炭" => "沒煤了，燒點木炭", "煮肉" => "肉要煮熟才好吃",
        "換個方向走" => "怎麼又在繞圈，換條路", "用魔法打怪物" => "拉開距離，用火球燒牠", other => other,
    };
    if step.is_empty() { goal.into() } else { format!("{goal}，{step}") }
}
fn with_mood(line: String, mood: &str) -> String { format!("{line}（心情：{mood}）") }
/// 換了動作就講出來。同一句不重講
pub fn think(bot: &Client, doing: &str) {
    let line = with_mood(thought(doing, crate::TICKS.load(std::sync::atomic::Ordering::Relaxed) as usize / 600), feeling(bot));
    *MIND.lock().unwrap() = line.clone();
    let mut said = SAID.lock().unwrap();
    if said.as_ref().is_some_and(|(t, was)| t.elapsed() < PACE || *was == line) { return; }
    bot.chat(format!("OS：{line}"));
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
    bot.chat(format!("OS：{line}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 每個任務配每個動作都有話講，而且不會是指令，也不會太長
    #[test]
    fn thinks_about_every_action() {
        use mc_self_learn::{task::TASK_NAMES, world::ACTION_NAMES};
        for why in TASK_NAMES { for what in ACTION_NAMES { for n in 0..3 {
            let line = thought(&format!("{why}：{what}"), n);
            assert!(line.contains('，') && line.chars().count() < 60, "{line}");
            assert_ne!(line.split('，').next(), Some(why), "{why} 沒有寫想法");
        } } }
        assert_eq!(thought("找煤：往上", 0), "想找煤，先走過去看看");
        assert_eq!(thought("燒炭", 0), "沒煤了，燒點木炭");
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
