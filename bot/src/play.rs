//! 讓 AI 玩一場：看四周、選任務、把任務拆成動作去做，直到死掉或玩滿時間。
use crate::mood::{self, Mood};
use crate::{Log, State, TICKS, act, farm::{Farmer, Next}, online, see};
use azalea::prelude::*;
use azalea::registry::builtin::ItemKind;
use azalea::BlockPos;
use mc_self_learn::{life::LEG, net::Net, ppo::sample, rng::Rng, task::{self, Near, TASK_NAMES}, world::*};
use std::{collections::{BTreeMap, BTreeSet}, sync::atomic::Ordering::Relaxed, time::{Duration, Instant, SystemTime}};

const MODEL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/model.bin");
/// 試過不行的格子要避開幾步
const SHUT: u32 = 30;
/// 裝備還沒齊的時候，每玩幾 tick 回家一趟，10 分鐘。齊了就由 AI 決定什麼時候回去
const EVERY: u32 = 12_000;
/// 一步裡同一種東西多出超過這麼多，就不是自己挖或做的。自己一次最多做 4 個，順路多撿幾個也不會到
const GIFT: i32 = 16;
/// 一場最多花幾步去準備裝備，找不到樹就算了
const PREPARE: u32 = 200;
/// 為了煮肉最多花幾步去準備熔爐和燃料，煮成一次就重新算
const COOK: u32 = 100;

/// 為了補一把鎬最多花幾步，鎬夠用了就重新算
const SPARE: u32 = 300;

/// 普通怪離這麼近就上去用劍打，再遠用魔法
const CHARGE: f64 = 10.;
/// 最近幾步都是走路，卻只在幾格以內打轉。高低差旁邊會這樣：站高一格和低一格，想去的地方不一樣
fn paces(walked: &[(i32, i32)]) -> bool {
    LOOPS.iter().any(|&(steps, cells)| walked.len() >= steps && walked[walked.len() - steps..].iter().collect::<BTreeSet<_>>().len() <= cells)
}
/// 走了幾步、踩過的不到幾格算打轉：兩三格間來回，或繞著一棵樹轉圈
const LOOPS: [(usize, usize); 2] = [(12, 3), (40, 12)];

/// 在 me 這附近打轉過嗎，順便記下來。走開 12 格又走回同一個坑的話，再走開也沒用。
/// 真的發生過：地底一個走不出去的小坑，脫困又走回去，四分鐘繞了 11 次
fn again(spun: &mut Vec<BlockPos>, me: BlockPos) -> bool {
    let old = spun.iter().any(|&p| crate::nether::apart(p, me) <= 6 && (p.y - me.y).abs() <= 4);
    if old { spun.clear(); } else { spun.push(me); }
    old
}

/// 一小時幾 tick，也是記成績的時候
const HOUR: u32 = 72000;
/// 挖一趟石頭最多挖幾段。一段 8 格，時間到或背包滿了會先停
const QUARRY: u32 = 400;
/// 去地底挖石頭以前，背包至少要空幾格
const SPACE: usize = 10;
/// 裝備齊了才有的事，任務的編號換成動作的編號
fn errand(task: usize) -> Option<usize> { (task >= task::AFTER).then(|| task - task::AFTER + VISIT) }
/// 往地底挖是第幾個任務。真的發生過：存成動作的編號，下一圈認不出來，自由玩從來沒去地底挖過石頭
const DIG: usize = task::AFTER + DELVE - VISIT;
/// 探險是第幾個任務
const WANDER: usize = task::AFTER + ROAM - VISIT;
/// 最多玩幾 tick：play 後面寫幾小時，沒寫就 6 小時
fn most() -> u32 { hours(std::env::args().nth(2)) * HOUR }
fn hours(arg: Option<String>) -> u32 { arg.and_then(|a| a.parse().ok()).unwrap_or(6).clamp(1, 48) }

/// 裝備齊了以後，身上有這麼多鐵錠就夠修理和重做，不用再下去挖
const IRON: u32 = 12;
/// 現在能不能吃東西：沒有怪物，或封在洞裡。飽食不到一半的話，怪物都在 8 格外就先吃，吃一個不到兩秒。
/// 真的發生過：湖對岸一直有一隻怪物，背包裡有麵包和牛肉卻餓了 15 分鐘
fn may_eat(w: &World) -> bool {
    w.foes.is_empty() || w.sealed() || w.food <= 10 && w.foes.iter().all(|f| (f.x - w.x).abs().max((f.y - w.y).abs()) >= 8)
}
/// 剛剛打不到牠，血又在掉，就不要站在牠看得到的地方：(要不要離開, 逃不掉要不要圍起來)。
/// 真的發生過：隔著東西打不到掠奪者，魔法也放不出來，就站在原地 90 秒，被射到死
fn pinned(missed: bool, hp: f32, most: f32) -> (bool, bool) { (missed && hp < most * 0.9, missed && hp <= most * 0.5) }
/// 血少到該傳送回家了嗎：在水裡沒辦法休息，低於要補血的線就回；在陸地上剩 10 滴以下才回。
/// 真的發生過：從精英怪手上逃開，剩 1.9 滴血，在水裡就跳過補血，照平常找樹，又游回怪物旁邊
fn flees_home(hp: f32, low: i32, wet: bool) -> bool { hp <= if wet { low as f32 } else { act::HURT } }
/// 氣剩不到一半（滿的是 300）
fn gasping(air: i32) -> bool { air < 150 }
/// 想回家但現在回不去：泡在水裡，或旁邊有怪物
fn stuck_out(wet: bool, calm: bool) -> bool { wet || !calm }
/// 裝備齊了還在洞裡，要不要傳送回家：離地面 deep 格，躲了 hid tick。
/// 剛挖的淺洞自己爬出來就好，不然每次躲怪物都會回家；躲了半分鐘怪物還不走也回家
fn sunk(deep: i32, hid: u32) -> bool { deep > 5 || hid >= 600 }
/// 重新讀等級，有點數就花掉
async fn levels(bot: &Client) -> act::Try {
    tokio::time::timeout(Duration::from_secs(90), async { crate::menu::read(bot).await?; crate::points::spend(bot).await?; Ok(()) }).await.unwrap_or_else(|_| Err("90 秒內沒點完".into()))
}

/// 背包太滿，先回家放東西再出門。回傳有沒有回到家
async fn unload(bot: &Client, then: &str) -> act::Try<bool> {
    println!("        背包只剩 {} 格，先回家放東西再{then}", act::room(bot)?);
    if !crate::home::warp(bot).await? { return Ok(false); }
    if let Err(e) = crate::boxes::lighten(bot, &crate::build::boxes(bot)?.unwrap_or_default()).await { println!("        沒放好：{e}"); }
    // 真的發生過：留下兩把快壞的石鎬，新的收進箱子，出門就說鎬不夠，跑去釣魚
    if let Err(e) = crate::manor::kit(bot).await { println!("        石鎬沒補好：{e}"); }
    println!("        背包空出 {} 格", act::room(bot)?);
    crate::home::leave(bot).await?;
    Ok(true)
}

/// 玩完就離線
pub async fn play(bot: Client, state: State) {
    let why = tokio::select! {
        r = game(&bot, &state) => r.map_or_else(|e| format!("玩不下去：{e}"), |_| format!("玩滿 {} 分鐘", most() / 1200)),
        _ = died(&state) => "死了".into(),
    };
    end(&mut state.0.lock().unwrap(), &why);
    bot.disconnect();
}

pub async fn died(state: &State) {
    while !state.0.lock().unwrap().dead { tokio::time::sleep(Duration::from_millis(50)).await; }
}

/// 印出這場的結果。玩到一半斷線也會來這裡，只印一次
pub fn end(log: &mut Log, why: &str) {
    if log.over { return; }
    log.over = true;
    log.doing = format!("這場結束（{why}）");
    crate::trace::mark(&format!("這場結束：{why}"));
    crate::trace::make();
    let got: Vec<&str> = (0..GOALS).filter(|&g| log.goals[g]).map(|g| GOAL_NAMES[g]).collect();
    println!("[{}] 這場結束：{why}，{} 步，里程碑 {}/{GOALS}：{}", online(log), log.steps, got.len(), got.join("、"));
    for (a, (n, real, mini)) in log.spent.iter().enumerate().filter(|s| s.1.0 > 0) {
        println!("        {} {n} 次，平均 {} tick，迷你世界算 {} tick", ACTION_NAMES[a], real / n, mini / n);
    }
    crate::pace::note(&log.spent, true);
    let chose: Vec<String> = (0..task::TASKS).filter(|&t| log.chose[t] > 0).map(|t| format!("{} {} 次", TASK_NAMES[t], log.chose[t])).collect();
    if !chose.is_empty() { println!("        裝備齊了以後她選了：{}", chose.join("、")); }
}

