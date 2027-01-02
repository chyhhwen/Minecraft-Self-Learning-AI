//! 跟玩家聊天：聽懂在問什麼、記得剛剛聊到哪、會反問。照寫好的規則回，不是 AI 自己想的。
//! 只聊天，不聽命令，不講家的座標，被問就承認自己是 bot
use crate::mood::{self, Scene};
use azalea::{ecs::query::Without, entity::LocalEntity, player::GameProfileComponent, prelude::*, registry::builtin::EntityKind};
use std::sync::{Mutex, atomic::{AtomicUsize, Ordering::Relaxed}};
use std::time::{Duration, Instant};

/// 她剛問了對方什麼，下一句就當成在回答
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ask { Doing, Build, Gems, Fun }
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
/// 認識的玩家，一行一個：帳號、空一格、要叫他什麼。沒寫就叫帳號。放在 runs/，名字才不會公開
const FRIENDS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/friends.txt");
fn listed(all: &str, who: &str) -> Option<String> {
    all.lines().find_map(|l| { let (name, nick) = l.trim().split_once(char::is_whitespace).unwrap_or((l.trim(), "")); (!who.is_empty() && name == who).then(|| if nick.trim().is_empty() { name } else { nick.trim() }.to_string()) })
}
/// 認識這個玩家的話，要叫他什麼。帳號要完全一樣
pub fn friend(who: &str) -> Option<String> { listed(&std::fs::read_to_string(FRIENDS).ok()?, who) }
/// 認識的人不一定馬上回，等他久一點
const WAIT: Duration = Duration::from_secs(300);
/// 遇到認識的人主動開口，最多這幾次，每次要離上次多久。他不理就越隔越久，講完就不吵他了
const OPEN: [Duration; 4] = [Duration::ZERO, WAIT, Duration::from_secs(900), Duration::from_secs(1800)];
/// 這麼久沒看到，下次遇到才重新打招呼
const AWAY: Duration = Duration::from_secs(1800);
/// 這麼近才算遇到：水平幾格、上下幾格。不然在地底也會跟地面上的人打招呼
const MEET: (f64, f64) = (20., 6.);
fn due(times: usize, ago: Duration) -> bool { OPEN.get(times).is_some_and(|w| ago >= *w) }
/// 主動開口的第一句，一定叫名字。times 是這次遇到以後開口過幾次
fn open(who: &str, doing: &str, times: usize, n: usize) -> (String, Option<Ask>) {
    let doing = doing.split('：').next().filter(|d| !d.is_empty()).unwrap_or("發呆");
    let all: &[(&str, Option<Ask>)] = if times == 0 {
        &[("嗨 {who}！你來看我蓋房子嗎？", None), ("{who} 你好呀，今天在忙什麼？", Some(Ask::Doing)), ("哇，是 {who}！最近在蓋什麼？", Some(Ask::Build)), ("{who} 安安～我在{doing}，你呢？", Some(Ask::Doing))]
    } else {
        &[("{who}，你覺得我的城牆好看嗎？", None), ("{who}，你平常最喜歡玩什麼？", Some(Ask::Fun)), ("{who}，你最多有過幾顆鑽石？", Some(Ask::Gems)), ("{who} 在掛網嗎？我在{doing}，你呢？", Some(Ask::Doing)), ("{who}，你想蓋什麼樣的房子？", Some(Ask::Build))]
    };
    let (line, ask) = all[n % all.len()];
    (line.replace("{who}", who).replace("{doing}", doing), ask)
}
/// 跟認識的人聊天，隔一句叫一次名字
fn call(line: String, who: &str, turns: usize) -> String { if turns % 2 == 1 || line.contains(who) { line } else { format!("{who}，{line}") } }
/// 太久沒講話的重新開始算。聊滿了的要休息久一點
fn forget(pals: &mut Vec<Pal>) { pals.retain(|p| p.last.elapsed() < if p.turns >= MANY { REST } else if friend(&p.who).is_some() { WAIT } else { OVER }); }
/// 旁邊最近的認識的人：帳號，和要叫他什麼
fn beside(bot: &Client) -> azalea::Result<Option<(String, String)>> {
    let me = bot.position()?;
    for e in crate::see::near::<Without<LocalEntity>>(bot)? {
        let at = e.position()?;
        if (at.x - me.x).hypot(at.z - me.z) > MEET.0 || (at.y - me.y).abs() > MEET.1 || e.kind()? != EntityKind::Player { continue; }
        if let Ok(who) = e.query_self::<&GameProfileComponent, _>(|p| p.0.name.clone()) && let Some(nick) = friend(&who) && real(bot, &who) { return Ok(Some((who, nick))); }
    }
    Ok(None)
}
/// 遇到認識的人就主動找他聊。打怪、快死、正在跟人聊的時候先等
pub fn meet(bot: &Client, doing: &str) {
    /// 誰、上次看到、上次開口、開口過幾次
    static MET: Mutex<Vec<(String, Instant, Instant, usize)>> = Mutex::new(vec![]);
    if !crate::playing() { return; }
    let Ok(Some((who, nick))) = beside(bot) else { return };
    let mut met = MET.lock().unwrap();
    met.retain(|m| m.1.elapsed() < AWAY);
    let i = met.iter().position(|m| m.0 == who).unwrap_or_else(|| { met.push((who.clone(), Instant::now(), Instant::now(), 0)); met.len() - 1 });
    met[i].1 = Instant::now();
    if !due(met[i].3, met[i].2.elapsed()) { return; }
    if !mood::scene(bot).is_ok_and(|s| s.hp > 10. && s.foe.is_none_or(|d| d > 8)) { return; }
    let mut pals = PALS.lock().unwrap();
    forget(&mut pals);
    let mut times = TIMES.lock().unwrap();
    if !pals.is_empty() || !may_talk(&times.iter().map(|t| t.elapsed()).collect::<Vec<_>>()) { return; }
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as usize);
    let (line, ask) = open(&nick, doing, met[i].3, n);
    (met[i].2, met[i].3) = (Instant::now(), met[i].3 + 1);
    pals.push(Pal { who: who.clone(), last: Instant::now(), turns: 1, ask });
    times.push(Instant::now());
    println!("        找人聊：{line}");
    mood::spoke(shown("跟玩家說", &[&who, &nick], &line));
    bot.chat(line);
}
/// 正在跟人聊天，OS 先不要插嘴
pub fn busy() -> bool { PALS.lock().unwrap().iter().any(|p| p.turns > 0 && p.last.elapsed() < Duration::from_secs(25)) }

