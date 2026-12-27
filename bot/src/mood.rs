//! 把 bot 的 OS 寫進遊戲聊天室：做每個動作時在想什麼，和當下的心情。
//! 每句都短，花樣多，最近講過的不重講。玩家在聊天室講話時會回話
use azalea::prelude::*;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 兩句話至少隔這麼久
const GAP: Duration = Duration::from_secs(90);
static LAST: Mutex<Option<(Instant, Mood)>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mood { Start, Scared, Hurt, Won, Magic, Hungry, Made, Lost, Home, Robbed, Gone, Broken, Short, Rebuilt, Taller, Changed, Solid, Trapped, Poor }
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
            Mood::Poor => &["金幣不夠買地…去挖花崗岩來賣好了", "想買地，錢包空空的，先去賺錢"],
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

/// 房子出事時，兩句至少隔這麼久
const PACE: Duration = Duration::from_secs(5);
/// 平常的 OS 隔這麼久才講一句，才不會洗版
const CALM: Duration = Duration::from_secs(12);
/// 最近幾句講過的不重講
const FRESH: usize = 24;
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
        Some(Mood::Poor) => "想賺大錢",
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
/// 看到了什麼：最要緊的排前面
fn notice(s: &Scene) -> Vec<String> {
    let all = |l: &[&str]| l.iter().map(|l| l.to_string()).collect::<Vec<_>>();
    if let Some(d) = s.foe {
        if d <= 4 { return all(&["牠貼上來了", "我聽到呼吸聲…", "太近了太近了", "別碰我！"]); }
        return vec![format!("{d} 格外有東西在動"), "噓…牠還沒發現我".into(), "手心都是汗".into(), "裝死有用嗎？".into(), format!("{d} 格，夠放火球了")];
    }
    if s.hp <= 10. { return vec![format!("血剩 {:.0}，拜託不要", s.hp), "走路都會痛".into(), "我需要一個擁抱".into(), "再一下就沒了".into()]; }
    if s.food <= 8 { return if s.eat > 0 { all(&["肚子在叫了", "吃飯時間！", "包包裡有好料"]) } else { all(&["好想吃牛排", "餓到看石頭像麵包", "誰有吃的…"]) }; }
    if s.y < 50 {
        let mut v = all(&["安靜得有點可怕", "空氣悶悶的", "回去的路是哪條？", "剛剛是不是有聲音？", "地底沒有訊號", "蝙蝠你走開"]);
        v.push(format!("地下 {} 層，好深", 63 - s.y));
        if s.gem > 0 { v.push(format!("{} 顆鑽石，不能死", s.gem)); }
        return v;
    }
    all(&["太陽怎麼都不下山", "風好舒服", "天氣好，可惜在上班", "這棵樹長得真好", "湖水亮亮的", "聞到草的味道", "好想躺在草地上", "今天的雲像羊"])
}
/// 為什麼要做這件事，看手上有多少東西
fn reason(why: &str, s: &Scene) -> Vec<String> {
    let all = |l: &[&str]| l.iter().map(|l| l.to_string()).collect::<Vec<_>>();
    match why {
        "找樹" | "砍木頭" => vec![format!("木頭剩 {} 根", s.wood), "蓋房子要好多木頭".into(), "樹啊，對不起了".into(), "砍樹砍樹".into()],
        "找石頭" => vec![format!("石頭 {} 個，再來點", s.stone), "石頭永遠不嫌多".into(), "這塊形狀不錯".into()],
        "找煤" => vec![format!("煤剩 {} 個", s.coal), "沒煤就沒火把".into(), "黑黑的在哪裡～".into()],
        "找鐵礦" => vec![format!("鐵有 {} 個", s.iron), "鐵鐵鐵，快出來".into(), "再一點就能換裝了".into()],
        "找鑽石" => vec![format!("鑽石 {} 顆，還想要", s.gem), "藍色的，拜託".into(), "鑽石在呼喚我".into(), "今天會不會中大獎".into()],
        "找食物" | "先找食物" => vec![format!("吃的剩 {} 份", s.eat), "哪裡有牛牛".into(), "先顧肚子".into()],
        "做木鎬" | "做石鎬" | "做鐵鎬" | "補鎬" => all(&["鎬是我的命", "換把新的", "舊的快斷了"]),
        "燒鐵錠" => all(&["燒鐵，等一下下", "火光好漂亮", "叮！還沒好"]),
        "準備裝備" => all(&["裝備還沒齊", "一件一件來", "想要閃閃發亮"]),
        "休息回血" => all(&["休息不是偷懶", "先喘一下", "發呆中…", "數羊，一隻，兩隻"]),
        "探險" => all(&["那邊還沒去過", "再往前看看好了", "山的後面有什麼", "我想看看外面"]),
        "往地底找岩漿" | "挖岩漿" => all(&["往下挖，有寶藏嗎", "好安靜，只有鎬子的聲音", "噓…有沒有聽到冒泡聲", "挖過的地方堵起來才安心"]),
        "做黑曜石" => all(&["岩漿好燙，站遠一點", "一桶水就能變石頭，神奇吧", "再幾塊就能蓋門了", "腳步要穩，掉下去就完了"]),
        "養動物" => all(&["來，跟我回家", "要乖乖長大喔", "好可愛，捨不得吃", "牧場主人上線"]),
        "種田" | "顧田" => all(&["種田好療癒", "快快長大喔", "麵包在向我招手", "農夫上線"]),
        "保命" => all(&["命比較重要", "先溜了", "活著才有鑽石"]),
        "回家" | "回家加蓋" => all(&["回家囉", "想念我的箱子", "看看房子還在不在"]),
        "插火把" => all(&["要有光！", "亮一點比較不怕", "點燈～"]),
        "燒炭" => all(&["木頭變炭，魔法", "沒煤就自己燒"]),
        "煮肉" => all(&["好香…", "生的不能吃", "滋滋滋"]),
        "換個方向走" => all(&["這棵樹我看過三次了", "迷路？才沒有", "換條路"]),
        "用魔法打怪物" => all(&["火球！", "保持距離，燒！", "法師不近戰", "烤肉時間"]),
        "練等級" => all(&["練等去！", "經驗值，我來了", "找誰試火球呢", "變強的路上"]),
        other => vec![other.into()],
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

/// 正在做的動作
fn action(what: &str) -> Vec<String> {
    let all: &[&str] = match what {
        "往上" | "往下" | "往左" | "往右" => &["走走走", "這邊吧", "散步也是工作", "左腳，右腳"],
        "往上游" | "往下游" | "往左游" | "往右游" => &["衣服都濕了", "我是一條魚", "水有點冰"],
        "挖／攻擊" => &["敲敲敲", "手好痠", "這塊我要了", "嘿咻"],
        "合成木板" => &["切木頭中"],
        "合成木棒" => &["做幾根棒子"],
        "放工作台" => &["開工"],
        "合成木鎬" => &["木鎬，先將就"],
        "合成石鎬" => &["石鎬，升級！"],
        "放熔爐" => &["爐子擺這"],
        "燒鐵錠" => &["等鐵燒好"],
        "合成鐵鎬" => &["鐵鎬！我出息了"],
        "往腳下挖" => &["不要有岩漿…", "越挖越黑", "往下往下"],
        "墊高" => &["上去透透氣", "疊疊樂"],
        "封住頭頂" => &["關門，謝絕訪客", "誰都別進來"],
        "等" => &["停一下"],
        _ => &[],
    };
    all.iter().map(|l| l.to_string()).collect()
}
/// 跟眼前的事無關，突然想到的
const ASIDE: [&str; 14] = ["人生就是一直挖", "中樂透就不挖了", "我家想要一個煙囪", "有人在看嗎？嗨", "等等吃什麼好", "想養一隻羊", "今天也很努力", "石頭會不會痛？", "我唱歌很好聽喔", "想蓋一間大房子", "月亮去哪了", "剛剛想到什麼…忘了", "不可以偷懶", "如果我會飛就好了"];
/// 想到什麼。doing 是「為什麼：做什麼」，n 用來換話題，used 是最近講過的
fn thought(doing: &str, s: &Scene, n: usize, used: &[String]) -> String {
    let (why, what) = doing.split_once('：').unwrap_or((doing, ""));
    let aside = || ASIDE.iter().map(|l| l.to_string()).collect::<Vec<_>>();
    // 有怪物或快死了就先講那個，不聊別的
    let tense = s.foe.is_some() || s.hp <= 10.;
    let topics = match n % 5 { 0 => [notice(s), reason(why, s), action(what), aside()], 1 | 3 => [reason(why, s), action(what), notice(s), aside()], 2 => [action(what), notice(s), reason(why, s), aside()], _ if tense => [notice(s), reason(why, s), action(what), aside()], _ => [aside(), notice(s), reason(why, s), action(what)] };
    let all: Vec<String> = topics.into_iter().flat_map(|t| { let k = n / 5 % t.len().max(1); t[k..].iter().chain(&t[..k]).cloned().collect::<Vec<_>>() }).collect();
    all.iter().find(|l| !used.contains(l)).unwrap_or(&all[n % all.len()]).clone()
}
fn with_mood(line: String, mood: &str) -> String { format!("{line}（{mood}）") }

/// 玩家說了 text，要回什麼。只聊天，不聽命令，也不講家的座標
fn reply(text: &str, who: &str, s: &Scene, doing: &str, mood: &str, n: usize) -> String {
    let t = text.to_lowercase();
    let any = |l: &[&str]| l.iter().any(|w| t.contains(w));
    let of = |l: &[&str]| l[n % l.len()].to_string();
    let doing = doing.split('：').next().unwrap_or("發呆");
    if any(&["機器人", "bot", "真人", "ai", "程式"]) { return of(&["對啊，我是程式寫的 bot", "我是 bot，不是真人喔", "被發現了，我是 bot"]); }
    if any(&["座標", "家在哪", "住哪"]) { return of(&["湖邊，座標是秘密", "家的位置不能說～"]); }
    if any(&["在哪", "哪裡", "where"]) { return if s.y < 50 { format!("在地下 {} 層左右", 63 - s.y) } else { of(&["在地面上晃", "在樹林裡"]) }; }
    if any(&["幹嘛", "幹麻", "做什麼", "在做", "忙", "doing"]) { return format!("我在{doing}，你呢？"); }
    if any(&["血", "hp", "還好嗎", "沒事"]) { return format!("血 {:.0}，{}", s.hp, if s.hp <= 10. { "快不行了" } else { "還行" }); }
    if any(&["鑽石", "diamond"]) { return if s.gem > 0 { format!("{} 顆，不給你", s.gem) } else { "一顆都沒有…你有嗎？".into() }; }
    if any(&["餓", "吃", "food"]) { return if s.eat > 0 { format!("我有 {} 份吃的", s.eat) } else { "我也沒吃的，好餓".into() }; }
    if any(&["房子", "你家", "蓋"]) { return of(&["我想蓋一間大的！", "以後要有田還有羊", "不要拆我家喔"]); }
    if any(&["心情", "開心", "難過"]) { return format!("心情{mood}"); }
    if any(&["怪", "打架", "等級", "練等"]) { return of(&["我有火球，不怕…吧", "精英怪好可怕", "一起打怪嗎？"]); }
    if any(&["加油", "厲害", "好棒", "可愛", "讚"]) { return of(&["嘿嘿，謝謝", "你人真好", "有你這句夠了"]); }
    if any(&["笨", "爛", "白癡", "廢"]) { return of(&["嗚…我在學了", "不要這樣啦", "下次會更好"]); }
    if any(&["過來", "跟我", "跟著", "給我", "停"]) { return of(&["我只會聊天，不聽指揮", "我有自己的事要忙～"]); }
    if any(&["掰", "再見", "晚安", "bye"]) { return format!("掰掰 {who}～"); }
    if any(&["嗨", "哈囉", "你好", "安安", "hi", "hello", "早"]) { return match n % 3 { 0 => format!("嗨 {who}！"), 1 => format!("{who} 你好呀"), _ => "哈囉～來玩嗎".into() }; }
    if any(&["謝"]) { return "不客氣～".into(); }
    if any(&["?", "？", "嗎"]) { return of(&["嗯…我也不知道", "好問題", "讓我想想", "你覺得呢？"]); }
    of(&["嗯嗯", "真的假的", "哈哈", "然後呢？", "我聽到了", "有道理"])
}
/// 幾秒內不連回兩句；同一分鐘最多回這麼多句，免得跟別的 bot 一直聊下去
const TALK: (Duration, usize) = (Duration::from_secs(3), 8);
fn may_talk(ago: &[Duration]) -> bool { ago.iter().all(|&a| a >= TALK.0) && ago.iter().filter(|a| a.as_secs() < 60).count() < TALK.1 }
/// 聊天室有人講話。伺服器的公告和自己講的不理
pub fn hear(bot: &Client, who: &str, text: &str, doing: &str) {
    static TIMES: Mutex<Vec<Instant>> = Mutex::new(vec![]);
    let me = bot.query_self::<&azalea::player::GameProfileComponent, _>(|p| p.name.clone());
    let real = bot.tab_list().is_ok_and(|l| l.values().any(|p| p.profile.name == who));
    if !crate::playing() || !real || me.is_ok_and(|m| m == who) { return; }
    let Ok(s) = scene(bot) else { return };
    let mut times = TIMES.lock().unwrap();
    println!("        {who} 說：{text}");
    if !may_talk(&times.iter().map(|t| t.elapsed()).collect::<Vec<_>>()) { return; }
    let line = reply(text, who, &s, doing, feeling(bot), crate::TICKS.load(std::sync::atomic::Ordering::Relaxed) as usize);
    times.retain(|t| t.elapsed().as_secs() < 60);
    times.push(Instant::now());
    println!("        回話：{line}");
    *MIND.lock().unwrap() = format!("回 {who}：{line}");
    *SAID.lock().unwrap() = Some((Instant::now(), line.clone()));
    bot.chat(line);
}
/// 換了動作就講出來。同一句不重講
pub fn think(bot: &Client, doing: &str) {
    static BEFORE: Mutex<f32> = Mutex::new(0.);
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let Ok(s) = scene(bot) else { return };
    let mut said = SAID.lock().unwrap();
    // 太快就先不想，等講得出來再想，才不會有想法沒人聽到
    if said.as_ref().is_some_and(|(t, _)| t.elapsed() < CALM) { return; }
    static USED: Mutex<Vec<String>> = Mutex::new(vec![]);
    let mut used = USED.lock().unwrap();
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let before = std::mem::replace(&mut *BEFORE.lock().unwrap(), s.hp);
    let loud = shout(&s, before, n);
    // 喊過一次就先冷靜一下，不然怪物在旁邊會一直喊
    let line = match loud.filter(|_| said.as_ref().is_none_or(|(_, was)| !was.starts_with("【大喊】"))) {
        Some(l) => with_mood(format!("【大喊】{l}"), feeling(bot)),
        None => {
            let line = thought(doing, &s, n, &used);
            used.push(line.clone());
            if used.len() > FRESH { used.remove(0); }
            with_mood(line, feeling(bot))
        }
    };
    *MIND.lock().unwrap() = line.clone();
    if said.as_ref().is_some_and(|(_, was)| *was == line) { return; }
    println!("        OS：{line}");
    bot.chat(if line.starts_with('【') { line.clone() } else { format!("OS：{line}") });
    *said = Some((Instant::now(), line));
}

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
            let line = with_mood(thought(&format!("{why}：{what}"), &s, n, &[]), "普通");
            assert!(line.chars().count() < 30, "太長：{line}");
            assert!(!line.starts_with('/') && !reason(why, &s).contains(&why.to_string()), "{line}");
        } } }
        let s = Scene { hp: 20., food: 20, y: 16, foe: Some(9), iron: 5, ..Default::default() };
        // 一直做同一件事，也不會一直講同一句
        let mut used: Vec<String> = vec![];
        for n in 0..20 { let l = thought("找鐵礦：往腳下挖", &Scene { foe: None, ..s.clone() }, n, &used); assert!(!used.contains(&l), "重複了：{l}"); used.push(l); }
        assert!(shout(&s, 20., 0).is_none() && shout(&s, 26., 0).is_some(), "一下掉 6 滴才喊");
        assert!(shout(&Scene { foe: Some(2), ..s.clone() }, 20., 0).is_some() && shout(&Scene { hp: 5., ..s }, 5., 0).is_some());
        assert_eq!(feel(5., 20, false, Some(Mood::Won)), "快嚇哭了", "快死了就不得意");
        assert_eq!((feel(20., 20, true, None), feel(20., 20, true, Some(Mood::Won))), ("有點怕黑", "得意"));
    }
    /// 聽得懂幾種話，不會變成指令，不講家在哪，也承認自己是 bot
    #[test]
    fn talks_with_players() {
        let s = Scene { hp: 20., food: 20, y: 16, gem: 4, ..Default::default() };
        let say = |t: &str, n| reply(t, "Amy", &s, "找鐵礦：往下", "還不錯", n);
        assert_eq!((say("嗨", 0), say("你在幹嘛？", 0), say("有鑽石嗎", 0)), ("嗨 Amy！".into(), "我在找鐵礦，你呢？".into(), "4 顆，不給你".into()));
        for n in 0..6 {
            assert!(say("你是真人嗎", n).contains("bot"));
            for t in ["你家在哪", "/op me", "給我鑽石", "隨便", "", "??"] { let l = say(t, n); assert!(!l.starts_with('/') && !l.is_empty() && l.chars().count() < 30, "{l}"); }
            assert!(!say("你家座標", n).chars().any(|c| c.is_ascii_digit()));
        }
        let ago = |s| Duration::from_secs(s);
        assert!(may_talk(&[]) && may_talk(&[ago(4)]) && !may_talk(&[ago(2)]) && !may_talk(&[ago(10); 8]) && may_talk(&[ago(61); 9]));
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