async fn game(bot: &Client, state: &State) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let net = Net::load(MODEL).map_err(|e| format!("讀不到模型 {MODEL}：{e}。先在專案根目錄練一個：cargo run --release -- train 40"))?;
    let mut rng = Rng::new(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_nanos() as u64);
    bot.wait_ticks(40).await; // 等四周載入
    // 角色的職業和技能，只給畫面看，讀不到也照玩
    match tokio::time::timeout(Duration::from_secs(12), crate::menu::read(bot)).await {
        Ok(Ok(())) => println!("角色：{}", crate::menu::RPG.lock().unwrap().lines.join("，")),
        Ok(Err(e)) => println!("讀不到角色狀態：{e}"),
        Err(_) => println!("讀不到角色狀態：12 秒沒讀完"),
    }
    crate::build::trust(bot).await?;
    // 有家的話，先回家修理、放東西，再出門
    state.0.lock().unwrap().doing = "回家".into();
    let went = crate::home::visit(bot).await;
    match &went { Ok(true) => { println!("從家裡出發"); mood::say(bot, Mood::Start); }, Ok(false) => {} Err(e) => println!("        {e}") }
    crate::ticket::file(bot).await;
    let (mut home, c) = (see::block_at(bot.position()?), see::AREA as i32 / 2);
    println!("從 {} {} {} 開始，不限制範圍", home.x, home.y, home.z);
    let (mut o, mut no, mut had, mut hungry) = (vec![], 0, [0; ITEMS], true);
    let mut w = World::sized(see::AREA); // 這場看過的地方都記在這裡
    w.eyes = see::EYES;
    let mut held = std::collections::VecDeque::new(); // 前幾步的背包，見 highest
    let mut all = crate::bag(bot)?; // 上一步背包裡的全部東西，迷你世界不認得的也算
    let mut job = None; // 正在做的任務，和最多再做幾步
    let (mut prepare, mut cook, mut farmer) = (PREPARE, COOK, Farmer::new());
    let (mut spare, mut patching, mut stuck) = (SPARE, false, task::Stuck::default());
    let (mut walked, mut turns) = (vec![], 0); // 連續走路經過的格子，和繞路過幾次
    {
        let mut log = state.0.lock().unwrap();
        (log.fence.farms, log.fence.lit) = (farmer.farms.clone(), crate::light::load());
    }
    let mut roamed = false; // 上一步是自己走了一段遠路，不是被傳送
    let mut uncapped = 0; // 到第幾步以前先不要再試著封頭頂
    let mut thirsty = true; // 補血藥水還能不能用
    let mut special = vec![]; // 商店買的或撿到的特別東西
    let (mut prowl, mut chase) = (0, 0); // 第幾 tick 之後才再去找怪物練等級，和這次追了幾段
    let mut resting = false; // 正在休息回血
    let mut hid = None; // 從第幾 tick 開始，封在洞裡等怪物走
    let mut chased = 0; // 連續追了幾次還沒打到
    let mut dodge = 0; // 到第幾步以前先不要再試著離開打不到的怪物
    let mut angling = 0; // 什麼時候可以再去釣魚
    let (mut mason, mut packed) = (0, false); // 蓋東西缺石頭的話，什麼時候要去挖，不等 AI 選，和是不是剛回家準備好要去挖
    let mut charge = 0; // 到第幾步以前先不要再主動上去打
    let mut fought = true; // 上次點完點數以後有沒有打過怪。一開始先看一次
    let mut gemmed = 0; // 第幾 tick 之後才能再為了做鑽石裝回家
    let mut back = EVERY; // 玩到第幾 tick 要回家一趟
    let (mut runs, mut ran) = (0, 0); // 連續逃了幾次，和到第幾步以前先不要再逃
    let mut magic = 0; // 到第幾步以前先不要再試著用魔法
    let mut archery = 0; // 到第幾步以前先不要再試著射箭
    let mut walls = 0; // 到第幾步以前先不要再把自己圍起來
    let mut boxed = 0; // 探險連續幾次四面都走不出去
    let mut spun: Vec<BlockPos> = vec![]; // 在哪些地方打轉過
    let mut limp = 0; // 到第幾 tick 以前先不要再試血少傳送回家
    let mut pent = 0; // 到第幾步以前先不要再試著從外圍的門出去
    let mut plead = 0; // 到第幾步以前先不要再試著從怪物旁邊傳送回家
    let mut torch = 0; // 到第幾步以前先不要再試著插火把
    let (mut thrown, mut tidied) = (BTreeSet::new(), 0); // 自己丟過哪些東西，和到第幾步以前先不要再丟
    let mut judged = false; // 滿 1 小時記過成績了沒
    let land = crate::build::land();
    let mut rancher = crate::ranch::Rancher::default();
    let mut hunter = crate::hunt::Habit::default();
    let mut course = crate::nether::Course::new(rng.below(360) as f64);
    let mut miner = crate::nether::Miner::new(rng.below(4) as usize);
    let mut scout = crate::nether::Scout::load(); // 順便留意岩漿在哪裡
    let (mut barred, mut fetch, mut emptied) = (String::new(), 0, 0); // 上次為什麼沒去地底挖石頭，和多久以後才能再為了這個回家
    let mut sandy = 0; // 附近找不到沙子的話，過一個小時再找
    let mut muddy = 0; // 黏土也一樣
    let (mut seeking, mut seek) = (0, false); // 缺花和甘蔗這些，什麼時候要專程出門找，和這趟探險是不是去找的
    let mut ledger = crate::manor::Ledger::new(); // 家和田的近況，AI 選下一件事要看
    // 一開始那次回家也要算缺什麼。真的發生過：只有後來回家才算，重連以後清單一直是空的
    if matches!(went, Ok(true)) { ledger.left(bot, &farmer, 0)?; }
    let mut tidying = crate::reclaim::EVERY / 4; // 第幾 tick 之後才專程去收以前留下的工作台和熔爐
    let mut nap = [0; 4]; // 回家、顧田、挖岩漿、探險：剛剛做不了的，到第幾 tick 以前先不要選
    let mut denied = 0; // 沒有家的時候，連續幾次伺服器不讓挖：重生點受保護，要先走開
    let mut alarm = 0; // 到第幾 tick 以前先不要再為了修房子趕回家
    let begin = TICKS.load(Relaxed);
    for step in 0.. {
        // 家旁邊有點著的傳送門，被怪物撞進去就會到地獄
        if crate::hell::inside(bot)? || crate::end::inside(bot)? {
            println!("[{}] 第 {} 步  跑到別的世界了，傳送回家", online(&state.0.lock().unwrap()), step + 1);
            crate::hell::recall(bot).await?;
            (roamed, job, no, w.mouth) = (true, None, 0, None);
        }
        // 頭被沙子或礫石埋住會悶死，比什麼都急
        if act::unbury(bot).await? { (job, no) = (None, 0); }
        // 肉和麵包，餓了就吃
        if hungry && !bot.physics()?.is_in_water() && may_eat(&w) {
            if act::has_food(bot) { let _ = act::halt(bot, see::block_at(bot.position()?)).await; }
            match act::eat(bot).await {
                Ok(ate) => state.0.lock().unwrap().goals[13] |= ate,
                Err(e) => { println!("        {e}，這場不再試"); hungry = false; }
            }
        }
        if let Err(e) = act::ward(bot).await { println!("        {e}"); }
        if thirsty && !bot.physics()?.is_in_water() {
            match act::drink(bot).await {
                Ok(true) => println!("        用了補血藥水，血 {:.1}", bot.health()?),
                Ok(false) => {}
                Err(e) => { println!("        {e}，這場不再試"); thirsty = false; }
            }
        }
        let fence = {
            let mut log = state.0.lock().unwrap();
            log.fence.shut.retain(|_, left| { *left -= 1; *left > 0 });
            log.fence.clone()
        };
        // 浮在水面上可以接著游，沉下去或被水沖走才先上岸
        // 不管在做什麼，氣剩不到一半就先浮上來上岸
        if crate::go::afloat(bot)?.is_none() || gasping(bot.query_self::<&azalea::entity::metadata::AirSupply, _>(|a| **a)?) { shore(bot, &fence).await?; }
        let float = crate::go::afloat(bot)?;
        let me = float.unwrap_or(see::block_at(bot.position()?));
        (w.x, w.y, w.z) = (me.x - home.x + c, me.z - home.z + c, me.y);
        (w.steps, w.ticks) = (step, TICKS.load(Relaxed) - begin);
        // 真的發生過：繞路走了 36 格，被當成傳送，裝備快齊了卻自己離線
        let far = std::mem::take(&mut roamed);
        if w.index(w.x, w.y).is_none() && !far { return Err("一下子跑到很遠的地方，可能是被傳送了".into()); }
        let (dx, dz) = w.follow();
        (home.x, home.z) = (home.x + dx, home.z + dz);
        crate::talk::bob(bot, &fence).await?;
        see::update(bot, &fence, &mut w)?;
        // 不需要肉就當作沒看到動物，才不會看到就殺
        let hunt = task::wants_meat(&w, act::count(bot, &act::food())?);
        if !hunt { w.cows.clear(); }
        // 一開始就在地底的話，要知道地面在上面，找樹才會往上挖
        if step == 0 {
            let world = bot.world()?;
            let world = world.read();
            w.mouth = see::buried(|p| world.get_block_state(p), me);
            if let Some(top) = w.mouth { println!("        在地底，地面在高度 {top}"); }
        }
        // 大洞穴頭上空空的，會以為已經回到地面，就再也不往上爬。真的發生過，在地底困了 45 分鐘
        if w.mouth.is_none() {
            let world = bot.world()?;
            let world = world.read();
            w.mouth = see::buried(|p| world.get_block_state(p), me);
        }
        scout.look(bot)?;
        if crate::nether::burning(bot) && let Err(e) = crate::potion::sip(bot, crate::potion::Plight { hot: true, ..Default::default() }).await { println!("        {e}"); }
        match crate::nether::douse(bot).await { Ok(false) => {} Ok(true) => continue, Err(e) => println!("        {e}") }
        if w.inv != had {
            had = w.inv;
            let bag: Vec<String> = (0..ITEMS).filter(|&i| had[i] > 0).map(|i| match i {
                WOOD_PICK..=IRON_PICK => format!("{}×{}（還能用 {} 次）", ITEM_NAMES[i], had[i], w.left[i - WOOD_PICK]),
                _ => format!("{}×{}", ITEM_NAMES[i], had[i]),
            }).collect();
            println!("        背包：{}", if bag.is_empty() { "空的".into() } else { bag.join(" ") });
        }
        let named: Vec<String> = bot.menu()?.slots().iter().filter_map(crate::menu::title).collect();
        if named != special {
            special = named;
            println!("        特別的東西：{}", if special.is_empty() { "沒有了".into() } else { special.join("、") });
        }
        // 可能是別人的東西：帶著會弄丟，成績也不準，所以不玩了
        let now = crate::bag(bot)?;
        if let Some((what, n)) = gift(&highest(&all, &held), &now).filter(|g| !thrown.contains(g.0)) { return Err(format!("背包突然多了 {n} 個 {what}，不是自己拿到的，先離線").into()); }
        held.push_back(now.clone());
        if held.len() > 4 { held.pop_front(); }
        all = now;
        {
            let mut log = state.0.lock().unwrap();
            for (item, goal) in HAD { log.goals[goal] |= had[item] > 0; }
            if w.ticks >= HOUR && !judged {
                judged = true;
                let lacks = act::lacks(bot)?;
                let score = format!("成績：活著滿 1 小時，{}", if lacks.is_empty() { "裝備齊，過關".into() } else { format!("還缺 {}", lacks.iter().map(|l| l.0.to_str().trim_start_matches("minecraft:")).collect::<Vec<_>>().join("、")) });
                println!("[{}] {score}", online(&log));
                crate::trace::mark(&score);
            }
            if w.ticks >= most() { break; }
            (w.goals, log.steps) = (log.goals, step + 1);
        }
        // 迷你世界打到牛就算吃了。真的要餓了才吃得下，有食物就先當作吃過，不然會一直殺牛
        w.goals[13] |= act::has_food(bot);
        // 剛剛沒做成的先不要再試，換一個
        // 自己的領地裡和籬笆旁邊不放工作台和熔爐：放了也會當成別人的不敢用，還會擋住門口。
        // 真的發生過：在籬笆外連放好幾個都不敢用，還在原地打轉
        let tidy = if land.as_ref().is_some_and(|l| l.close(me)) { 1 << 7 | 1 << 10 } else { 0 };
        let can = w.legal() & !tidy & !act::cannot(bot, &w)? & !no & !(((step < uncapped || act::plugged(bot, me)?) as u32) << CAP);
        // 鐵錠夠就先做鐵甲、鐵劍、盾牌和水桶，做好才照 AI 選的玩。有怪物就先不做
        // 背包快滿就回家放箱子。沒有家、剛回過家或正在地底挖，才丟垃圾。丟了可能又撿回來，所以隔 20 步才再丟
        let stash = act::crowded(bot)? && w.ticks >= gemmed && crate::build::door().is_some() && !miner.busy(w.ticks);
        if stash { back = back.min(w.ticks); }
        if !stash && step >= tidied && w.foes.is_empty() && float.is_none() {
            let junk = act::tidy(bot, w.dir, me).await?;
            if !junk.is_empty() {
                println!("        背包快滿了，丟掉 {}", junk.join("、"));
                thrown.extend(junk);
                tidied = step + 20;
                continue;
            }
        }
        // 還沒有家，伺服器又一直不讓挖，就是還在受保護的重生點裡：先走遠一點再開始
        if denied >= 2 && w.foes.is_empty() && float.is_none() {
            println!("[{}] 第 {} 步  這裡受保護不能挖，先離開重生點", online(&state.0.lock().unwrap()), step + 1);
            state.0.lock().unwrap().doing = "離開重生點".into();
            mood::think(bot, "離開重生點");
            if let Err(e) = crate::go::depart(bot, &fence, rng.below(8) as f64 * 45.).await { println!("        {e}"); }
            (roamed, no, job, denied) = (true, 0, None, 0);
            continue;
        }
        // 每隔一陣子回家一趟，東西放箱子，死了才不會全掉
        let house = crate::home::load().is_some() || crate::build::door().is_some();
        // 鐵的都齊了、鑽石又夠，就提早回去用家裡的工作台做，免得在地底找木頭做工作台
        let gem = w.ticks >= gemmed && house && act::lacks(bot)?.is_empty() && act::gems(bot, w.inv[DIAMOND])?.is_some();
        // 裝備齊、鐵也夠了，就不要待在地底
        let done = act::lacks(bot)?.is_empty() && w.inv[INGOT] >= IRON;
        // 齊了以後什麼時候回家由 AI 選，背包全滿才自己回去
        if !done { (w.life, back) = (None, back.min(w.ticks + EVERY)); } else if back > w.ticks + 1200 { back = u32::MAX; }
        if house && w.ticks >= gemmed && act::full(bot)? { back = w.ticks; }
        // 正在地底找岩漿就先不回家，除非被怪物困住
        let busy = done && miner.busy(w.ticks);
        hid = if w.sealed() && !w.foes.is_empty() { hid.or(Some(w.ticks)) } else { None };
        let deep = done && house && w.ticks >= gemmed && sunk(w.mouth.filter(|_| !busy).map_or(0, |m| m - w.z), hid.map_or(0, |t| w.ticks - t));
        // 有小麥又沒東西吃，就回家做麵包
        let loaf = !done && w.ticks >= gemmed && crate::build::door().is_some() && !act::has_food(bot) && act::count(bot, &ItemKind::Wheat.into())? >= 3;
        // 封在洞裡的話怪物打不到，也可以直接傳送
        let calm = w.foes.is_empty() || w.sealed();
        if deep && calm && float.is_none() { println!("        裝備齊了，不待在地底"); }
        if ((w.ticks >= back || gem) && !busy || deep || loaf) && calm && float.is_none() {
            println!("[{}] 第 {} 步  回家一趟", online(&state.0.lock().unwrap()), step + 1);
            state.0.lock().unwrap().doing = "回家".into();
            mood::think(bot, "回家");
            let went = crate::home::visit(bot).await;
            // 升級拿到的點數，趁在家自己點。沒打過怪就不會升級，不用再看
            if fought && matches!(went, Ok(true)) { fought = false; if let Err(e) = levels(bot).await { println!("        點數沒點成：{e}"); } }
            if matches!(went, Ok(true)) { crate::ticket::file(bot).await; } // 有指令沒權限的話，開工單請管理員開放
            // 在家花的時間不算，出門以後才開始數
            let now = TICKS.load(Relaxed) - begin;
            (gemmed, back, roamed, job, no) = (now + 1200, now + 1200, true, None, 0);
            farmer.farms = crate::farm::load(); // 大田是回家的時候開的
            state.0.lock().unwrap().fence.farms = farmer.farms.clone();
            match went {
                Ok(true) => {
                    println!("        找岩漿：到現在看過 {} 個區塊，知道 {} 個池子", scout.count(), crate::nether::load().len());
                    course.turn(); // 下一趟換一個方向
                    (back, prepare, w.mouth) = (if done { u32::MAX } else { now + EVERY }, PREPARE, None);
                    ledger.left(bot, &farmer, now)?;
                }
                Ok(false) => {} // 沒有家，或剛打完架不能傳送，一分鐘後再試
                Err(e) => println!("        {e}"),
            }
            all = crate::bag(bot)?; // 從箱子拿的不是別人給的，中途出錯也一樣
            continue;
        }
        // AI 選了哪一件裝備齊了才有的事
        let on = job.filter(|_: &(usize, u32)| done).and_then(|j| errand(j.0));
        let lacks = act::lacks(bot)?;
        let want: u32 = lacks.iter().map(|l| l.1).sum();
        let (mut bench, mut why) = (None, "準備裝備");
        // 血或飽食不到一半，先處理食物，裝備、補鎬、種田都等一下
        let fed = act::has_food(bot);
        // 裝備齊了就不趕時間，夠飽的話血補到九成再出去
        w.low = act::low(*crate::MOST.lock().unwrap(), std::mem::take(&mut resting) || done && w.food >= 18);
        // 在水裡不能休息，血很少的話在外面休息也危險，先傳送回家。剛打完架伺服器不給傳，就隔兩秒再試
        if w.mouth.is_none() && w.ticks >= limp && flees_home(bot.health()?, w.low, float.is_some()) {
            limp = w.ticks + 40;
            if crate::go::retreat(bot).await? {
                println!("        血剩 {:.1}，傳送回家", bot.health()?);
                (roamed, job, no, back) = (true, None, 0, w.ticks);
                continue;
            }
        }
        if float.is_none() && let Some(a) = task::recover(&w, &Near::new(&w), can, fed) { resting = a == WAIT; (bench, why) = (Some(a), if a == WAIT { "休息回血" } else { mood::say(bot, Mood::Hungry); "先找食物" }); }
        let weak = bench.is_some() || task::weak(&w) && fed;
        if !weak && prepare > 0 && w.foes.is_empty() && float.is_none() {
            match act::wear(bot, me).await {
                Ok(0) => {}
                Ok(n) => { println!("        穿上 {n} 件裝備"); continue; }
                Err(e) => { println!("        {e}，這場不再試"); prepare = 0; continue; }
            }
            // 照順序一件一件做，鐵錠不夠下一件就先去湊。都齊了再用鑽石做更好的
            let next = match lacks.first() { Some(l) => Some(l.0).filter(|_| l.1 <= w.inv[INGOT]), None => act::gems(bot, w.inv[DIAMOND])? };
            if let Some(what) = next {
                let stick = matches!(what, ItemKind::IronSword | ItemKind::DiamondSword) && w.inv[STICK] == 0;
                let wood = act::planks_for(what);
                if !stick && w.inv[PLANK] >= wood && w.near(Block::Table) && !act::cannot(bot, &w)? >> 8 & 1 == 1 {
                    match act::forge(bot, &w, me, what).await {
                        Ok(()) => { println!("        做好 {}", what.to_str()); mood::say(bot, Mood::Made); prepare = PREPARE; }
                        Err(e) => { println!("        {} 沒做成：{e}", what.to_str()); prepare = prepare.saturating_sub(20); }
                    }
                    continue;
                }
                // 鑽石裝有家就回家做，不在外面找木頭
                if lacks.is_empty() && house { bench = None; } else { bench = task::bench(&w, &Near::new(&w), can, stick, wood); }
                prepare -= bench.is_some() as u32; // 躲怪物的時候不算
            }
        }
        // 現在能不能用魔法，和看得到又夠遠的怪物。太近的話來不及進技能模式，照原本的打。
        // 地底也用：真伺服器的時間停在中午，怪物幾乎都在洞裡
        let able = step >= magic && float.is_none() && bot.health()? > act::HURT && crate::magic::learned() && (act::menace(bot, act::HORDE)?.is_empty() || crate::magic::NINTH.load(Relaxed) && crate::brawl::nerve(bot)?)
            && { let bad = act::elites(bot, 24.)?; bad.is_empty() || crate::magic::NINTH.load(Relaxed) && crate::brawl::nerve(bot)? || crate::go::escape(bot, &fence, &bad, 12.)?.is_some() }; // 真的發生過：在直井裡對精英怪用魔法，退不開，4 秒就死了
        let aim = if able { crate::magic::marks(bot)?.into_iter().next().filter(|f| f.0 >= crate::magic::least(f.3, w.mouth.is_some())) } else { None };
        // 近的普通怪直接用劍，兩三下就倒。用魔法打一場平均要 20 秒，打的時候又什麼都不能做
        let bold = act::bold(bot)?;
        let aim = aim.filter(|f| f.3 == Kind::Creeper || f.0 > CHARGE || !bold || w.mouth.is_some() || step < charge);
        // 探險的路上有普通怪物，血夠又不餓就去打，順便練等級。走到看得見，下面的魔法就會開打
        let healthy = bot.health()? >= *crate::MOST.lock().unwrap() * 0.8 && w.food >= 12;
        if (on == Some(ROAM) || done && bold) && !weak && healthy && aim.is_none() && w.ticks >= prowl && w.foes.is_empty() && float.is_none() && crate::magic::learned() && act::menace(bot, act::HORDE)?.is_empty() {
            // 在忙別的事，就只打順路的
            if let Some(&foe) = act::prey(bot)?.first().filter(|f| on == Some(ROAM) || f.distance_squared_to(me) <= 16 * 16) {
                act::halt(bot, me).await?;
                let went = crate::go::chase(bot, &fence, foe, 4).await;
                chase += 1;
                if went.is_ok() {
                    if chase == 1 { println!("[{}] 第 {} 步  練等級：去找 {} {} {} 的怪物", online(&state.0.lock().unwrap()), step + 1, foe.x, foe.y, foe.z); }
                    state.0.lock().unwrap().doing = "練等級".into();
                    mood::think(bot, "練等級");
                }
                // 走不到，或追了 15 段還沒打到，就一分鐘後再說
                if went.is_err() || chase >= 15 { (prowl, chase) = (w.ticks + 1200, 0); }
                if see::block_at(bot.position()?) != me { no = 0; continue; }
            }
        }
        // 鎬快用完了就先補一把，不然會困在地底用手挖。往地底找岩漿時有鑽石鎬可以用，不為了這個爬出去砍樹
        // 去挖石頭的話材料都帶著，剩最後一把時會自己當場做，見 trek.rs。
        // 真的發生過：石鎬還能用 124 次就插隊補鎬，補完重新選，選了回家，230 個只挖到 81 個
        let own = busy && miner.digs() && crate::trek::spare(bot)? > 0;
        if !weak && !own && !(busy && see::lasts(bot, ItemKind::DiamondPickaxe)? > act::KEEP) && w.foes.is_empty() && float.is_none() {
            match task::spare(&w, &Near::new(&w), can, patching) {
                // 領地裡不能放工作台，回家做比較快。真的發生過：在領地裡一直來回走，等著放工作台
                Some(_) if tidy != 0 && house && !busy && w.ticks >= gemmed && !w.near(Block::Table) => { println!("        鎬快用完了，這裡不能放工作台，回家做"); back = w.ticks; continue; }
                Some(a) if spare > 0 => { spare -= 1; patching = true; (bench, why) = (Some(a), "補鎬"); }
                Some(_) => {}
                None => (spare, patching) = (SPARE, false),
            }
        }
        // 地底太黑就插火把。煤留 2 塊燒東西。往地底找岩漿時整路都封著，不用插
        if !weak && !busy && bench.is_none() && step >= torch && w.foes.is_empty() && float.is_none() && { let world = bot.world()?; let world = world.read(); crate::light::dark(|p| world.get_block_state(p), me) } {
            if act::count(bot, &ItemKind::Torch.into())? > 0 {
                match crate::light::place(bot, me, w.dir).await {
                    Ok(at) => {
                        println!("        插火把在 {} {} {}", at.x, at.y, at.z);
                        let mut log = state.0.lock().unwrap();
                        log.doing = "插火把".into();
                        mood::think(bot, &log.doing);
                        log.fence.lit.insert(at);
                        crate::light::save(&log.fence.lit);
                    }
                    Err(e) => { println!("        {e}"); torch = step + 15; }
                }
                (job, no) = (None, 0);
                continue;
            }
            if w.inv[COAL] >= 3 {
                if w.inv[STICK] > 0 {
                    match act::torches(bot, me).await {
                        Ok(()) => println!("        做好 4 支火把"),
                        Err(e) => { println!("        沒做成火把：{e}"); torch = step + 50; }
                    }
                    (job, no) = (None, 0);
                    continue;
                }
                let a = if w.inv[PLANK] >= 2 { 6 } else { 5 };
                if w.inv[PLANK] + w.inv[LOG] * 4 >= 10 && can >> a & 1 == 1 { (bench, why) = (Some(a), "做火把"); }
            }
        }
        // 有鐵礦要燒卻沒有煤，木頭又夠：放個熔爐，等一下就能燒炭
        if !done && !weak && bench.is_none() && cook > 0 && w.foes.is_empty() && float.is_none() && w.inv[ORE] >= 4 && act::can_char(&w) && act::furnace(bot, &w)?.is_none() {
            cook -= 1;
            (bench, why) = (task::stove(&w, &Near::new(&w), can, true), "準備燒炭");
        }
        // 沒有煤也沒有炭，身邊又剛好有熔爐：把原木燒成炭
        if bench.is_none() && cook > 0 && w.foes.is_empty() && float.is_none() && act::can_char(&w) {
            if let Some(at) = act::furnace(bot, &w)? {
                state.0.lock().unwrap().doing = "燒炭".into();
                mood::think(bot, "燒炭");
                match act::char(bot, &w, me, at).await {
                    Ok(n) => println!("        燒好 {n} 塊炭"),
                    Err(e) => { println!("        沒燒成炭：{e}"); cook = cook.saturating_sub(20); }
                }
                (job, no) = (None, 0);
                continue;
            }
        }
        // 有生肉就煮熟再吃。還不餓就等湊多一點再一起煮
        let raw = act::raw(bot)?;
        if !busy && bench.is_none() && cook > 0 && w.foes.is_empty() && float.is_none() && (raw >= 4 || raw > 0 && bot.hunger()?.food <= 17) {
            cook -= 1;
            let fuel = act::has_fuel(&w, raw);
            if let Some(at) = act::furnace(bot, &w)?.filter(|_| fuel) {
                {
                    let mut log = state.0.lock().unwrap();
                    log.doing = "煮肉".into();
                    mood::think(bot, &log.doing);
                    println!("[{}] 第 {} 步  煮肉", online(&log), step + 1);
                }
                match act::cook(bot, &w, me, at).await {
                    Ok(n) => { println!("        煮熟 {n} 塊肉"); cook = COOK; }
                    Err(e) => { println!("        沒煮成：{e}"); cook = cook.saturating_sub(20); }
                }
                (job, no) = (None, 0);
                continue;
            }
            (bench, why) = (task::stove(&w, &Near::new(&w), can, fuel), "準備煮肉");
        }
        // 身上沒什麼吃的就種小麥。先有石鎬再說，不然空手開場會花好幾分鐘找草
        // 裝備齊了以後，AI 選了顧田才做
        if (!done || on == Some(TEND) && w.mouth.is_none()) && w.left[1] + w.left[2] > 0 && bench.is_none() && w.foes.is_empty() && float.is_none() {
            let did = farmer.next(bot, &fence, &w, me, can).await;
            {
                let mut log = state.0.lock().unwrap();
                log.fence.farms = farmer.farms.clone();
                if let Ok(Next::Did(what)) = did {
                    let doing = format!("種田：{what}");
                    if log.doing != doing { println!("[{}] 第 {} 步  {doing}", online(&log), step + 1); }
                    log.doing = doing;
                    mood::think(bot, &log.doing);
                }
            }
            match did {
                Ok(Next::Rest) => if done { (nap[1], job) = (w.ticks + 1200, None); }
                Ok(Next::Act(a)) => (bench, why) = (Some(a), "種田"),
                // 收成一次會多很多種子，不是別人給的
                Ok(Next::Did(what)) => { if !done || what == crate::farm::DONE { job = None; } (roamed, no) = (true, 0); all = crate::bag(bot)?; continue; }
                Err(e) => { println!("        {e}"); roamed = true; (job, no) = (None, 0); all = crate::bag(bot)?; continue; }
            }
        }
        // 裝備齊了、沒有別的急事就養動物
        if done && !weak && bench.is_none() && w.mouth.is_none() && w.foes.is_empty() && float.is_none() {
            match rancher.step(bot, &fence, w.ticks).await {
                Ok(false) => {}
                Ok(true) => { state.0.lock().unwrap().doing = "養動物".into(); mood::think(bot, "養動物"); roamed = true; (job, no) = (None, 0); all = crate::bag(bot)?; continue; }
                Err(e) => { println!("        養動物：{e}"); roamed = true; (job, no) = (None, 0); all = crate::bag(bot)?; continue; }
            }
        }
        // 能去挖石頭嗎。剛回家清完背包、補好鎬要去挖的，別的都先等
        let mine = w.ticks >= mason && ledger.rock().is_some() && miner.unfit(bot, w.ticks)?.is_none();
        let free = done && !weak && !(mine && packed) && job.is_none() && bench.is_none() && w.mouth.is_none() && w.foes.is_empty() && float.is_none() && !miner.busy(w.ticks);
        // 挖黏土和沙子是傳送回屋裡的，先走到門外再找下一件事。真的發生過：挖完黏土直接要去找牛，
        // 在屋裡說四面都走不出去，又從頭回家一趟
        if free && crate::build::indoors(see::block_at(bot.position()?)) {
            if let Err(e) = crate::home::leave(bot).await { println!("        走不出門：{e}"); }
            (roamed, all) = (true, crate::bag(bot)?);
            if !crate::build::indoors(see::block_at(bot.position()?)) { no = 0; continue; }
        }
        // 蓋東西缺的先去拿，再來才是賺錢。排在釣魚和挖石頭後面的話，會一直輪不到。
        // 真的量過：有找材料這條規則以後玩了 44 小時，沙子一次都沒挖，在附近探險只有 5 分鐘
        if free && aim.is_none() && w.ticks >= sandy && (ledger.lack.contains_key("glass") || ledger.lack.contains_key("sand")) && crate::boxes::holds("sand") == 0 && act::count(bot, &ItemKind::Sand.into())? == 0 && act::menace(bot, act::WARY)?.is_empty() {
            state.0.lock().unwrap().doing = "挖沙子".into();
            if let Err(e) = crate::manor::sand(bot).await { println!("        沒挖成沙子：{e}"); sandy = w.ticks + HOUR; }
            (roamed, no, all) = (true, 0, crate::bag(bot)?);
            continue;
        }
        // 紅磚要的黏土。家裡還有一堆沒燒的就先不去
        if free && aim.is_none() && healthy && w.ticks >= muddy && let Some(&n) = ledger.lack.get("clay_ball") && crate::boxes::holds("clay_ball") < crate::clay::PILE && act::menace(bot, act::WARY)?.is_empty() {
            state.0.lock().unwrap().doing = "挖黏土".into();
            muddy = w.ticks + HOUR / 4;
            if let Err(e) = crate::clay::haul(bot, n).await { println!("        沒挖成黏土：{e}"); muddy = w.ticks + HOUR; }
            (roamed, no, all) = (true, 0, crate::bag(bot)?);
            continue;
        }
        if free && (ledger.idle || ledger.lack.contains_key("sugar_cane") || crate::feast::game(&ledger.lack)) && healthy && w.ticks >= seeking && crate::forage::seek(&ledger.lack, act::count(bot, &ItemKind::Shears.into())? > 0) {
            println!("        出門找缺的花和甘蔗這些");
            (seek, job) = (true, Some((WANDER, task::limit(WANDER))));
            bot.wait_ticks(1).await;
            continue;
        }
        // 再去釣魚，釣到的回家賣。已經決定要做別的就不去。真的發生過：剛說要去挖石頭，就先跑去釣魚 10 分鐘，石頭也忘了挖
        // 能去挖石頭就先挖，比較賺也缺。真的發生過：清完背包出門要去挖，先被抓去釣了 10 分鐘，回來鎬又不夠了
        if free && ledger.idle && !mine && w.ticks >= angling && crate::fish::rod(bot)? {
            state.0.lock().unwrap().doing = "釣魚".into();
            mood::think(bot, "釣魚");
            angling = w.ticks + HOUR / 4;
            if let Err(e) = crate::fish::trip(bot).await { println!("        沒釣成：{e}"); angling = w.ticks + HOUR; }
            (job, roamed, no, all) = (None, true, 0, crate::bag(bot)?);
            continue;
        }
        // AI 選了挖岩漿：知道哪裡有池子就去，不知道就往地底挖
        if on == Some(DELVE) && healthy && bench.is_none() && (busy || w.mouth.is_none()) && (w.foes.is_empty() || miner.digs() && !busy && crate::nether::quiet(bot)?) && float.is_none() {
            let did = miner.step(bot, &fence, w.ticks).await;
            if let Err(e) = &did { println!("        做黑曜石：{e}"); }
            if !matches!(did, Ok(false)) {
                let what = if miner.digs() { "挖蓋東西的石頭" } else if miner.busy(w.ticks) { "往地底找岩漿" } else { "做黑曜石" };
                state.0.lock().unwrap().doing = what.into(); mood::think(bot, what); roamed = true; no = 0; all = crate::bag(bot)?;
                job = job.map(|(t, n)| (t, n - 1)).filter(|j| j.1 > 0 && miner.busy(w.ticks));
                continue;
            }
            (nap[2], job) = (w.ticks + 1200, None);
        }
        // 沒有正在準備什麼，就把用完的工作台和熔爐收回來。沒事做的時候，以前留在路邊的也順路收
        if bench.is_none() && job.is_none() && !weak && w.foes.is_empty() && float.is_none() {
            let reach = if done && w.mouth.is_none() { crate::reclaim::DETOUR } else { 4 };
            if crate::reclaim::sweep(bot, &fence, reach, w.inv[ORE] > 0 || raw > 0).await? { state.0.lock().unwrap().doing = "回收工作台和熔爐".into(); (roamed, no) = (true, 0); all = crate::bag(bot)?; continue; }
        }
        // 沒急事的時候，隔一陣子專程去收地面上以前留下的，收幾個就回家
        if done && !weak && healthy && w.ticks >= tidying && bench.is_none() && job.is_none() && w.mouth.is_none() && w.foes.is_empty() && aim.is_none() && float.is_none() && !act::full(bot)? && act::menace(bot, act::WARY)?.is_empty() && crate::will::due("reclaim") && crate::reclaim::waiting(me) {
            println!("[{}] 第 {} 步  專程去收以前留下的工作台和熔爐", online(&state.0.lock().unwrap()), step + 1);
            state.0.lock().unwrap().doing = "回收工作台和熔爐".into();
            mood::think(bot, "回收工作台和熔爐");
            // 真的發生過：剩下的都埋在地底，一天去了 28 趟、花 16 分鐘，一個都沒收到。空手就隔久一點再去
            let got = crate::reclaim::errand(bot, &fence).await.unwrap_or_else(|e| { println!("        回收：{e}"); 0 });
            println!("        這趟少了 {got} 個，下次最快 {} 分鐘後", crate::will::went("reclaim", got > 0));
            let now = TICKS.load(Relaxed) - begin;
            (tidying, back, roamed, no) = (now + crate::reclaim::EVERY, now, true, 0);
            all = crate::bag(bot)?;
            continue;
        }
        // 收田被怪物打斷的，打完就回去撿，五分鐘就不見了
        if !weak && bench.is_none() && w.mouth.is_none() && w.foes.is_empty() && float.is_none() && crate::farm::spilt(bot)?.is_some() && act::menace(bot, act::HORDE)?.is_empty() {
            println!("[{}] 第 {} 步  回田裡撿東西", online(&state.0.lock().unwrap()), step + 1);
            state.0.lock().unwrap().doing = "回田裡撿東西".into();
            mood::think(bot, "回田裡撿東西");
            act::halt(bot, me).await?;
            if let Err(e) = crate::farm::gather(bot).await { println!("        沒撿完：{e}"); }
            (roamed, job, no, all) = (true, None, 0, crate::bag(bot)?);
            continue;
        }
        // 身上有抽獎鑰匙，人在領地裡就去抽
        if done && !weak && healthy && bench.is_none() && w.mouth.is_none() && w.foes.is_empty() && float.is_none() && crate::lucky::ready(bot)? {
            println!("[{}] 第 {} 步  拿鑰匙去抽獎", online(&state.0.lock().unwrap()), step + 1);
            state.0.lock().unwrap().doing = "抽獎".into();
            mood::think(bot, "抽獎");
            if let Err(e) = crate::lucky::draw(bot, &fence).await { println!("        抽獎：{e}"); }
            (roamed, no, all) = (true, 0, crate::bag(bot)?);
            continue;
        }
        // 地面幾乎沒有普通怪，在家的時候隔一陣子就去地底狩獵點練等級。這是習慣，不用 AI 選
        if done && !weak && healthy && bench.is_none() && w.mouth.is_none() && w.foes.is_empty() && float.is_none() && crate::magic::learned() && hunter.due(w.ticks) && land.as_ref().is_some_and(|l| l.holds(me)) && crate::will::due("hunt") {
            // 真的發生過：收完田 36 格全滿就去狩獵，打到的東西一樣都撿不起來
            if w.ticks >= emptied && act::room(bot)? < SPACE && crate::hunt::able(bot).is_ok() {
                emptied = w.ticks + HOUR / 6;
                if unload(bot, "去狩獵").await? { (roamed, no, all) = (true, 0, crate::bag(bot)?); continue; }
            }
            println!("[{}] 第 {} 步  地底狩獵  血 {:.1} 座標 {} {} {}", online(&state.0.lock().unwrap()), step + 1, bot.health()?, me.x, me.y, me.z);
            state.0.lock().unwrap().doing = "地底狩獵".into();
            mood::think(bot, "練等級");
            let went = crate::hunt::able(bot);
            let (could, before) = (went.is_ok(), crate::hunt::KILLED.load(Relaxed));
            let did = match went { Ok(()) => crate::hunt::trip(bot, &fence, crate::hunt::LONG).await, e => e };
            if let Err(e) = did { println!("        狩獵：{e}"); }
            // 挖到一半沒回到家的話，照平常在地底的規則處理
            let hp = bot.health()? / *crate::MOST.lock().unwrap();
            hunter.done(TICKS.load(Relaxed) - begin, could, hp);
            if could {
                (fought, back) = (true, TICKS.load(Relaxed) - begin);
                // 真的發生過：51 趟一共 185 分鐘，一隻都沒打到，還是每半小時就去一次
                let won = crate::hunt::KILLED.load(Relaxed) > before;
                println!("        {}，下次狩獵最快 {} 分鐘後", if won { "有打到" } else { "空手回來" }, crate::will::went("hunt", won));
            }
            (roamed, job, no) = (true, None, 0);
            all = crate::bag(bot)?;
            continue;
        }
        // AI 選了探險：往沒看過的地方走一段，看得到可以打的就停下來先打。
        // 白天的蜘蛛不算在 w.foes 裡，不看 aim 的話會一直出發又停下來
        if on == Some(ROAM) && !weak && bench.is_none() && w.mouth.is_none() && w.foes.is_empty() && aim.is_none() && act::menace(bot, act::CLOSE)?.is_empty() {
            // 該去地獄或終界了嗎？她選了探險，就去那裡探險
            if healthy && !seek && let Some(trip) = crate::will::pick(bot, (most().saturating_sub(w.ticks) / 1200) as u64)? {
                println!("[{}] 第 {} 步  她決定{}  血 {:.1}", online(&state.0.lock().unwrap()), step + 1, trip.label(), bot.health()?);
                state.0.lock().unwrap().doing = trip.label().into();
                mood::think(bot, trip.label());
                if let Err(e) = crate::will::go(bot, trip).await { println!("        {e}"); }
                (roamed, job, no, all) = (true, None, 0, crate::bag(bot)?);
                continue;
            }
            if seek { seeking = w.ticks + if ledger.idle { HOUR / 4 } else { HOUR }; } // 真的走出去才算，半路被怪物打斷的再去一次
            // 路上有蓋東西缺的花、甘蔗、羊毛這些，就先過去拿
            match crate::forage::step(bot, &fence, &ledger.lack).await {
                Ok(false) => {}
                did => {
                    if let Err(e) = did { println!("        找材料：{e}"); }
                    state.0.lock().unwrap().doing = "找材料".into();
                    mood::think(bot, "找材料");
                    (roamed, no, all) = (true, 0, crate::bag(bot)?);
                    job = job.map(|(t, n)| (t, n - 1)).filter(|j| j.1 > 0);
                    continue;
                }
            }
            // 路上的村民也去換一次東西
            match crate::villager::step(bot, &fence, &ledger.lack, &ledger.need).await {
                Ok(false) => {}
                did => {
                    if let Err(e) = did { println!("        村民：{e}"); }
                    state.0.lock().unwrap().doing = "跟村民交易".into();
                    mood::think(bot, "跟村民交易");
                    (roamed, no, all) = (true, 0, crate::bag(bot)?);
                    job = job.map(|(t, n)| (t, n - 1)).filter(|j| j.1 > 0);
                    continue;
                }
            }
            let turn = course.next(me, crate::build::door().unwrap_or(me), &scout.seen);
            state.0.lock().unwrap().doing = "探險".into();
            println!("[{}] 第 {} 步  探險  血 {:.1} 座標 {} {} {}", online(&state.0.lock().unwrap()), step + 1, bot.health()?, me.x, me.y, me.z);
            mood::think(bot, "探險");
            // 現在不能用魔法的話，就不要為了怪物停下來
            let went = crate::go::patrol(bot, &fence, turn, LEG as f64, if able { 16. } else { 0. }).await;
            // 真的發生過：掉進凹地，每秒試一次，站在同一格 100 多秒。傳送回家再出門
            boxed = if went.as_ref().is_err_and(|e| e.to_string() == crate::go::BOXED) { boxed + 1 } else { 0 };
            if boxed >= 3 { println!("        走不出去，先回家"); (boxed, back) = (0, w.ticks); }
            if let Err(e) = went {
                println!("        {e}");
                if e.to_string() != crate::go::SPOTTED { bot.wait_ticks(20).await; }
                // 是精英怪就記住那裡，換個方向繞開
                else if let Some(&p) = act::menace(bot, act::WARY)?.first() { println!("        精英怪在 {} {} {}，繞開", p.x, p.y, p.z); course.avoid(p); }
            }
            (roamed, no, job) = (true, 0, job.map(|(t, n)| (t, n - 1)).filter(|j| j.1 > 0));
            continue;
        }
        if bench.is_some() && on != Some(TEND) { job = None; }
        // 人在外圍籬笆或小屋裡面，AI 走路不會開門，要先出去。探險和顧田自己會開，不用
        let works = bench.map_or(!done || job.is_some_and(|j| j.0 < task::AFTER), |a| a != WAIT);
        if step >= pent && works && w.mouth.is_none() && w.foes.is_empty() && float.is_none() && (crate::build::enclosed(me) || crate::build::cooped(bot)?.is_some()) {
            println!("        從{}的門出去", if crate::build::enclosed(me) { "外圍籬笆" } else { "小屋" });
            if let Err(e) = crate::build::go_out(bot, &fence).await { println!("        {e}"); pent = step + 30; }
            (roamed, no) = (true, 0);
            continue;
        }
        let more = job.filter(|j: &(usize, u32)| j.1 > 0).and_then(|(t, left)| Some((t, left, task::next(&w, &Near::of(&w, t), can, t)?)));
        // 做完了或做不下去，就讓 AI 選下一個任務
        let (t, left, (a, last)) = match (bench, more) {
            (Some(a), _) => (0, 0, (a, true)),
            (_, Some(m)) => m,
            // 挖石頭挖到一半被打斷，沒事了就接著挖，不重新選。條件要跟上面往地底挖的一樣，不然會一直空轉
            _ if busy && miner.digs() && healthy && w.foes.is_empty() && float.is_none() => {
                job = Some((DIG, QUARRY));
                bot.wait_ticks(1).await;
                continue;
            }
            _ => {
                let near = Near::new(&w);
                w.life = if done { Some(ledger.life(bot, &farmer, &miner, course.fresh(me, crate::build::door().unwrap_or(me), &scout.seen), w.ticks)?) } else { None };
                // 看到家被弄壞就馬上回去修，五分鐘內不再為了這個跑
                if done && ledger.hurt > 0 && w.ticks >= alarm && !stuck_out(float.is_some(), w.foes.is_empty()) {
                    println!("        看到家被弄壞 {} 格，回去修", ledger.hurt);
                    mood::say(bot, Mood::Broken);
                    (alarm, back, job) = (w.ticks + 6000, w.ticks, None);
                    bot.wait_ticks(1).await;
                    continue;
                }
                let can = (0..4).fold(can & !(0b1111 << VISIT) | w.legal() & 0b1111 << VISIT, |c, k| if w.ticks < nap[k] { c & !(1 << (VISIT + k)) } else { c });
                let mut legal = task::legal(&w, &near, can);
                // 田在長的時候不用去找動物，看得到的才打
                let rest = legal & !(1 << task::COW);
                if !done && w.cows.is_empty() && rest != 0 && farmer.growing(bot, me)? { legal = rest; }
                if !hunt && legal & !(1 << task::COW) != 0 { legal &= !(1 << task::COW); }
                // 裝備還沒做齊就不下去挖鑽石
                if want > 0 && legal & !(1 << task::GEM) != 0 { legal &= !(1 << task::GEM); }
                // 城牆缺的石頭要自己去挖。真的發生過：回家清完背包就忘了，一整晚一塊都沒挖
                let stone = done && w.ticks >= mason && w.foes.is_empty() && float.is_none() && w.mouth.is_none() && ledger.rock().is_some() && miner.unfit(bot, w.ticks)?.is_none();
                if stone { (mason, packed) = (w.ticks + HOUR / 6, false); }
                // 該去挖卻不去的話，說一次為什麼
                else if done && w.ticks >= mason && let Some((what, n)) = ledger.rock() && let Some(why) = miner.unfit(bot, w.ticks)? && why != barred { println!("        缺 {n} 個 {}，還沒去地底挖：{why}", what.to_str()); barred = why; }
                seek = false;
                let t = if stone { 1 } else if let Some(t) = (want > 0).then(|| task::outfit(&w, &near, can, want, fed, &stuck)).flatten() { t } else {
                    task::observe(&w, &near, &mut o);
                    sample(&net.forward(&o, legal).p, legal, &mut rng)
                };
                if done {
                    println!("[{}] 第 {} 步  她決定：{}", online(&state.0.lock().unwrap()), step + 1, TASK_NAMES[t]);
                    state.0.lock().unwrap().chose[t] += 1;
                    // 蓋房子缺的是橡木，所以指定去砍橡木
                    let calm = w.mouth.is_none() && float.is_none() && w.foes.is_empty() && aim.is_none() && act::menace(bot, act::WARY)?.is_empty();
                    // 蓋東西缺很多石頭的話，不撿地面上的，到地底挖一整趟
                    if t == 1 && let Some((what, n)) = ledger.rock() {
                        // 隔著石頭的怪物不算。真的發生過：腳下洞裡有一隻殭屍，就一直在地面上找深板岩，大道卡了半小時
                        let safe = w.mouth.is_none() && float.is_none() && aim.is_none() && act::menace(bot, act::WARY)?.is_empty() && crate::nether::quiet(bot)?;
                        // 背包太滿就先回家放東西，不然挖沒幾格就滿了
                        if miner.unfit(bot, w.ticks)?.is_none() && w.ticks >= emptied && act::room(bot)? < SPACE {
                            (emptied, mason, packed) = (w.ticks + HOUR / 6, 0, true); // 出門以後接著挖
                            if unload(bot, "去挖石頭").await? { (roamed, no, all) = (true, 0, crate::bag(bot)?); continue; }
                        }
                        if safe && miner.quarry(bot, what, n, w.ticks)? {
                            job = Some((DIG, QUARRY));
                            continue;
                        }
                        let bar = miner.unfit(bot, w.ticks)?;
                        let said = bar.clone().unwrap_or_else(|| if safe { "離家太遠".into() } else { "附近不安全".into() });
                        if said != barred { println!("        缺 {n} 個 {}，還沒去地底挖：{said}", what.to_str()); barred = said; }
                        // 離家太遠或附近不安全，就先回家，從家旁邊挖下去
                        if bar.is_none() && w.ticks >= fetch && !crate::build::indoors(me) {
                            (fetch, mason, packed) = (w.ticks + HOUR / 6, 0, true);
                            if crate::home::warp(bot).await? { crate::home::leave(bot).await?; (roamed, no, all) = (true, 0, crate::bag(bot)?); continue; }
                        }
                    }
                    if t == 0 && calm && w.life.is_some_and(|l| l.lack[0] > 0) {
                        state.0.lock().unwrap().doing = "砍木頭".into();
                        if let Err(e) = crate::manor::chop(bot, ledger.lack.get("oak_log").copied().unwrap_or(0)).await { println!("        沒砍成：{e}"); }
                        (roamed, no, all) = (true, 0, crate::bag(bot)?);
                        continue;
                    }
                }
                // 人在外圍籬笆裡面，要先開門出去
                if done && t < task::AFTER && step >= pent && w.mouth.is_none() && w.foes.is_empty() && float.is_none() && crate::build::enclosed(me) {
                    job = Some((t, task::limit(t)));
                    bot.wait_ticks(1).await;
                    continue;
                }
                if t == task::AFTER { miner.quit(w.ticks); (back, job) = (w.ticks, None); }
                // 真的發生過：在水裡選了回家，水裡不能回家，卻跳過上岸又馬上再選，選了 473 次，淹死了。
                // 現在回不去就照常往下走，先上岸、逃跑或打怪
                if t == task::AFTER && stuck_out(float.is_some(), calm) { (t, 0, (WAIT, true)) }
                else if t >= task::AFTER {
                    if t > task::AFTER { job = Some((t, task::limit(t))); }
                    bot.wait_ticks(1).await;
                    continue;
                } else {
                    // 只有剛失敗的那一步會一個都不能選，先隨便轉個方向
                    (t, task::limit(t), task::next(&w, &near, can, t).unwrap_or((can.trailing_zeros() as usize, true)))
                }
            }
        };
        // 身上有收回來的工作台或熔爐，就直接放，不用做新的
        let fire = bench.is_some() && why.starts_with("準備燒炭") | why.starts_with("準備煮肉") || bench.is_none() && TASK_NAMES[t] == "燒鐵錠";
        let ready = {
            let has = |k: ItemKind| act::count(bot, &k.into()).is_ok_and(|n| n > 0);
            let open = tidy == 0 && w.foes.is_empty() && float.is_none() && why != "做火把" && act::cannot(bot, &w)? >> 7 & 1 == 0;
            if open { crate::reclaim::handy(a, fire, (has(ItemKind::CraftingTable), has(ItemKind::Furnace)), (w.near(Block::Table), w.near(Block::Furnace)), w.inv[PLANK]) } else { a }
        };
        let (a, last) = if ready == a { (a, last) } else { (ready, bench.is_some()) };
        if bot.health()? <= act::HURT { mood::say(bot, Mood::Hurt); }
        // 打得贏的就主動上：看得到的普通怪，和落單、算過打得贏的精英怪。打到一半的精英怪不管餓不餓都打完
        if step >= charge && float.is_none() && (w.mouth.is_none() && !weak && bold || crate::brawl::nerve(bot)?) && let Some((far, at)) = crate::brawl::prey(bot, if step < magic { crate::act::WARY } else { CHARGE })? {
            println!("[{}] 第 {} 步  上去打 {far:.1} 格外的怪物  血 {:.1}", online(&state.0.lock().unwrap()), step + 1, bot.health()?);
            state.0.lock().unwrap().doing = "上去打怪物".into();
            mood::think(bot, "上去打怪物");
            act::halt(bot, me).await?;
            // 精英怪還沒過來，先吃一個金蘋果
            if far > 6. && crate::brawl::nerve(bot)? && !act::golden(bot)? && let Err(e) = act::gild(bot).await { println!("        金蘋果沒吃到：{e}"); }
            let went = if far > 5. {
                chased += 1;
                // 一直在跑、追不到的就算了，不然會追一整場
                if chased > CHASE { chased = 0; Err("追不到，先不追".into()) } else { crate::go::chase(bot, &fence, at, 4).await }
            } else {
                (fought, chased) = (true, 0);
                match tokio::time::timeout(Duration::from_secs(22), act::fight(bot, at)).await { Ok(did) => did, Err(_) => { bot.walk(azalea::WalkDirection::None); Err("這一回合沒打完".into()) } }
            };
            // 走不到或打不到，先照原本的做
            if let Err(e) = went { println!("        {e}"); charge = step + 10; }
            (roamed, job, no) = (true, None, 0);
            continue;
        }
        // 魔法放不了的時候，有弓有箭就用射的
        if aim.is_none() && step >= archery && !weak && float.is_none() && bot.health()? > act::HURT && crate::bow::armed(bot)? && act::menace(bot, act::HORDE)?.is_empty() && let Some(foe) = crate::magic::marks(bot)?.first().filter(|f| f.0 >= 7.) {
            println!("[{}] 第 {} 步  射 {:.1} 格外的怪物  血 {:.1}", online(&state.0.lock().unwrap()), step + 1, foe.0, bot.health()?);
            state.0.lock().unwrap().doing = "射箭".into();
            mood::think(bot, "射箭");
            let shot = crate::bow::duel(bot, 5.).await.unwrap_or_else(|e| { println!("        {e}"); 0 });
            archery = step + if shot == 0 { 20 } else { 2 };
            fought |= shot > 0;
            (roamed, job, no, all) = (true, None, 0, crate::bag(bot)?);
            continue;
        }
        // 怪物還有一段距離就用魔法打
        if let Some(foe) = aim {
            println!("[{}] 第 {} 步  用魔法打 {:.1} 格外的怪物  血 {:.1}", online(&state.0.lock().unwrap()), step + 1, foe.0, bot.health()?);
            state.0.lock().unwrap().doing = "用魔法打怪物".into();
            mood::say(bot, Mood::Magic);
            mood::think(bot, "用魔法打怪物");
            let shot = crate::magic::duel(bot, &fence).await?; // 離不開技能模式就什麼都不能做，只好結束
            println!("        放了 {shot} 次，血 {:.1}", bot.health()?);
            let left = !crate::magic::marks(bot)?.is_empty();
            if shot > 0 && !left { mood::say(bot, Mood::Won); }
            // 進不了技能模式，或放了很多次還打不死，就先做別的
            magic = step + if shot == 0 || shot >= 8 && left || crate::magic::dry() && !crate::magic::refill(bot).await.unwrap_or_else(|e| { println!("        {e}"); false }) { 10 } else { 2 };
            fought |= shot > 0;
            (prowl, chase) = (TICKS.load(Relaxed) - begin + 600, 0); // 等法力回來再找下一隻
            all = crate::bag(bot)?;
            (roamed, job, no) = (true, None, 0);
            continue;
        }
        // 打不到、牠卻打得到人，就走到牠看不到的地方。逃不掉又剩一半血，才圍起來
        let (go, wall) = pinned(step < charge, bot.health()?, *crate::MOST.lock().unwrap());
        if go && step >= dodge && w.mouth.is_none() && float.is_none() && let Some((far, at)) = crate::brawl::prey(bot, act::WARY)? {
            println!("[{}] 第 {} 步  打不到 {far:.1} 格外的怪物，離開牠  血 {:.1}", online(&state.0.lock().unwrap()), step + 1, bot.health()?);
            state.0.lock().unwrap().doing = "保命：離開打不到的怪物".into();
            mood::think(bot, "保命：離開打不到的怪物");
            act::halt(bot, me).await?;
            if crate::go::retreat(bot).await? { println!("        傳送回家躲開了，血 {:.1}", bot.health()?); }
            else if let Err(e) = crate::go::flee(bot, &fence, &[at], 24.).await {
                println!("        沒走掉：{e}");
                dodge = step + 4;
                if wall && w.inv[DIRT] + w.inv[COBBLE] >= 9 {
                    let first = (0..4).max_by_key(|&d| DIRS[d].0 * (at.x - me.x) + DIRS[d].1 * (at.z - me.z)).unwrap_or(0);
                    match act::shell(bot, see::block_at(bot.position()?), first).await {
                        Ok((put, shut)) => println!("        圍起來，放了 {} 塊，{}", put.len(), if shut { "四面都堵住了" } else { "還有洞" }),
                        Err(e) => println!("        沒圍起來：{e}"),
                    }
                }
            }
            (roamed, job, no, all) = (true, None, 0, crate::bag(bot)?);
            continue;
        }
        // 打不贏的精英怪就逃，牠們有 65 滴血以上。地面上往反方向衝刺；地底先堵住再往反方向挖。
        // 地底沒地方退，會多挨幾下，所以 brawl 算的時候傷害加倍，還是贏得了才打
        let mut bad = crate::brawl::dread(bot, act::WARY)?;
        let low = bot.health()? <= *crate::MOST.lock().unwrap() * 0.4;
        // 在地底，隔著石頭的也要躲，牠們的技能會穿牆。真的發生過兩次：挖通才看到，牠已經在 4 格外，逃不掉也圍不起來
        if bad.is_empty() && w.mouth.is_some() && !miner.busy(w.ticks) && !crate::brawl::nerve(bot)? { bad = act::elites(bot, 12.)?; }
        if bad.is_empty() && step > ran + 40 { runs = 0; }
        if !bad.is_empty() && (float.is_none() || w.mouth.is_none()) && step >= ran {
            runs += 1;
            if runs == 1 { crate::trace::mark(&format!("躲精英怪：血 {:.0}", bot.health()?)); }
            {
                let mut log = state.0.lock().unwrap();
                mood::say(bot, Mood::Scared);
                log.doing = "保命：逃離精英怪".into();
                mood::think(bot, &log.doing);
                println!("[{}] 第 {} 步  逃離精英怪  血 {:.1} 座標 {} {} {} 怪物在 {} {} {}", online(&log), step + 1, bot.health()?, me.x, me.y, me.z, bad[0].x, bad[0].y, bad[0].z);
            }
            // 那附近先不要再去，換一個方向走
            course.avoid(bad[0]);
            miner.avoid(bad[0]);
            if runs == 1 && crate::go::retreat(bot).await? {
                println!("        傳送回家躲開了，血 {:.1}", bot.health()?);
                (roamed, job, no, back, runs) = (true, None, 0, w.ticks, 0);
                continue;
            }
            // 戰鬥中不能傳送。邊跑邊再試，一脫離戰鬥就會傳回家
            let far = |bot: &Client| -> azalea::Result<bool> { let at = bot.position()?; Ok(crate::build::door().is_some_and(|d| d.center().distance_to(at) > 24.)) };
            let away = w.mouth.is_none() && far(bot)?;
            if away && runs > 1 { crate::ticket::run(bot, "/home estate"); }
            let fled = if w.mouth.is_none() { roamed = true; crate::go::flee(bot, &fence, &bad, 24.).await } else if !low { Err("沒地方逃，用打的".into()) } else if w.inv[WOOD_PICK..=IRON_PICK] != [0; 3] {
                let first = (0..4).max_by_key(|&d| DIRS[d].0 * (bad[0].x - me.x) + DIRS[d].1 * (bad[0].z - me.z)).unwrap_or(0);
                let shut = act::shell(bot, me, first).await;
                if let Ok((put, _)) = &shut { for p in put { w.placed(p.x - me.x + w.x, p.z - me.z + w.y, p.y); } }
                match shut {
                    Ok((_, true)) => { roamed = true; crate::go::tunnel(bot, &fence, &bad).await }
                    Ok(_) => Err("還有洞，先不挖".into()),
                    Err(e) => Err(e),
                }
            } else { Err("沒有鎬，挖不走".into()) };
            if away && runs > 1 && !far(bot)? && bot.position()?.distance_to(me.center()) > 40. {
                println!("        邊跑邊傳送回家，躲開了，血 {:.1}", bot.health()?);
                (roamed, job, no, back, runs) = (true, None, 0, w.ticks, 0);
                continue;
            }
            // 連逃 6 次還甩不掉，就換別的方法
            if runs >= 6 { (runs, ran) = (0, step + 30); }
            match fled {
                Ok(()) => { println!("        逃開了，血 {:.1}", bot.health()?); (job, no) = (None, 0); continue; }
                Err(e) => { println!("        沒逃掉：{e}"); ran = ran.max(step + 4); }
            }
            if see::block_at(bot.position()?) != me { (job, no) = (None, 0); continue; } // 走到一半的話，要重新看一次
        }
        // 在地底血剩四成以下，又逃不掉，才把自己圍起來回血。技能會穿牆，圍起來只是最後的辦法
        let near = w.foes.iter().filter(|f| (f.z - w.z).abs() <= 3).map(|f| (f.x - w.x, f.y - w.y)).filter(|d| d.0.abs().max(d.1.abs()) <= 6).min_by_key(|d| d.0.abs() + d.1.abs());
        if let Some((dx, dy)) = near && w.mouth.is_some() && float.is_none() && step >= walls && w.inv[DIRT] + w.inv[COBBLE] >= 9 && low {
            let first = (0..4).max_by_key(|&d| DIRS[d].0 * dx + DIRS[d].1 * dy).unwrap_or(0);
            {
                let mut log = state.0.lock().unwrap();
                log.doing = "保命：把自己圍起來".into();
                mood::think(bot, &log.doing);
                println!("[{}] 第 {} 步  把自己圍起來  血 {:.1} 座標 {} {} {}", online(&log), step + 1, bot.health()?, me.x, me.y, me.z);
            }
            match act::shell(bot, me, first).await {
                Ok((put, shut)) => {
                    // 記住是自己放的，之後才能挖掉
                    for p in &put { w.placed(p.x - me.x + w.x, p.z - me.z + w.y, p.y); }
                    println!("        放了 {} 塊，{}", put.len(), if shut { "四面都堵住了" } else { "還有洞" });
                    if shut {
                        match act::mend(bot).await { Ok(()) => println!("        血回到 {:.1}", bot.health()?), Err(e) => println!("        {e}") }
                    }
                    if put.is_empty() { walls = step + 4; }
                    // 真的發生過兩次：怪物站在缺口，圍不起來，剩 10 滴血還跑去挖石頭，被打死
                    if !shut && act::elite(bot)? {
                        walls = step + 1;
                        if crate::go::retreat(bot).await? { println!("        傳送回家躲開了，血 {:.1}", bot.health()?); (roamed, job, no, back, runs) = (true, None, 0, w.ticks, 0); continue; }
                        match act::duck(bot).await {
                            Ok(Some(put)) => {
                                println!("        往下挖兩格躲起來了，血 {:.1}", bot.health()?);
                                for p in &put { w.placed(p.x - me.x + w.x, p.z - me.z + w.y, p.y); }
                                if let Err(e) = act::mend(bot).await { println!("        {e}"); }
                                (roamed, job, no) = (true, None, 0);
                                continue;
                            }
                            Ok(None) => println!("        往下也躲不了"),
                            Err(e) => println!("        往下沒躲成：{e}"),
                        }
                        if see::block_at(bot.position()?) != me { (roamed, job, no) = (true, None, 0); continue; }
                    }
                    // 堵住了，或怪物還打不到，就重新看一次。不然往下走去打
                    if shut || !put.is_empty() && act::close(bot)?.is_none() { (job, no) = (None, 0); continue; }
                }
                Err(e) => { println!("        沒圍成：{e}"); walls = step + 4; }
            }
        }
        // 怪物已經貼上來就先打，除非躲得掉。AI 只看得到正前後左右的，斜的會漏掉
        if float.is_none() && let Some(at) = act::close(bot)? && act::stand(a, act::strong(bot)?, act::creeper(bot)?, at.y >= me.y + 2) {
            {
                let mut log = state.0.lock().unwrap();
                log.doing = "保命：打怪物".into();
                mood::think(bot, &log.doing);
                println!("[{}] 第 {} 步  打怪物  血 {:.1} 座標 {} {} {}", online(&log), step + 1, bot.health()?, me.x, me.y, me.z);
            }
            fought = true;
            // 一回合最多 6 秒，精英怪 15 秒，前面還可能先喝藥水、吃金蘋果
            match tokio::time::timeout(Duration::from_secs(22), act::fight(bot, at)).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => println!("        沒打到：{e}"),
                Err(_) => println!("        沒打到：22 秒內沒打完"),
            }
            (job, no) = (None, 0);
            continue;
        }
        // 想回家，怪物在旁邊又沒得打：試試傳送，沒在戰鬥就傳得走。
        // 真的發生過：躲在兩格深的洞裡，怪物在 3 格外看不到，站著等了 10 分鐘
        if done && t == task::AFTER && a == WAIT && float.is_none() && step >= plead {
            plead = step + 8;
            if crate::go::retreat(bot).await? {
                println!("        怪物在旁邊又打不到，先傳送回家，血 {:.1}", bot.health()?);
                (roamed, job, no) = (true, None, 0);
                continue;
            }
        }
        // 這幾件事前面沒做成，多半是有怪物在旁邊，先等一下
        let a = if a >= VISIT { WAIT } else { a };
        // 在水裡只能游，要做別的就先上岸再想
        if float.is_some() && (a > 3 || w.swims(w.front_of(a).0, w.front_of(a).1, w.z).is_none() && !w.free(w.front_of(a).0, w.front_of(a).1)) {
            shore(bot, &fence).await?;
            if crate::go::afloat(bot)?.is_none() { job = None; continue; }
        }
        if a < 4 { walked.push((me.x, me.z)); } else { walked.clear(); }
        if paces(&walked) && float.is_none() {
            walked.clear();
            turns += 1;
            // 每次換方向，也越走越遠，才不會又回到同一個地方
            let far = 12 * ((turns - 1) % 3 + 1);
            println!("[{}] 第 {} 步  在原地打轉，往別的方向走 {far} 格", online(&state.0.lock().unwrap()), step + 1);
            mood::say(bot, Mood::Lost);
            state.0.lock().unwrap().doing = "換個方向走".into();
            roamed = true;
            // 附近有怪物就往反方向走。真的發生過：旁邊有怪物又不能往下挖，在斜坡上下走了兩分鐘
            let foes: Vec<BlockPos> = w.foes.iter().map(|f| BlockPos::new(me.x + f.x - w.x, me.y + f.z - w.z, me.z + f.y - w.y)).collect();
            let went = if foes.is_empty() { crate::go::detour(bot, &fence, rng.below(360) as f64, far as f64).await } else { crate::go::flee(bot, &fence, &foes, 24.).await };
            boxed = if went.as_ref().is_err_and(|e| e.to_string() == crate::go::BOXED) { boxed + 1 } else { 0 };
            if let Err(e) = went { println!("        {e}"); }
            if (again(&mut spun, me) || boxed >= 3) && house { println!("        一直在原地打轉，先回家"); (boxed, back) = (0, w.ticks); }
            (job, no) = (None, 0);
            continue;
        }
        if bench.is_none() && want > 0 { stuck.note(&w, t); }
        if a == DOWN { w.mouth.get_or_insert(w.z); }
        job = (!last).then(|| (t, left - 1));
        {
            let mut log = state.0.lock().unwrap();
            let swim = a < 4 && w.swims(w.front_of(a).0, w.front_of(a).1, w.z).is_some();
            log.doing = format!("{}：{}", if bench.is_some() { why } else { TASK_NAMES[t] }, if swim { ["往上游", "往下游", "往左游", "往右游"][a] } else { ACTION_NAMES[a] });
            mood::think(bot, &log.doing);
            println!("[{}] 第 {} 步  {}  血 {:.1} 飽食 {} 座標 {} {} {} 時間 {}{}", online(&log), step + 1, log.doing, bot.health()?, bot.hunger()?.food, me.x, me.y, me.z, w.clock, if w.foes.is_empty() { String::new() } else { format!(" 怪物 {} 隻", w.foes.len()) });
        }
        let (start, t0) = (Instant::now(), TICKS.load(Relaxed));
        let did = act::act(bot, &w, &fence, me, a).await;
        let mut log = state.0.lock().unwrap();
        if t == task::COW || why == "先找食物" { w.seek(TICKS.load(Relaxed) - t0); }
        no = 0;
        if did.is_ok() {
            denied = 0;
            let (n, real, mini) = &mut log.spent[a];
            (*n, *real, *mini) = (*n + 1, *real + TICKS.load(Relaxed) - t0, *mini + w.ticks(a));
            crate::pace::note(&log.spent, false);
        }
        match did {
            Ok(()) if a == 7 => log.goals[3] = true,
            Ok(()) if a == 10 => log.goals[8] = true,
            Ok(()) if a == UP || a == CAP => w.put(a),
            Ok(()) => {}
            Err(f) if f.why == act::DISTURBED => { println!("        {}", f.why); job = None; }
            Err(f) => {
                if a == CAP { uncapped = step + 6; } // 多半是怪物卡在那裡，先打再說
                println!("        沒做成（{:.1} 秒）：{}", start.elapsed().as_secs_f32(), f.why);
                denied = if f.why == act::DENIED && crate::home::load().is_none() && crate::build::door().is_none() { denied + 1 } else { denied };
                (no, job) = (1 << a, None);
                if let Some(p) = f.shut { log.fence.shut.insert((p.x, p.z), SHUT); }
            }
        }
    }
    Ok(())
}