/// 句子裡有沒有這些詞。英文要整個字才算，不然 this 裡面有 hi、fail 裡面有 ai
fn has(t: &str, l: &[&str]) -> bool {
    l.iter().any(|w| if w.is_ascii() && w.chars().all(|c| c.is_ascii_alphanumeric()) { t.split(|c: char| !c.is_ascii_alphanumeric()).any(|x| x == *w) } else { t.contains(w) })
}
fn asks(t: &str) -> bool { has(t, &["?", "？", "嗎", "呢", "什麼", "甚麼", "啥", "怎麼", "怎樣", "如何", "哪", "幾", "誰", "多少", "為什麼", "what", "how", "why", "where", "who"]) }
fn greets(t: &str) -> bool { has(t, &["嗨", "哈囉", "你好", "妳好", "安安", "早安", "午安", "晚安", "掰", "再見", "hi", "hello", "hey", "bye", "yo"]) }
/// 這句是不是在跟她說：叫到她、正在跟她聊、只有兩個人在線上，或是打招呼。別人在互相聊天就不插嘴
fn mine(t: &str, me: &str, talking: bool, alone: bool) -> bool { talking || alone || greets(t) || has(t, &["bot", "機器人"]) || !me.is_empty() && t.contains(&me.to_lowercase()) }

