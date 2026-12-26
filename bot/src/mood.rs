//! 把 bot 當下的心情寫進遊戲聊天室。只有玩的時候會自己講，隔一段時間才講一次，免得洗頻
use azalea::prelude::*;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 兩句話至少隔這麼久
const GAP: Duration = Duration::from_secs(90);
static LAST: Mutex<Option<(Instant, Mood)>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mood { Start, Scared, Hurt, Won, Magic, Hungry, Made, Lost, Home, Robbed }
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
            Mood::Robbed => &["誰動了我的箱子？不開心", "我的東西怎麼不一樣了…難過"],
        }
    }
    /// 比較急的心情可以早一點講
    fn wait(self) -> Duration { if matches!(self, Mood::Robbed | Mood::Hurt) { GAP / 3 } else { GAP } }
}
/// 該不該講：同一種心情不連講，太近也不講
fn due(last: Option<(Duration, Mood)>, mood: Mood) -> bool { last.is_none_or(|(ago, was)| ago >= mood.wait() && (was != mood || ago >= GAP * 3)) }

pub fn say(bot: &Client, mood: Mood) {
    if !crate::playing() { return; }
    let mut last = LAST.lock().unwrap();
    if !due(last.map(|(t, m)| (t.elapsed(), m)), mood) { return; }
    *last = Some((Instant::now(), mood));
    let lines = mood.lines();
    let line = lines[crate::TICKS.load(std::sync::atomic::Ordering::Relaxed) as usize % lines.len()];
    println!("        說：{line}");
    bot.chat(format!("OS：{line}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn does_not_spam() {
        let ago = |s| Duration::from_secs(s);
        assert!(due(None, Mood::Start));
        assert!(!due(Some((ago(20), Mood::Start)), Mood::Hurt) && due(Some((ago(31), Mood::Start)), Mood::Hurt));
        assert!(!due(Some((ago(31), Mood::Start)), Mood::Won) && due(Some((ago(91), Mood::Start)), Mood::Won));
        assert!(!due(Some((ago(91), Mood::Hurt)), Mood::Hurt), "同一種不連講");
    }
}