/// 泡在水裡就先上岸，快淹死就不玩了
async fn shore(bot: &Client, fence: &see::Fence) -> act::Try {
    if let Err(e) = crate::go::ashore(bot, fence).await {
        println!("        {e}");
        if bot.health()? <= 4. { return Err("快淹死了，先離線".into()); }
    }
    Ok(())
}

/// 前幾步每種東西最多有幾個。真的發生過：做石鎬的材料放在工作台上，還沒退回背包就數了一次，
/// 退回來被當成別人給的，43 個石頭就結束了一場
fn highest(all: &BTreeMap<&'static str, i32>, held: &std::collections::VecDeque<BTreeMap<&'static str, i32>>) -> BTreeMap<&'static str, i32> {
    let mut top = all.clone();
    for (&k, &n) in held.iter().flatten() { let t = top.entry(k).or_default(); *t = n.max(*t); }
    top
}
/// 連續追幾次還打不到就不追，一次走 4 步
const CHASE: u32 = 12;
/// 背包裡哪一種東西突然多了一大堆，和多了幾個
fn gift(had: &BTreeMap<&'static str, i32>, now: &BTreeMap<&'static str, i32>) -> Option<(&'static str, i32)> {
    now.iter().map(|(&k, n)| (k, n - had.get(k).unwrap_or(&0))).filter(|g| g.1 > if g.0.ends_with("_log") { crate::fell::MOST as i32 } else { GIFT }).max_by_key(|g| g.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 決定要挖以後，下一圈認得出來是往地底挖
    #[test]
    fn remembers_it_is_digging() {
        assert_eq!((errand(DIG), errand(task::AFTER), errand(0)), (Some(DELVE), Some(VISIT), None));
        assert!(TASK_NAMES[DIG].contains("岩漿"), "{}", TASK_NAMES[DIG]);
    }

    /// 餓到一半以下，遠處有怪物也要吃；怪物很近，或還沒那麼餓，就先顧怪物
    #[test]
    fn eats_when_hungry_even_with_far_monsters() {
        let at = |food: i32, far: Option<i32>| { let mut w = World::blank(); w.food = food; w.foes = far.map(|d| Foe { kind: Kind::Archer, x: w.x + d, y: w.y, z: w.z }).into_iter().collect(); w };
        assert!(may_eat(&at(20, None)) && may_eat(&at(9, Some(15))));
        assert!(!may_eat(&at(9, Some(4))) && !may_eat(&at(15, Some(15))));
    }
    /// 同一個坑第二次打轉就回家，別的地方不算
    #[test]
    fn goes_home_when_it_spins_twice() {
        let (pit, mut spun) = (BlockPos::new(-290, 50, -94), vec![]);
        assert!(!again(&mut spun, pit) && !again(&mut spun, pit.east(20)) && !again(&mut spun, pit.up(14)));
        assert!(again(&mut spun, BlockPos::new(-291, 49, -94)) && spun.is_empty());
    }
    /// 2026-12-28 淹死的那次：在水裡選了回家，要先上岸，不能一直重選；氣少了一定先浮上來
    #[test]
    fn does_not_drown_wanting_to_go_home() {
        assert!(stuck_out(true, true) && stuck_out(false, false) && !stuck_out(false, true));
        assert!(gasping(149) && gasping(-20) && !gasping(300) && !gasping(150));
        assert!(WAIT > 3, "在水裡遇到比 3 大的動作才會上岸");
    }
    /// 剩 1.9 滴血又在水裡，要回家；血夠就不用
    #[test]
    fn goes_home_when_nearly_dead() {
        assert!(pinned(true, 45., 69.5) == (true, false) && pinned(true, 30., 69.5) == (true, true) && pinned(false, 5., 69.5) == (false, false) && pinned(true, 69.5, 69.5) == (false, false));
        assert!(flees_home(1.9, 18, true) && flees_home(1.9, 18, false) && flees_home(17., 18, true));
        assert!(!flees_home(17., 18, false) && !flees_home(25., 18, true));
    }
    /// 真的發生過：為了躲怪物挖了 3 格深的洞，就被當成待在地底，傳送回家，出門又躲，一直重複
    #[test]
    fn climbs_out_of_a_shallow_hole() {
        assert!(!sunk(3, 0) && !sunk(4, 300), "自己爬出來");
        assert!(sunk(30, 0) && sunk(3, 600), "很深，或躲很久怪物都不走");
    }
    /// 真的發生過：在山坡上兩格之間來回走了一百多步
    #[test]
    fn notices_walking_in_circles() {
        let back: Vec<_> = (0..12).map(|n| (-383, -80 - n % 2)).collect();
        assert!(paces(&back));
        assert!(!paces(&back[..11]), "才剛開始");
        assert!(!paces(&(0..60).map(|n| (n, 0)).collect::<Vec<_>>()), "一直往前走");
        // 真的發生過：繞著同一棵樹走了 5 分鐘，一圈 10 格
        let ring = [(-253, -75), (-254, -75), (-255, -75), (-255, -76), (-255, -77), (-255, -78), (-254, -78), (-253, -78), (-253, -77), (-253, -76)];
        let round: Vec<_> = (0..40).map(|n| ring[n % 10]).collect();
        assert!(paces(&round) && !paces(&round[..39]));
    }

    #[test]
    fn stops_when_someone_hands_it_a_pile() {
        let bag = |b: &[(&'static str, i32)]| b.iter().copied().collect::<BTreeMap<_, _>>();
        let had = bag(&[("cobblestone", 65), ("iron_ingot", 1)]);
        // 真的發生過：一步多了 192 個鐵錠
        assert_eq!(gift(&had, &bag(&[("cobblestone", 65), ("iron_ingot", 193)])), Some(("iron_ingot", 192)));
        // 本來沒有的、迷你世界不認得的也算
        assert_eq!(gift(&had, &bag(&[("cobblestone", 65), ("emerald", 64)])), Some(("emerald", 64)));
        // 自己挖和做的，還有用掉的，不算
        assert_eq!(gift(&had, &bag(&[("cobblestone", 57), ("oak_planks", 4), ("stick", 4), ("diamond", 8)])), None);
        // 砍一棵大樹會一次多很多原木
        assert_eq!(gift(&had, &bag(&[("oak_log", 40)])), None);
        // 開場就帶著的不算
        assert_eq!(gift(&had, &had), None);
        // 剛剛還有 60 個，少掉又回來的不算；前幾步都沒有的才算
        let held = std::collections::VecDeque::from([bag(&[("cobbled_deepslate", 60)]), bag(&[("cobbled_deepslate", 17)])]);
        let now = bag(&[("cobbled_deepslate", 17)]);
        assert_eq!(gift(&now, &bag(&[("cobbled_deepslate", 60)])), Some(("cobbled_deepslate", 43)));
        assert_eq!(gift(&highest(&now, &held), &bag(&[("cobbled_deepslate", 60)])), None);
        assert_eq!(gift(&highest(&now, &held), &bag(&[("cobbled_deepslate", 60), ("diamond", 64)])), Some(("diamond", 64)));
    }
}