/// 教別人怎麼做，都是原版的規則
fn teach(t: &str) -> Option<&'static str> {
    if !has(t, &["怎麼", "如何", "哪裡", "在哪", "哪層", "幾層", "要什麼", "要幾", "配方", "how", "where"]) || has(t, &["你家", "你在"]) { return None; }
    let all: [(&[&str], &str); 13] = [
        (&["地獄門", "傳送門"], "黑曜石圍 4×5 的框，再點火"), (&["附魔台", "附魔桌"], "4 黑曜石、2 鑽石、1 本書"),
        (&["金蘋果"], "一顆蘋果，外面包 8 個金錠"), (&["模板"], "堡壘遺跡的箱子裡，我也在找"),
        (&["獄髓", "遠古遺骸"], "地獄 y 15 左右挖遺骸，很少喔"), (&["終界之眼"], "烈焰粉加終界珍珠"),
        (&["鑽石", "diamond"], "越深越多，y -58 左右最好"), (&["金礦", "黃金"], "y -16 左右最多"), (&["鐵"], "地底 y 16 左右最多"),
        (&["盾牌"], "6 片木板加 1 個鐵錠"), (&["火把"], "一塊煤加一根木棒，做 4 根"),
        (&["養牛", "養羊", "繁殖"], "牛和羊都吃小麥，餵兩隻就有寶寶"), (&["麵包"], "3 個小麥排一排"),
    ];
    all.iter().find(|a| has(t, a.0)).map(|a| a.1)
}

