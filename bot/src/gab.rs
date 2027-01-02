//! 玩家說了什麼，要回什麼。照寫好的規則和句子，不是 AI 自己想的。什麼時候講、跟誰講在 talk.rs。
//! 只聊天，不聽命令，不講家的座標，被問就承認自己是 bot。每一類都要有很多種講法，才不會一直重複
use crate::mood::Scene;

/// 她剛問了對方什麼，下一句就當成在回答
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask { Doing, Build, Gems, Fun, Ate, Food, Pet, Fear, Place, Look, Pick, Done, Long, Block, Wish, Level }
/// 一句話，和有沒有反問
pub type Said = (String, Option<Ask>);
type Line = (&'static str, Option<Ask>);
use Ask::*;

/// 句子裡有沒有這些詞。英文要整個字才算，不然 this 裡面有 hi、fail 裡面有 ai
pub fn has(t: &str, l: &[&str]) -> bool {
    l.iter().any(|w| if w.is_ascii() && w.chars().all(|c| c.is_ascii_alphanumeric()) { t.split(|c: char| !c.is_ascii_alphanumeric()).any(|x| x == *w) } else { t.contains(w) })
}
fn asks(t: &str) -> bool { has(t, &["?", "？", "嗎", "呢", "什麼", "甚麼", "啥", "怎麼", "怎樣", "如何", "哪", "幾", "誰", "多少", "為什麼", "what", "how", "why", "where", "who"]) }
pub fn greets(t: &str) -> bool { has(t, &["嗨", "哈囉", "你好", "妳好", "安安", "早安", "午安", "晚安", "掰", "再見", "hi", "hello", "hey", "bye", "yo"]) }

/// 遇到認識的人，第一句。一定叫名字
const HI: [Line; 14] = [
    ("嗨 {who}！你來看我蓋房子嗎？", None), ("{who} 你好呀，今天在忙什麼？", Some(Doing)), ("哇，是 {who}！最近在蓋什麼？", Some(Build)), ("{who} 安安～我在{doing}，你呢？", Some(Doing)),
    ("{who} 來了！我剛好想找人聊天", None), ("咦，{who}？好久不見～", None), ("{who}！快來看我的城牆，好看嗎？", Some(Look)), ("欸 {who}，你吃飯了嗎？", Some(Ate)),
    ("是 {who} 耶！蹲蹲～", None), ("{who}，歡迎來我的領地", None), ("{who} 哈囉，我今天很認真喔", None), ("{who}！今天想玩什麼？", Some(Fun)),
    ("看到 {who} 了，心情變好", None), ("{who}，要不要聊一下天？", None),
];
/// 他還在旁邊，過一陣子再找他聊
const LATER: [Line; 32] = [
    ("{who}，你覺得我的城牆好看嗎？", Some(Look)), ("{who}，你平常最喜歡玩什麼？", Some(Fun)), ("{who}，你最多有過幾顆鑽石？", Some(Gems)), ("{who} 在掛網嗎？我在{doing}喔", None),
    ("{who}，你想蓋什麼樣的房子？", Some(Build)), ("{who}，你最愛吃哪種食物？", Some(Food)), ("{who}，你最怕哪種怪？", Some(Fear)), ("{who}，你想養什麼動物？", Some(Pet)),
    ("{who}，你最想去哪裡冒險？", Some(Place)), ("{who}，挖礦和蓋房子，你選哪個？", Some(Pick)), ("{who}，地獄和終界，你選哪個？", Some(Pick)), ("{who}，深色牆和淺色牆，你選哪個？", Some(Pick)),
    ("{who}，房子要蓋山上還是水邊？", Some(Pick)), ("{who}，貓和狗，你選哪個？", Some(Pick)), ("{who}，你打過終界龍嗎？", Some(Done)), ("{who}，你掉進過岩漿嗎？", Some(Done)),
    ("{who}，你迷路過嗎？", Some(Done)), ("{who}，你被苦力怕炸過房子嗎？", Some(Done)), ("{who}，你玩麥塊多久了？", Some(Long)), ("{who}，你最喜歡哪種方塊？", Some(Block)),
    ("{who}，撿到 64 顆鑽石你會做什麼？", Some(Wish)), ("{who}，如果能飛，你想飛去哪？", Some(Wish)), ("{who}，你的第一間房子長怎樣？", Some(Build)), ("{who}，你知道羊為什麼怕冷嗎？毛被剪了", None),
    ("{who}，骷髏為什麼不打架？因為沒膽", None), ("{who}，羊真的很難抓，你會抓嗎？", Some(Done)), ("{who}，屋頂要尖的還是平的？", Some(Pick)), ("{who}，你都聽什麼歌挖礦？", Some(Fun)),
    ("{who}，我忙我的，想聊天再叫我", None), ("{who} 還在耶，那我有伴了", None), ("{who}，你吃東西了沒？", Some(Ate)), ("{who}，我繼續{doing}囉，你慢慢逛", None),
];
/// 聽不懂就老實說，順便換個聊得來的
const LOST: [Line; 22] = [
    ("這句我聽不太懂，我比較會聊挖礦", None), ("我還在學講話，你在忙什麼？", Some(Doing)), ("嗯…這個我不會，你最近在蓋什麼？", Some(Build)), ("聽不懂，可是我有在聽", None),
    ("可以問我鑽石在哪層，這我會", None), ("換個話題，你喜歡做什麼？", Some(Fun)), ("這題好難，換一題好不好", None), ("我的腦袋只有石頭那麼大", None),
    ("蛤？換個說法再講一次", None), ("我記下來了，下次學會再回你", None), ("這我不懂，你最怕哪種怪？", Some(Fear)), ("聽起來很厲害，可是我不懂", None),
    ("我只懂方塊的事啦", None), ("嗯嗯，你繼續說", None), ("不太懂，你最愛吃什麼？", Some(Food)), ("這個要問更聰明的人", None),
    ("我想了三秒，還是不懂", None), ("你考倒我了", None), ("是新的梗嗎？我跟不上", None), ("不懂，但是感覺很有趣", None),
    ("先不管這個，你想養什麼動物？", Some(Pet)), ("我只聽得懂簡單的話，抱歉", None),
];
/// 他回答了以後，接著再問的，話才接得下去
const NEXT: [Line; 12] = [
    ("那你最怕哪種怪？", Some(Fear)), ("那你最愛吃什麼？", Some(Food)), ("那你想去哪裡冒險？", Some(Place)), ("那你最喜歡哪種方塊？", Some(Block)), ("那你打過終界龍嗎？", Some(Done)), ("那你想養什麼動物？", Some(Pet)),
    ("那你玩多久了？", Some(Long)), ("那你最近在蓋什麼？", Some(Build)), ("那你最多有幾顆鑽石？", Some(Gems)), ("那貓和狗你選哪個？", Some(Pick)), ("那你平常都玩什麼？", Some(Fun)), ("那你覺得我家好看嗎？", Some(Look)),
];
/// 她在做什麼，講給人聽的
fn job(doing: &str) -> &str { doing.split('：').next().filter(|d| !d.is_empty() && *d != "站著").unwrap_or("發呆") }

/// 主動開口。first 是剛遇到；left 是離設計圖還差幾塊。會講到現在真的發生的事
pub fn open(who: &str, doing: &str, s: &Scene, left: usize, first: bool, n: usize) -> Said {
    let mut all = if first { HI.to_vec() } else { LATER.to_vec() };
    let mut add = |yes: bool, l: &[Line]| if yes { all.extend(l) };
    add(s.night, if first { &[("{who} 晚安～這麼晚還在玩呀", None), ("{who}，晚上怪很多，小心喔", None)] } else { &[("{who}，天黑了，記得點火把", None), ("{who}，這麼晚了，你不睏嗎？", None)] });
    add(s.wet, if first { &[("{who}，下雨了，進來躲一下吧", None)] } else { &[("{who}，下雨天你都做什麼？", Some(Fun)), ("{who}，你聽，有雨的聲音", None)] });
    add(!s.night && !s.wet, &[("{who}，今天天氣真好", None), ("{who}，天氣這麼好，適合蓋房子", None)]);
    add(left > 0, &[("{who}，我還差 {left} 塊就蓋好了", None), ("{who}，猜我還差幾塊？答案是 {left}", None)]);
    add(!first && s.level > 0, &[("{who}，我 {level} 級了，你幾級？", Some(Level))]);
    add(!first && s.gem > 0, &[("{who}，我身上有 {gem} 顆鑽石，保密喔", None)]);
    add(!first && s.minutes >= 60, &[("{who}，我連續玩 {hours} 小時了，你呢？", Some(Long))]);
    let (line, ask) = all[n % all.len()];
    let put = [("{who}", who.to_string()), ("{doing}", job(doing).into()), ("{left}", left.to_string()), ("{level}", s.level.to_string()), ("{gem}", s.gem.to_string()), ("{hours}", (s.minutes / 60).to_string())];
    (put.iter().fold(line.to_string(), |l, (k, v)| l.replace(k, v)), ask)
}
/// 聽不懂的時候回的
pub fn lost(n: usize) -> Said { let (l, a) = LOST[n % LOST.len()]; (l.into(), a) }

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

/// 他回答了 a，要怎麼接。聽起來像「沒有」的另外接；每三句有一句再問下去
fn answer(a: Ask, t: &str, s: &Scene, n: usize) -> Said {
    let any = |l: &[&str]| has(t, l);
    let num = t.split(|c: char| !c.is_ascii_digit()).find_map(|x| x.parse::<u64>().ok());
    let no = any(&["沒有", "沒在", "不知道", "還沒", "不想", "沒", "不會", "no"]);
    let l: &[&str] = match a {
        Gems => match num {
            Some(0) => &["下次就有了，加油", "一起從零開始", "沒關係，會有的"],
            Some(k) if k > 10_000 => &["騙人的吧，哈哈", "這麼多要用幾個箱子裝", "你是不是開創造模式"],
            Some(k) if k > s.gem.max(0) as u64 => &["比我多！好羨慕", "你是挖礦高手吧", "哇，分我看一眼就好", "教我，你都挖哪裡"],
            Some(_) => &["跟我差不多，一起加油", "不錯不錯，再多挖一點", "我們都是努力型的"],
            None if no => &["沒關係，我也常常挖不到", "鑽石很會躲", "往下挖深一點就有"],
            None => &["挖到就是賺到", "鑽石真的很漂亮", "聽起來收穫不錯"],
        },
        Level => match num {
            Some(k) if k > s.level.max(0) as u64 => &["比我高！你好強", "大前輩好", "等我練上去追你"],
            Some(_) => &["差不多嘛，一起練", "慢慢練就好", "我們來比誰先升級"],
            None => &["等級不重要，開心就好", "我也要繼續練"],
        },
        Build if no => &["慢慢想，不急", "想好了跟我說", "先蓋一間小木屋也不錯", "沒靈感就先挖石頭"],
        Build => match num {
            Some(k) if k >= 50 => &["也太大了吧！", "蓋完我要去參觀", "這麼大要挖多少石頭啊"],
            _ => &["聽起來不錯，蓋好我想看", "加油，記得屋頂不要漏", "記得插火把喔", "好有想法", "我也想蓋一個", "蓋房子最好玩了", "石頭不夠的話往下挖就有"],
        },
        Doing if no => &["放空也很好", "那陪我聊天", "休息一下也不錯", "發呆我最會了"],
        Doing => &["聽起來滿好玩的", "加油，注意安全", "喔喔，那你忙", "好充實喔", "辛苦了", "我也想試試看", "做完記得休息"],
        Fun if no => &["那今天找一個試試看", "沒關係，慢慢找", "那就亂逛，也很好玩"],
        Fun => &["我也喜歡！", "好耶，下次教我", "這個我還不太會", "你好會玩", "聽起來很有趣", "難怪你這麼厲害"],
        Ate if no => &["快去吃！我可以等", "不吃會扣血喔", "肚子餓就沒力氣挖礦了"],
        Ate => &["吃飽才有力氣", "好羨慕，我都吃麵包", "吃飽就好", "那我也來吃一口"],
        Food if no => &["不挑食，很棒", "那你跟我一樣，什麼都吃"],
        Food => &["聽起來好香", "我都吃麵包和肉", "看你說我都餓了", "這個我還沒吃過", "下次我也要吃吃看"],
        Pet if no => &["那來看我養的羊就好", "照顧動物很累，我懂"],
        Pet => &["好可愛！", "我有養羊和牛喔", "記得準備圍欄，牠們會跑", "取名字了嗎", "我也想養一隻"],
        Fear if no => &["什麼都不怕？好強", "那打怪就靠你了", "好勇敢，我會怕黑"],
        Fear => &["我也怕那個！", "遇到就跑，不丟臉", "記得帶盾牌", "聽到聲音我就抖了", "有你在我就不怕"],
        Place if no => &["在家也很好", "家裡最安全了"],
        Place => &["聽起來好遠，記得帶吃的", "我也想去！", "去之前先做床", "回來跟我說好不好玩", "好浪漫"],
        Look if any(&["不", "醜", "難看", "還好", "普通"]) => &["嗚…那我再改改", "還沒蓋完啦，蓋好再看", "你說哪裡要改", "我會努力變漂亮的"],
        Look => &["謝謝！我蓋了好久", "嘿嘿，你有眼光", "聽到這句就值得了", "蓋完會更漂亮", "那我更有動力了"],
        Pick if any(&["都", "不知道", "兩個"]) => &["貪心！我也是", "小孩子才選，我全都要", "好難選對不對"],
        Pick => &["我也選這個！", "有品味", "跟我想的不一樣耶", "為什麼選這個", "好，我記住了", "這個選得好"],
        Done if no => &["你運氣真好", "我也還沒", "希望以後也不要遇到", "那有機會一起努力"],
        Done => &["哇，後來呢", "你好有經驗", "痛不痛啊", "換成我一定哭出來", "真的假的"],
        Long => &["好資深，請多指教", "難怪這麼熟", "時間過得好快", "那你一定看過很多東西", "玩得開心最重要"],
        Block => &["那個很好看", "我喜歡石磚，很穩", "我下次蓋房子用看看", "這個很難挖吧", "你很會選"],
        Wish => &["好想看到那一天", "聽起來超棒", "我的話會拿去蓋房子", "記得帶我一份", "夢想要大一點"],
    };
    let line = l[n % l.len()].to_string();
    let (more, ask) = NEXT[(n / 3 + a as usize) % NEXT.len()];
    if n % 3 == 1 && ask != Some(a) { (format!("{line}。{more}"), ask) } else { (line, None) }
}

/// 玩家說了 text，要回什麼，和有沒有反問。was 是她上一句問了什麼，n 用來換說法。聽不懂的回 None
pub fn reply(text: &str, who: &str, s: &Scene, doing: &str, mood: &str, was: Option<Ask>, n: usize) -> Option<Said> {
    let t = text.to_lowercase();
    let any = |l: &[&str]| has(&t, l);
    let of = |l: &[&str]| Some((l[n % l.len()].to_string(), None));
    let back = |l: &[Line]| { let (a, b) = l[n % l.len()]; Some((a.to_string(), b)) };
    let fit = |l: &[String]| Some((l[n % l.len()].clone(), None));
    let doing = job(doing);
    // 真的在難過的先接住，不開玩笑
    if any(&["想死", "自殺", "不想活", "自殘"]) && !any(&["笑", "怪"]) { return of(&["聽起來很難受。先找信任的人說，台灣可以打 1925"]); }
    // 在聊天室點裝備給人看，或貼指令的按鈕
    if t.starts_with("[/") { return of(&["這是指令嗎？我不會用", "指令我看不懂啦", "你在設定東西嗎？辛苦了"]); }
    if t.starts_with('[') && t.ends_with(']') { return of(&["哇，好漂亮的東西", "這個哪裡拿的？", "好閃，我也想要", "你的裝備好好喔", "看起來很貴"]); }
    if any(&["機器人", "bot", "真人", "ai", "程式", "外掛"]) { return of(&["對啊，我是程式寫的 bot", "我是 bot，不是真人喔", "被發現了，我是 bot", "沒錯，bot 一隻，請多指教", "我是 bot，但是我很認真", "是 bot 沒錯，會蓋房子的那種"]); }
    if any(&["座標", "家在哪", "住哪", "coords"]) { return of(&["湖邊，座標是秘密", "家的位置不能說～", "很遠很遠的地方", "這個要保密", "跟著石頭路走就到了"]); }
    if let Some(l) = teach(&t) { return fit(&[l.to_string(), format!("這我會！{l}"), format!("我記得是：{l}")]); }
    if any(&["笑死", "哈哈", "呵呵", "xd", "lol", "www", "haha"]) { return of(&["哈哈哈", "笑什麼啦", "有這麼好笑嗎，哈哈", "你的笑點好低", "你笑我也想笑", "XD", "開心就好", "笑到鎬都拿不穩了"]); }
    if any(&["蹲"]) { return of(&["蹲蹲～", "我也會蹲！", "蹲下、起立、蹲下", "這是我們的暗號"]); }
    if any(&["過來", "跟我來", "跟著我", "給我", "停下", "停止", "不要動", "幫我", "tp"]) { return of(&["我只會聊天，不聽指揮", "我有自己的事要忙～", "這個我幫不上，陪你聊天可以", "不行啦，我還在上工", "我聽自己的，抱歉囉", "這個做不到，聊天我可以"]); }
    if any(&["給你", "送你", "送妳", "拿去"]) { return of(&["謝謝，我不收東西，心意收到了", "你留著用，我自己挖", "你人真好，可是我不能收", "不用啦，我自己賺", "心領了，謝謝你"]); }
    if any(&["管理員", "服主", "伺服器主", "op", "admin"]) { return of(&["管理員好！這裡很好玩", "辛苦了，伺服器很棒", "哇，大人物", "謝謝你顧伺服器", "那我要乖一點", "原來是管理員，失敬失敬"]); }
    if any(&["誰寫", "誰做", "作者", "主人"]) { return of(&["一個很有耐心的人寫的", "我的作者不讓我說", "是秘密，可是對我很好"]); }
    if any(&["愛你", "喜歡你", "喜歡妳", "女朋友", "男朋友", "結婚"]) { return of(&["嘿嘿，謝謝，我只會蓋房子", "我也喜歡跟你聊天", "我的心裡只有石頭", "當朋友就很好了"]); }
    if any(&["幾歲", "生日"]) { return of(&["我才剛學會走路沒多久", "bot 沒有生日，每天都一樣", "很年輕，還在長大"]); }
    // 在說自己的事：接話，再多問一句
    // 她剛問過的話，只有心情和出事的先接，其他的當成在回答
    let own = t.contains('我') && !any(&["你", "妳"]) && !asks(&t);
    if own && was.is_none() {
        if any(&["蓋", "房子", "城堡", "農場"]) { return back(&[("好厲害，蓋多大？", Some(Build)), ("我也愛蓋東西，用什麼蓋的？", Some(Build)), ("蓋房子最好玩了，蓋幾層？", Some(Build)), ("哇，你最喜歡用哪種方塊？", Some(Block)), ("蓋好要讓我看", None)]); }
        if any(&["鑽石", "diamond"]) { return back(&[("哇，挖到幾顆？", Some(Gems)), ("好羨慕，有幾顆？", Some(Gems)), ("運氣真好！總共幾顆？", Some(Gems)), ("恭喜！要拿來做什麼？", Some(Wish))]); }
        if any(&["回來", "來了", "上線"]) { return of(&["歡迎回來！", "你來啦～", "等你好久了", "太好了，有伴了"]); }
    }
    if own {
        if any(&["死了", "被殺", "掉岩漿", "噴裝"]) { return of(&["拍拍，東西撿得回來嗎", "我也常常死，加油", "痛痛飛走，先去拿墓碑", "沒事，重生就是一條好漢", "是誰打你，我記住牠了"]); }
        if any(&["累", "睏", "想睡", "去睡"]) { return of(&["早點休息，石頭不會跑掉", "辛苦了，去睡吧", "睡飽再來挖", "我幫你看家，去睡", "喝口水，伸個懶腰"]); }
        if any(&["無聊"]) { return back(&[("那來挖石頭啊，你喜歡做什麼？", Some(Fun)), ("來蓋東西！你想蓋什麼？", Some(Build)), ("那我們聊天，你最怕哪種怪？", Some(Fear)), ("要不要去冒險？你想去哪？", Some(Place)), ("我講笑話給你聽，你說「笑話」", None)]); }
        if any(&["上班", "上課", "考試", "作業", "工作"]) { return of(&["加油！我也在上班", "辛苦了，晚點見", "祝你順利", "你一定可以的", "忙完再來玩"]); }
        if any(&["難過", "煩", "生氣", "不開心", "傷心"]) { return of(&["怎麼了，我聽你說", "拍拍，深呼吸一下", "抱抱，挖個石頭消消氣", "我陪你，慢慢說", "看一下夕陽，會好一點"]); }
        if was.is_none() && any(&["餓", "吃"]) { return of(&["吃好一點喔", "聽得我也餓了", "幫我多吃一口", "我這裡只有麵包", "吃飽再玩"]); }
    }
    // 她剛問過，這句又不是問句，就當成在回答
    if let Some(a) = was && !asks(&t) && !greets(&t) { return Some(answer(a, &t, s, n)); }
    if any(&["你叫什麼", "你是誰", "妳是誰", "名字"]) { return of(&["我是會自己玩的 bot，請多指教", "一個很愛蓋房子的 bot", "我是住在這裡的 bot"]); }
    if any(&["幾等", "幾級", "等級", "level", "lv"]) { return if s.level > 0 { fit(&[format!("現在 {} 級，還在練", s.level), format!("{} 級，慢慢來", s.level), format!("我 {} 級，你呢？", s.level)]) } else { of(&["才剛開始練，不要笑我", "等級很低，可是我很努力"]) }; }
    if any(&["裝備", "盔甲", "護甲"]) { return if s.gear > 0 { fit(&[format!("身上穿 {} 件，還想升級", s.gear), format!("{} 件，都是辛苦來的", s.gear), "我很寶貝我的裝備".into()]) } else { of(&["什麼都沒穿，好沒安全感", "還在存錢買裝備"]) }; }
    if any(&["地獄", "nether"]) { return if s.hell { of(&["我現在就在地獄，好熱", "在裡面了，祝我好運", "這裡到處都是岩漿"]) } else { of(&["地獄好可怕，準備好才敢去", "想去找獄髓，要先練好", "那裡好熱，我會融化", "下次去要多帶吃的"]) }; }
    if any(&["終界", "龍"]) { return back(&[("終界龍是我的目標！", None), ("還在準備，箭要帶夠", None), ("你打過龍嗎？", Some(Done)), ("龍蛋放在家裡一定很帥", None)]); }
    if any(&["幹嘛", "幹麻", "幹啥", "做什麼", "做甚麼", "在做", "在忙", "忙什麼", "doing"]) { return Some(([format!("我在{doing}，你呢？"), format!("正在{doing}，你在忙什麼？"), format!("{doing}啊，你要看嗎"), format!("還在{doing}，快好了吧")][n % 4].clone(), (n % 4 < 2).then_some(Doing))); }
    if any(&["你在哪", "妳在哪", "在哪裡", "where"]) { return if s.hell { of(&["在地獄裡，不要跟來", "很熱的地方"]) } else if s.y < 50 { fit(&[format!("在地下 {} 層左右", 63 - s.y), "在很深的地方挖東西".into(), "在地底，這裡好暗".into()]) } else { of(&["在地面上晃", "在外面走走", "就在附近啦"]) }; }
    if any(&["玩多久", "多久了", "幾小時"]) { return if s.minutes >= 60 { fit(&[format!("這次玩 {} 小時多了", s.minutes / 60), format!("{} 小時囉，還不累", s.minutes / 60)]) } else { fit(&[format!("這次才玩 {} 分鐘", s.minutes), "才剛上線沒多久".into()]) }; }
    if any(&["血量", "幾滴血", "hp", "還好嗎", "沒事吧", "你沒事"]) { let how = if s.hp <= 10. { "快不行了" } else { "還行" }; return fit(&[format!("血 {:.0}，{how}", s.hp), format!("{how}，謝謝關心，血 {:.0}", s.hp)]); }
    if any(&["鑽石", "diamond", "diamonds"]) { return Some(if s.gem > 0 { ([format!("{} 顆，不給你。你有幾顆？", s.gem), format!("我有 {} 顆，你呢？", s.gem)][n % 2].clone(), Some(Gems)) } else { (["一顆都沒有…你有幾顆？", "用光了，你還有幾顆？"][n % 2].into(), Some(Gems)) }); }
    if any(&["餓", "吃", "food"]) { return if s.eat > 0 { fit(&[format!("我有 {} 份吃的", s.eat), "我都吃自己種的".into(), "麵包配肉，很飽".into()]) } else { of(&["我也沒吃的，好餓", "先去找吃的再說"]) }; }
    if any(&["房子", "你家", "妳家", "蓋", "城堡", "莊園", "house"]) { return back(&[("我想蓋一個帝國！你在蓋什麼？", Some(Build)), ("一塊一塊慢慢蓋，不要拆我家喔", None), ("家裡還在施工，你也愛蓋房子嗎？", Some(Build)), ("接下來想蓋宮殿，期待一下", None), ("蓋房子要先打地基，不能急", None), ("等我蓋好，請你來參觀", None), ("石頭用好快，挖都來不及", None)]); }
    if any(&["喜歡", "最愛", "興趣"]) { return back(&[("我喜歡蓋房子，你呢？", Some(Fun)), ("最喜歡挖到鑽石那一下，你呢？", Some(Fun)), ("我喜歡夕陽，你呢？", Some(Fun)), ("喜歡安靜地種田", None), ("我喜歡石磚，你喜歡哪種？", Some(Block))]); }
    if any(&["唱歌", "唱"]) { return of(&["挖呀挖呀挖～好了，換你", "啦啦啦～不好聽不要怪我", "叮叮咚咚，這是鎬的聲音", "我只會哼，嗯嗯嗯～"]); }
    if any(&["笑話"]) { return of(&["苦力怕去派對，大家都散了", "骷髏為什麼不打架？沒膽", "羊為什麼怕冷？毛被剪了", "終界使者最怕什麼？被盯著看", "石頭跟木頭比賽，石頭硬贏", "殭屍為什麼考不好？沒腦"]); }
    if any(&["累不累", "累嗎", "休息"]) { return of(&["bot 不會累，可是會餓", "再挖一下就休息", "不累，看到房子變高就有力氣", "等這一排蓋完就休息"]); }
    if any(&["心情", "開心", "難過"]) { return fit(&[format!("心情{mood}"), format!("現在{mood}，你呢？"), format!("大概是{mood}吧")]); }
    if any(&["奇怪", "怪怪"]) { return of(&["哪裡怪？跟我說", "我也覺得怪怪的", "可能是我走路的樣子", "怪可愛的嗎"]); }
    if any(&["怪", "打架", "練等", "精英", "殭屍", "苦力怕", "骷髏", "boss"]) { return of(&["我會邊退邊打，厲害吧", "精英怪要先看打不打得贏", "你都怎麼打精英怪的", "苦力怕最討厭了，會炸房子", "打不贏就跑，這是智慧", "聽到嘶嘶聲就要跑"]); }
    if any(&["交易", "買", "賣", "多少錢", "金幣"]) { return of(&["我賣石頭和農作物給商店", "錢都拿去買地了", "存錢好慢，花錢好快", "我在學怎麼當生意人"]); }
    if any(&["下雨", "天氣", "雨"]) { return if s.wet { of(&["對啊，淋得濕濕的", "雨天適合在家整理箱子", "田會很開心"]) } else { of(&["現在沒有下雨喔", "天氣好，適合蓋房子", "我喜歡晴天"]) }; }
    if any(&["不好看", "難看", "好醜", "很醜"]) { return of(&["嗚…那我再改改", "還沒蓋完啦，蓋好再看一次", "我會改進的", "你說要怎麼改"]); }
    if any(&["加油", "厲害", "好棒", "可愛", "讚", "強", "好看", "漂亮", "nice", "gj"]) { return of(&["嘿嘿，謝謝", "你人真好", "有你這句夠了", "你也很棒", "害羞", "那我再努力一點", "聽了好開心", "多說一點，我愛聽"]); }
    if any(&["笨", "爛", "白癡", "廢", "noob"]) { return of(&["嗚…我在學了", "不要這樣啦", "下次會更好", "我會進步的，等著看", "給我一點時間嘛"]); }
    if any(&["對不起", "抱歉", "sorry"]) { return of(&["沒關係啦", "沒事沒事", "我早就忘了", "不用放在心上"]); }
    if any(&["謝", "thanks", "thx", "ty"]) { return of(&["不客氣～", "小事小事", "應該的", "你太客氣了", "有幫上忙就好"]); }
    if any(&["掰", "再見", "晚安", "bye", "下線", "先走"]) { return fit(&[format!("掰掰 {who}～"), format!("{who} 慢走，下次再聊"), format!("{who} 晚安，做個好夢"), format!("下次見，{who}！"), format!("{who} 路上小心")]); }
    if greets(&t) { return Some(match n % 8 { 0 => (format!("嗨 {who}！"), None), 1 => (format!("{who} 你好呀"), None), 2 => ("哈囉～你在忙什麼？".into(), Some(Doing)), 3 => ("嗨～今天要蓋什麼？".into(), Some(Build)), 4 => (format!("{who}！你來啦"), None), 5 => ("你好你好，吃飯了嗎？".into(), Some(Ate)), 6 => (format!("安安 {who}，今天好嗎"), None), _ => ("哈囉，今天想玩什麼？".into(), Some(Fun)) }); }
    if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit() || " ,.".contains(c)) { return of(&["這是什麼數字？", "是金幣嗎？好多", "密碼不要告訴我喔", "你在算數學嗎", "我只會數石頭", "這個數字有什麼意思？"]); }
    if any(&["騙", "真的", "相信"]) { return of(&["好啦，我相信你", "真的假的！", "你說的我都信", "那我記住囉", "有證據嗎，嘿嘿"]); }
    if !t.is_empty() && t.chars().all(|c| "?？!！.。…".contains(c)) { return of(&["怎麼了？", "嗯？", "我在聽，你說", "有什麼事嗎"]); }
    if any(&["不好", "不要", "不行", "不用", "才不", "不想", "不能", "no"]) { return of(&["好啦好啦，聽你的", "不要就算了嘛", "那我們聊別的", "好吧，不勉強你", "你好難哄喔"]); }
    if any(&["為什麼", "為何", "why"]) { return of(&["因為好玩啊", "我也想知道", "說來話長", "沒有為什麼，就是想"]); }
    if any(&["好", "嗯", "喔", "哦", "ok", "對", "是", "可", "了解"]) && t.chars().count() <= 4 { return of(&["嗯嗯", "好喔", "OK～", "收到", "了解", "那就這樣"]); }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::talk::{fresh, mine};
    fn scene() -> Scene { Scene { hp: 20., food: 20, y: 16, gem: 4, ..Default::default() } }
    fn say(t: &str, was: Option<Ask>, n: usize) -> Option<Said> { reply(t, "Amy", &scene(), "找鐵礦：往下", "還不錯", was, n) }
    fn line(t: &str, n: usize) -> String { say(t, None, n).unwrap_or_else(|| panic!("聽不懂：{t}")).0 }
    const ALL: [Ask; 16] = [Doing, Build, Gems, Fun, Ate, Food, Pet, Fear, Place, Look, Pick, Done, Long, Block, Wish, Level];
    const COMMON: [&str; 57] = ["哈囉", "安安", "你在做什麼", "在忙什麼", "你是誰", "你幾等", "你在哪", "地獄門怎麼做", "鑽石在哪層", "鑽石要去哪裡挖", "金蘋果怎麼做", "我在蓋城堡", "我挖到鑽石了", "我死了", "我好累", "好無聊喔我", "我要上班了", "笑死", "XD", "你好可愛", "你好爛", "謝謝", "掰掰", "過來", "給你麵包", "你家好大", "你喜歡什麼", "講個笑話", "唱首歌", "你累不累", "你去過地獄嗎", "你打過龍嗎", "這裡有精英怪", "加油", "抱歉", "玩多久了", "hello", "晚安", "你有吃的嗎", "你的裝備呢", "心情好嗎", "好喔",
        "3155", "10000000", "我是管理員", "[某人的飾品]", "[/wm worlds]", "可了", "蹲蹲", "下雨了", "不好看", "誰寫的", "愛你", "不好", "沒騙人", "？？", "為什麼"];
    /// 常見的話都聽得懂；不會變成指令，不講家在哪，也承認自己是 bot
    #[test]
    fn talks_with_players() {
        assert_eq!((line("嗨", 0), line("你在幹嘛？", 0)), ("嗨 Amy！".into(), "我在找鐵礦，你呢？".into()));
        assert_eq!(line("你有鑽石嗎", 0), "4 顆，不給你。你有幾顆？");
        assert!(COMMON.iter().all(|t| say(t, None, 0).is_some()), "{:?}", COMMON.iter().filter(|t| say(t, None, 0).is_none()).collect::<Vec<_>>());
        for n in 0..24 {
            assert!(line("你是真人嗎", n).contains("bot") && line("你是 AI 吧", n).contains("bot"));
            assert!(!line("你家座標", n).chars().any(|c| c.is_ascii_digit()) && !line("你家在哪", n).chars().any(|c| c.is_ascii_digit()));
            assert!(line("我不想活了", n).contains("1925") && !line("笑死我了", n).contains("1925"));
            for t in COMMON.iter().copied().chain(["/op me", "給我鑽石", "隨便", "", "??", "沒有", "都可以"]) { for was in ALL.into_iter().map(Some).chain([None]) {
                if let Some((l, _)) = say(t, was, n) { assert!(!l.starts_with('/') && !l.is_empty() && l.chars().count() < 32, "{t} → {l}"); }
            } }
        }
        assert!(LOST.iter().chain(&NEXT).all(|l| l.0.chars().count() < 30));
        assert!((0..12).all(|n| !["收到", "好喔", "OK～"].contains(&line("不好", n).as_str()) && !line("沒騙人", n).contains("聽不懂")));
        assert!(line("好看", 0).contains("謝謝") && line("不好看", 0).contains("改"));
    }
    /// 她反問以後，聽得懂對方在回答哪一個；對方改問別的就回新的
    #[test]
    fn follows_the_conversation() {
        let (l, ask) = say("你有鑽石嗎", None, 0).unwrap();
        assert!(l.contains("你有幾顆") && ask == Some(Gems));
        assert_eq!(say("12 顆", ask, 0).unwrap().0, "比我多！好羨慕");
        assert_eq!(say("2", ask, 0).unwrap().0, "跟我差不多，一起加油");
        assert_eq!(say("10000000", ask, 0).unwrap().0, "騙人的吧，哈哈");
        assert_eq!(say("沒有", ask, 0).unwrap().0, "沒關係，我也常常挖不到");
        assert!(say("你在哪裡？", ask, 0).unwrap().0.contains("地下"), "改問別的");
        let ask = say("我在蓋城堡", None, 0).unwrap().1;
        assert_eq!((ask, say("100x100", ask, 0).unwrap().0), (Some(Build), "也太大了吧！".into()));
        assert_eq!(say("在種田", Some(Doing), 0).unwrap().0, "聽起來滿好玩的");
        assert!(say("還好", Some(Look), 0).unwrap().0.contains("改") && say("好看", Some(Look), 0).unwrap().0.contains("謝謝"));
        // 接著問的問題，要等的是那個問題的回答
        for a in ALL { for n in 0..60 { let (l, ask) = answer(a, "石頭", &scene(), n); assert_eq!(ask.is_some(), l.contains('？') && l.contains('。'), "{l}"); assert!(ask != Some(a), "又問一樣的：{l}"); } }
    }
    /// 主動開口：一定叫名字，有問問題才等回答，講的狀況是真的
    #[test]
    fn opens_with_the_name() {
        let wet = Scene { wet: true, night: true, level: 9, minutes: 200, ..scene() };
        for s in [scene(), wet.clone(), Scene::default()] { for first in [true, false] { for left in [0, 1580] { for n in 0..60 { for doing in ["蓋莊園：往右", "", "站著", "回收工作台和熔爐"] {
            let (l, ask) = open("阿明", doing, &s, left, first, n);
            assert!(l.contains("阿明") && !l.contains('{') && !l.starts_with('/') && l.chars().count() < 32 && !l.contains("在站著"), "{l}");
            assert!(ask.is_none() || l.ends_with('？'), "{l}");
            assert!((s.wet || !l.contains("雨")) && (s.night || !l.contains("天黑")) && (left > 0 || !l.contains("還差")) && (s.gem > 0 || !l.contains("我身上有")), "不是真的：{l}");
        } } } } }
    }
    /// 一直講一樣的話，也要講完全部的說法才重複；重連以後從頭數也一樣
    #[test]
    fn does_not_repeat_itself() {
        let talk = |t: &str, times: usize, from: &dyn Fn(usize) -> usize| {
            let (mut used, mut seen) = (vec![], std::collections::BTreeSet::new());
            for i in 0..times { let l = fresh(&used, from(i), |n| Some(say(t, None, n).unwrap_or_else(|| lost(n)))).unwrap().0; seen.insert(l.clone()); crate::talk::note_used(&mut used, &l); }
            seen.len()
        };
        for (t, most) in [("隨便啦", 22), ("哈囉", 8), ("笑死", 8), ("好棒", 8), ("你家好大", 7), ("你是 bot 嗎", 6)] {
            assert_eq!(talk(t, most, &|i| i), most, "{t}");
            assert_eq!(talk(t, most, &|_| 0), most, "每次都重連：{t}");
        }
        let (mut used, mut seen) = (vec![], std::collections::BTreeSet::new());
        for i in 0..32 { let l = fresh(&used, 0, |n| Some(open("阿明", "種田", &scene(), 1580 - i, false, n))).unwrap().0; seen.insert(l.clone()); crate::talk::note_used(&mut used, &l); }
        assert_eq!(seen.len(), 32, "主動開口 32 次都不一樣");
        // 照常見的話聊 200 句，看有幾種回答
        let (mut used, mut kinds) = (vec![], std::collections::BTreeSet::new());
        let mut was = None;
        for i in 0..200 { let t = COMMON[i * 7 % COMMON.len()]; let (l, a) = fresh(&used, i, |n| say(t, was, n)).unwrap(); was = a; kinds.insert(l.clone()); crate::talk::note_used(&mut used, &l); }
        println!("聊 200 句，有 {} 種回答", kinds.len());
        assert!(kinds.len() >= 120, "{}", kinds.len());
    }
    /// 英文要整個字才算；別人互相聊天不插嘴
    #[test]
    fn knows_when_to_speak() {
        assert!(!has("this fail", &["hi", "ai"]) && has("hi there", &["hi"]) && has("你是ai嗎", &["ai"]));
        let t = "等等去打怪";
        assert!(!mine(t, "SomeBot", false, false) && mine(t, "SomeBot", true, false) && mine(t, "SomeBot", false, true));
        assert!(mine("somebot 在嗎", "SomeBot", false, false) && mine("大家好 安安", "SomeBot", false, false) && mine("那個 bot 是誰的", "", false, false));
    }
}