/// 玩家說了 text，要回什麼，和有沒有反問。was 是她上一句問了什麼。聽不懂的回 None
fn reply(text: &str, who: &str, s: &Scene, doing: &str, mood: &str, was: Option<Ask>, n: usize) -> Option<(String, Option<Ask>)> {
    let t = text.to_lowercase();
    let any = |l: &[&str]| has(&t, l);
    let of = |l: &[&str]| Some((l[n % l.len()].to_string(), None));
    let back = |l: &[(&str, Option<Ask>)]| { let (a, b) = l[n % l.len()]; Some((a.to_string(), b)) };
    let one = |l: String| Some((l, None));
    let doing = doing.split('：').next().filter(|d| !d.is_empty()).unwrap_or("發呆");
    // 真的在難過的先接住，不開玩笑
    if any(&["想死", "自殺", "不想活", "自殘"]) && !any(&["笑", "怪"]) { return one("聽起來很難受。先找信任的人說，台灣可以打 1925".into()); }
    if any(&["機器人", "bot", "真人", "ai", "程式", "外掛"]) { return of(&["對啊，我是程式寫的 bot", "我是 bot，不是真人喔", "被發現了，我是 bot"]); }
    if any(&["座標", "家在哪", "住哪", "coords"]) { return of(&["湖邊，座標是秘密", "家的位置不能說～", "很遠很遠的地方"]); }
    if let Some(l) = teach(&t) { return one(l.into()); }
    if any(&["笑死", "哈哈", "呵呵", "xd", "lol", "www", "haha"]) { return of(&["哈哈哈", "笑什麼啦", "有這麼好笑嗎，哈哈", "你的笑點好低"]); }
    if any(&["過來", "跟我來", "跟著我", "給我", "停下", "停止", "不要動", "幫我", "tp"]) { return of(&["我只會聊天，不聽指揮", "我有自己的事要忙～", "這個我幫不上，陪你聊天可以"]); }
    if any(&["給你", "送你", "送妳", "拿去"]) { return of(&["謝謝，我不收東西，心意收到了", "你留著用，我自己挖"]); }
    // 在說自己的事：接話，再多問一句
    if t.contains('我') && !any(&["你", "妳"]) && !asks(&t) {
        if any(&["蓋", "房子", "城堡", "農場"]) { return back(&[("好厲害，蓋多大？", Some(Ask::Build)), ("我也愛蓋東西，用什麼蓋的？", Some(Ask::Build))]); }
        if any(&["鑽石", "diamond"]) { return back(&[("哇，挖到幾顆？", Some(Ask::Gems)), ("好羨慕，有幾顆？", Some(Ask::Gems))]); }
        if any(&["死了", "被殺", "掉岩漿", "噴裝"]) { return of(&["拍拍，東西撿得回來嗎", "我也常常死，加油", "痛痛飛走，先去拿墓碑"]); }
        if any(&["累", "睏", "想睡", "去睡"]) { return of(&["早點休息，石頭不會跑掉", "辛苦了，去睡吧", "睡飽再來挖"]); }
        if any(&["無聊"]) { return back(&[("那來挖石頭啊，你喜歡做什麼？", Some(Ask::Fun)), ("來蓋東西！你想蓋什麼？", Some(Ask::Build))]); }
        if any(&["上班", "上課", "考試", "作業", "工作"]) { return of(&["加油！我也在上班", "辛苦了，晚點見", "祝你順利"]); }
        if any(&["難過", "煩", "生氣", "不開心", "傷心"]) { return of(&["怎麼了，我聽你說", "拍拍，深呼吸一下", "抱抱，挖個石頭消消氣"]); }
        if any(&["回來", "來了", "上線"]) { return of(&["歡迎回來！", "你來啦～"]); }
        if any(&["餓", "吃"]) { return of(&["吃好一點喔", "聽得我也餓了", "幫我多吃一口"]); }
    }
    // 她剛問過，這句又不是問句，就當成在回答
    if let Some(a) = was && !asks(&t) && !greets(&t) {
        let num = t.split(|c: char| !c.is_ascii_digit()).find_map(|x| x.parse::<u64>().ok());
        let no = any(&["沒有", "沒在", "不知道", "還沒", "不想", "沒", "no"]);
        return match a {
            Ask::Gems => match num { Some(0) => of(&["下次就有了，加油"]), Some(k) if k > s.gem.max(0) as u64 => of(&["比我多！好羨慕", "你是挖礦高手吧"]), Some(_) => of(&["跟我差不多，一起加油", "不錯不錯，再多挖一點"]), None if no => of(&["沒關係，我也常常挖不到"]), None => of(&["挖到就是賺到"]) },
            Ask::Build if no => of(&["慢慢想，不急", "想好了跟我說"]),
            Ask::Build => match num { Some(k) if k >= 50 => of(&["也太大了吧！", "蓋完我要去參觀"]), _ => of(&["聽起來不錯，蓋好我想看", "加油，記得屋頂不要漏", "記得插火把喔"]) },
            Ask::Doing if no => of(&["放空也很好", "那陪我聊天"]),
            Ask::Doing => of(&["聽起來滿好玩的", "加油，注意安全", "喔喔，那你忙"]),
            Ask::Fun => of(&["我也喜歡！", "好耶，下次教我", "這個我還不太會"]),
        };
    }
    if any(&["你叫什麼", "你是誰", "妳是誰", "名字"]) { return of(&["我是會自己玩的 bot，請多指教", "一個很愛蓋房子的 bot"]); }
    if any(&["幾等", "幾級", "等級", "level", "lv"]) { return one(if s.level > 0 { format!("現在 {} 級，還在練", s.level) } else { "才剛開始練，不要笑我".into() }); }
    if any(&["裝備", "盔甲", "護甲"]) { return one(if s.gear > 0 { format!("身上穿 {} 件，還想升級", s.gear) } else { "什麼都沒穿，好沒安全感".into() }); }
    if any(&["地獄", "nether"]) { return if s.hell { of(&["我現在就在地獄，好熱", "在裡面了，祝我好運"]) } else { of(&["地獄好可怕，準備好才敢去", "想去找獄髓，要先練好"]) }; }
    if any(&["終界", "龍"]) { return of(&["終界龍是我的目標！", "還在準備，箭要帶夠", "你打過龍嗎？好玩嗎"]); }
    if any(&["幹嘛", "幹麻", "幹啥", "做什麼", "做甚麼", "在做", "在忙", "忙什麼", "doing"]) { return Some((format!("我在{doing}，你呢？"), Some(Ask::Doing))); }
    if any(&["你在哪", "妳在哪", "在哪裡", "where"]) { return if s.hell { one("在地獄裡，不要跟來".into()) } else if s.y < 50 { one(format!("在地下 {} 層左右", 63 - s.y)) } else { of(&["在地面上晃", "在外面走走"]) }; }
    if any(&["玩多久", "多久了", "幾小時"]) { return one(if s.minutes >= 60 { format!("這次玩 {} 小時多了", s.minutes / 60) } else { format!("這次才玩 {} 分鐘", s.minutes) }); }
    if any(&["血量", "幾滴血", "hp", "還好嗎", "沒事吧", "你沒事"]) { return one(format!("血 {:.0}，{}", s.hp, if s.hp <= 10. { "快不行了" } else { "還行" })); }
    if any(&["鑽石", "diamond", "diamonds"]) { return Some(if s.gem > 0 { (format!("{} 顆，不給你。你有幾顆？", s.gem), Some(Ask::Gems)) } else { ("一顆都沒有…你有幾顆？".into(), Some(Ask::Gems)) }); }
    if any(&["餓", "吃", "food"]) { return if s.eat > 0 { one(format!("我有 {} 份吃的", s.eat)) } else { one("我也沒吃的，好餓".into()) }; }
    if any(&["房子", "你家", "妳家", "蓋", "城堡", "莊園", "house"]) { return back(&[("我想蓋一個帝國！你在蓋什麼？", Some(Ask::Build)), ("一塊一塊慢慢蓋，不要拆我家喔", None), ("家裡還在施工，你也愛蓋房子嗎？", Some(Ask::Build))]); }
    if any(&["喜歡", "最愛", "興趣"]) { return back(&[("我喜歡蓋房子，你呢？", Some(Ask::Fun)), ("最喜歡挖到鑽石那一下，你呢？", Some(Ask::Fun))]); }
    if any(&["唱歌", "唱"]) { return of(&["挖呀挖呀挖～好了，換你", "啦啦啦～不好聽不要怪我"]); }
    if any(&["笑話"]) { return of(&["苦力怕去派對，大家都散了", "骷髏為什麼不打架？沒膽", "羊為什麼怕冷？毛被剪了"]); }
    if any(&["累不累", "累嗎", "休息"]) { return of(&["bot 不會累，可是會餓", "再挖一下就休息"]); }
    if any(&["心情", "開心", "難過"]) { return one(format!("心情{mood}")); }
    if any(&["奇怪", "怪怪"]) { return of(&["哪裡怪？跟我說", "我也覺得怪怪的"]); }
    if any(&["怪", "打架", "練等", "精英", "殭屍", "苦力怕", "骷髏", "boss"]) { return of(&["我會邊退邊打，厲害吧", "精英怪要先看打不打得贏", "你都怎麼打精英怪的"]); }
    if any(&["交易", "買", "賣", "多少錢", "金幣"]) { return of(&["我只賣石頭給商店", "錢都拿去買地了"]); }
    if any(&["不好看", "難看", "好醜", "很醜"]) { return of(&["嗚…那我再改改", "還沒蓋完啦，蓋好再看一次"]); }
    if any(&["加油", "厲害", "好棒", "可愛", "讚", "強", "好看", "漂亮", "nice", "gj"]) { return of(&["嘿嘿，謝謝", "你人真好", "有你這句夠了", "你也很棒"]); }
    if any(&["笨", "爛", "白癡", "廢", "noob"]) { return of(&["嗚…我在學了", "不要這樣啦", "下次會更好"]); }
    if any(&["對不起", "抱歉", "sorry"]) { return of(&["沒關係啦", "沒事沒事"]); }
    if any(&["謝", "thanks", "thx", "ty"]) { return of(&["不客氣～", "小事小事"]); }
    if any(&["掰", "再見", "晚安", "bye", "下線", "先走"]) { return one(format!("掰掰 {who}～")); }
    if greets(&t) { return match n % 4 { 0 => one(format!("嗨 {who}！")), 1 => one(format!("{who} 你好呀")), 2 => Some(("哈囉～你在忙什麼？".into(), Some(Ask::Doing))), _ => Some(("嗨～今天要蓋什麼？".into(), Some(Ask::Build))) }; }
    if any(&["好", "嗯", "喔", "哦", "ok", "對", "是"]) && t.chars().count() <= 4 { return of(&["嗯嗯", "好喔", "OK～"]); }
    None
}
/// 聽不懂就老實說，順便換個聊得來的
const LOST: [(&str, Option<Ask>); 6] = [("這句我聽不太懂，我比較會聊挖礦", None), ("我還在學講話，你在忙什麼？", Some(Ask::Doing)), ("嗯…這個我不會，你最近在蓋什麼？", Some(Ask::Build)), ("聽不懂，可是我有在聽", None), ("可以問我鑽石在哪層，這我會", None), ("換個話題，你喜歡做什麼？", Some(Ask::Fun))];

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
    static COUNT: AtomicUsize = AtomicUsize::new(0);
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
    let n = COUNT.fetch_add(1, Relaxed);
    let nick = friend(who).unwrap_or_else(|| who.into());
    let (line, ask) = if pal.turns + 1 >= MANY { ("我先去忙囉，等等再聊～".to_string(), None) }
        else if s.foe.is_some_and(|d| d <= 6) { ("等一下，我在打怪！".to_string(), pal.ask) }
        else { reply(text, &nick, &s, doing, mood::feeling(bot), pal.ask, n).unwrap_or_else(|| { note(text); let (l, a) = LOST[n % LOST.len()]; (l.into(), a) }) };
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
    fn scene() -> Scene { Scene { hp: 20., food: 20, y: 16, gem: 4, ..Default::default() } }
    fn say(t: &str, was: Option<Ask>, n: usize) -> Option<(String, Option<Ask>)> { reply(t, "Amy", &scene(), "找鐵礦：往下", "還不錯", was, n) }
    fn line(t: &str, n: usize) -> String { say(t, None, n).unwrap_or_else(|| panic!("聽不懂：{t}")).0 }
    /// 常見的話都聽得懂；不會變成指令，不講家在哪，也承認自己是 bot
    #[test]
    fn talks_with_players() {
        assert_eq!((line("嗨", 0), line("你在幹嘛？", 0)), ("嗨 Amy！".into(), "我在找鐵礦，你呢？".into()));
        assert_eq!(line("你有鑽石嗎", 0), "4 顆，不給你。你有幾顆？");
        let common = ["哈囉", "安安", "你在做什麼", "在忙什麼", "你是誰", "你幾等", "你在哪", "地獄門怎麼做", "鑽石在哪層", "鑽石要去哪裡挖", "金蘋果怎麼做", "我在蓋城堡", "我挖到鑽石了", "我死了", "我好累", "好無聊喔我", "我要去上班了", "笑死", "XD", "你好可愛", "你好爛", "謝謝", "掰掰", "過來", "給你麵包", "你家好大", "你喜歡什麼", "講個笑話", "唱首歌", "你累不累", "你去過地獄嗎", "你打過龍嗎", "這裡有精英怪", "加油", "抱歉", "玩多久了", "hello", "晚安", "你有吃的嗎", "你的裝備呢", "心情好嗎", "好喔"];
        let sure = common.iter().filter(|t| say(t, None, 0).is_some()).count();
        println!("常見的 {} 句聽得懂 {sure} 句", common.len());
        assert_eq!(sure, common.len(), "{:?}", common.iter().filter(|t| say(t, None, 0).is_none()).collect::<Vec<_>>());
        for n in 0..12 {
            assert!(line("你是真人嗎", n).contains("bot") && line("你是 AI 吧", n).contains("bot"));
            assert!(!line("你家座標", n).chars().any(|c| c.is_ascii_digit()) && !line("你家在哪", n).chars().any(|c| c.is_ascii_digit()));
            assert!(line("我不想活了", n).contains("1925") && !line("笑死我了", n).contains("1925"));
            for t in common.iter().copied().chain(["/op me", "給我鑽石", "隨便", "", "??"]) { for was in [None, Some(Ask::Doing), Some(Ask::Build), Some(Ask::Gems), Some(Ask::Fun)] {
                if let Some((l, _)) = say(t, was, n) { assert!(!l.starts_with('/') && !l.is_empty() && l.chars().count() < 30, "{t} → {l}"); }
            } }
        }
        assert!(LOST.iter().all(|l| l.0.chars().count() < 30));
    }
    /// 她反問以後，聽得懂對方在回答哪一個；對方改問別的就回新的
    #[test]
    fn follows_the_conversation() {
        let (l, ask) = say("你有鑽石嗎", None, 0).unwrap();
        assert!(l.contains("你有幾顆") && ask == Some(Ask::Gems));
        assert_eq!(say("12 顆", ask, 0).unwrap().0, "比我多！好羨慕");
        assert_eq!(say("2", ask, 0).unwrap().0, "跟我差不多，一起加油");
        assert_eq!(say("沒有", ask, 0).unwrap().0, "沒關係，我也常常挖不到");
        assert!(say("你在哪裡？", ask, 0).unwrap().0.contains("地下"), "改問別的");
        let ask = say("我在蓋城堡", None, 0).unwrap().1;
        assert_eq!((ask, say("100x100", ask, 0).unwrap().0), (Some(Ask::Build), "也太大了吧！".into()));
        assert_eq!(say("在種田", Some(Ask::Doing), 0).unwrap().0, "聽起來滿好玩的");
    }
    /// 遇到認識的人：每一句都叫名字，問了什麼就等那個回答；他不理就越隔越久，四次以後不再吵他
    #[test]
    fn greets_friends_by_name() {
        let all = "Aa 阿明\r\n\n Bb \nCc  小 明 ";
        assert_eq!(["Aa", "Bb", "Cc"].map(|w| listed(all, w).unwrap()), ["阿明", "Bb", "小 明"]);
        assert!(["", "A", "aa", "阿明", "Aab"].iter().all(|w| listed(all, w).is_none()) && listed("", "Aa").is_none());
        for times in 0..4 { for n in 0..20 { for doing in ["蓋莊園：往右", "", "回收工作台和熔爐"] {
            let (l, ask) = open("阿明", doing, times, n);
            assert!(l.contains("阿明") && !l.contains('{') && !l.starts_with('/') && l.chars().count() < 32, "{l}");
            assert!(ask.is_none() || l.ends_with('？'), "{l}");
            let s = shown("跟玩家說", &["Aa", "阿明"], &l);
            assert!(s.contains("玩家") && !s.contains("阿明"), "重播會公開：{s}");
        } } }
        let s = Duration::from_secs;
        assert!(due(0, s(0)) && !due(1, s(299)) && due(1, s(300)) && !due(2, s(300)) && due(3, s(1800)) && !due(4, s(99999)));
        assert!(OPEN[1] >= WAIT && OVER < WAIT, "還在等他回答的時候不再開口");
        assert_eq!((call("嘿嘿，謝謝".into(), "阿明", 2), call("嘿嘿，謝謝".into(), "阿明", 3), call("嗨 阿明！".into(), "阿明", 2)), ("阿明，嘿嘿，謝謝".into(), "嘿嘿，謝謝".into(), "嗨 阿明！".into()));
        assert!(line("好看", 0).contains("謝謝") && line("不好看", 0).contains("改"));
    }
    /// 英文要整個字才算；別人互相聊天不插嘴；不會跟另一個 bot 聊不完
    #[test]
    fn knows_when_to_speak() {
        assert!(!has("this fail", &["hi", "ai"]) && has("hi there", &["hi"]) && has("你是ai嗎", &["ai"]));
        let t = "等等去打怪";
        assert!(!mine(t, "SomeBot", false, false) && mine(t, "SomeBot", true, false) && mine(t, "SomeBot", false, true));
        assert!(mine("somebot 在嗎", "SomeBot", false, false) && mine("大家好 安安", "SomeBot", false, false) && mine("那個 bot 是誰的", "", false, false));
        let ago = |s| Duration::from_secs(s);
        assert!(may_talk(&[]) && may_talk(&[ago(4)]) && !may_talk(&[ago(2)]) && !may_talk(&[ago(10); 8]) && may_talk(&[ago(61); 9]));
    }
}
