//! 連進伺服器，印出座標、血量、飽食、背包，還有 AI 看到的四周。加上 play 就讓 AI 玩一場。
//! 加上 go 和座標就走過去，被埋住會自己挖出來；換成 way 就只印路線。
//! play 斷線會自己連回來，見 again.rs；其他的斷線就結束。
mod act;
mod again;
mod anvil;
mod beacon;
mod bed;
#[allow(dead_code)] // 有幾個函式只有測試在用
mod estate;
mod blaze;
mod bloom;
mod bow;
mod boxes;
mod brawl;
mod build;
mod chart;
mod claim;
mod clay;
mod coin;
mod daily;
mod deed;
mod dig;
mod dragon;
mod enchant;
mod end;
mod farm;
mod feast;
mod fish;
mod fell;
mod forage;
mod gab;
mod go;
mod grave;
mod grove;
mod hell;
mod home;
mod hunt;
mod light;
mod loft;
mod lucky;
mod magic;
mod manor;
mod menu;
mod mood;
mod nether;
mod north;
mod pace;
mod pack;
mod play;
mod points;
mod potion;
mod ranch;
mod reclaim;
#[cfg(test)]
mod scenes;
mod see;
mod smith;
mod soil;
mod stock;
mod swim;
mod ticket;
mod talk;
mod trace;
mod trek;
mod trial;
mod villager;
mod wings;
mod web;
mod will;
mod words;

use azalea::prelude::*;
use azalea::protocol::{address::{ResolvedAddr, ServerAddr}, packets::game::ClientboundGamePacket};
use azalea::core::attribute_modifier_operation::AttributeModifierOperation;
use azalea::ecs::{query::Added, system::Query};
use azalea::registry::builtin::Attribute;
use azalea::registry::data::WorldClock;
use azalea::registry::item::components::AttributeModifier;
use azalea::{DefaultPlugins, app::PluginGroup, bot::DefaultBotPlugins, logging::LogPlugin};
use mc_self_learn::{task::TASKS, world::{ACTIONS, DAY, GOALS}};
use std::collections::BTreeMap;
use std::net::ToSocketAddrs;
use std::sync::{Arc, Mutex, atomic::{AtomicU32, Ordering::Relaxed}};
use std::time::{Duration, Instant};

/// 沒設 MC_SERVER 就連本機測試伺服器
const LOCAL: &str = "127.0.0.1";
/// 登入以後，這麼久還沒進到遊戲就算連不上
const ENTER: Duration = Duration::from_secs(90);
/// 請伺服器送多遠的地圖，單位是 16 格。原本是 8，在家裡看不到外城北邊，不知道蓋好了沒。伺服器給的可能比較少
const VIEW: u8 = 12;
fn farther(app: &mut azalea::app::App) { app.add_systems(azalea::app::Update, |mut all: Query<&mut azalea::ClientInformation, Added<azalea::ClientInformation>>| for mut c in &mut all { c.view_distance = VIEW; }); }
/// 遊戲時鐘走了幾下
static TICKS: AtomicU32 = AtomicU32::new(0);
/// 伺服器說的時間：幾點、那時的 TICKS、一 tick 走多少。流速 0 是時間停住了。伺服器還沒說就當成中午
static CLOCK: Mutex<(u32, u32, f32)> = Mutex::new((6000, 0, 1.));
/// 血量上限，裝備和屬性點會改變它
static MOST: Mutex<f32> = Mutex::new(20.);
/// 伺服器說身上的護甲、韌性、血量上限：本來多少，和每一項加成
static BODY: Mutex<act::Body> = Mutex::new([(0., vec![]), (0., vec![]), (20., vec![])]);
/// 現在幾點：0 天亮，12000 太陽下山
fn clock() -> u32 { hour(*CLOCK.lock().unwrap(), TICKS.load(Relaxed)) }
fn hour((then, at, rate): (u32, u32, f32), now: u32) -> u32 { (then + (now.wrapping_sub(at) as f64 * rate as f64) as u32) % DAY }

#[derive(Clone, Component, Default)]
struct State(Arc<Mutex<Log>>);

#[derive(Default)]
struct Log {
    since: Option<Instant>, ticks: u32, last: String, map: String,
    /// 這幾個是 AI 在玩的時候才有
    doing: String, steps: u32, goals: [bool; GOALS], fence: see::Fence, dead: bool, over: bool,
    /// 每種動作做成幾次、真的花了幾 tick、迷你世界算幾 tick
    spent: [(u32, u32, u32); ACTIONS],
    /// 裝備齊了以後，每種任務選了幾次
    chose: [u32; TASKS],
}

#[tokio::main]
async fn main() {
    // 只重做真伺服器的重播網頁，不進伺服器
    if std::env::args().nth(1).as_deref() == Some("replay") { return trace::make(); }
    if playing() { again::watch(); }
    // 自己的程式出錯就直接離線，不然角色會呆站在原地被打
    let old = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |why| {
        old(why);
        let at = why.location().map_or("", |l| l.file()).replace('\\', "/");
        if !at.contains(".cargo") && !at.contains("rustc") && !at.ends_with("web.rs") { println!("程式出錯，先離線"); trace::last(&format!("程式出錯 {}:{}", at.rsplit('/').next().unwrap_or(""), why.location().map_or(0, |l| l.line()))); std::process::exit(if playing() { again::AGAIN } else { 101 }); }
    }));
    // 有設 MC_ACCOUNT 就用微軟帳號，第一次會印出網址讓你登入。
    // 名字隨便取，只用來記住是哪個帳號；token 存在 .minecraft/azalea-auth.json，不在 repo 裡
    let account = match std::env::var("MC_ACCOUNT") {
        Ok(name) => Account::microsoft(&name).await.unwrap_or_else(|e| {
            eprintln!("微軟帳號登入失敗：{e}\n卡在 Minecraft profile 的話，通常是登入的帳號沒有 Java 版，換一個帳號再試");
            // 剛斷線時網路可能還沒好，等一下再登入一次
            std::process::exit(again::failed())
        }),
        Err(_) => Account::offline("bot"),
    };
    // Azalea 用存好的登入時會漏裝這個，連正版伺服器就當掉。
    // 要放在登入之後：重新登入時它會自己裝，先裝好反而會害它當掉
    #[allow(deprecated)] // 跟 Azalea 裝的是同一個
    let _ = rustls::crypto::ring::default_provider().install_default();
    let server = std::env::var("MC_SERVER").unwrap_or_else(|_| LOCAL.into());
    let addr = resolve(&server);
    // 真的試過：伺服器沒開的時候，Azalea 只印一行就一直等，不會說連不上。所以先敲一下門，再看有沒有進去
    if let Err(e) = std::net::TcpStream::connect_timeout(&addr.socket, Duration::from_secs(10)) { println!("連不上 {server}：{e}"); std::process::exit(again::failed()); }
    again::yield_to(account.username(), &addr).await;
    std::thread::spawn(|| { std::thread::sleep(ENTER); if TICKS.load(Relaxed) == 0 { println!("{} 秒還沒進到遊戲，結束", ENTER.as_secs()); std::process::exit(again::failed()); } });
    println!("{} 連到 {server}", account.username());
    // 伺服器外掛自訂的附魔 Azalea 看不懂，每次進去會洗上百行錯誤，只關掉這一種
    let log = LogPlugin { filter: "azalea_registry::holder=off".into(), ..Default::default() };
    ClientBuilder::new_without_plugins()
        .add_plugins(DefaultPlugins.set(log))
        .add_plugins(DefaultBotPlugins)
        .add_plugins(swim::plugin)
        .add_plugins(wings::plugin)
        .add_plugins(pack::plugin)
        .add_plugins(farther)
        .set_handler(handle)
        .reconnect_after(None::<Duration>)
        .start(account, &addr)
        .await;
    std::process::exit(again::CODE.load(Relaxed));
}

/// Azalea 只試 DNS 回的第一個位址，碰到不通的 IPv6 就連不上。這裡跟原版一樣優先用 IPv4
fn resolve(server: &str) -> ResolvedAddr {
    let server = ServerAddr::try_from(server).expect("MC_SERVER 要寫成「網址」或「網址:埠」");
    let socket = (server.host.as_str(), server.port).to_socket_addrs().ok()
        .and_then(|a| a.max_by_key(|a| a.is_ipv4())).expect("查不到 MC_SERVER 的位址");
    ResolvedAddr { server, socket }
}

/// 屬性加上裝備那些加成以後是多少，算法照 Java 版
fn most(base: f64, more: &[AttributeModifier]) -> f64 {
    let sum = |op| more.iter().filter(|m| m.operation == op).map(|m| m.amount).sum::<f64>();
    let times: f64 = more.iter().filter(|m| m.operation == AttributeModifierOperation::AddMultipliedTotal).map(|m| 1. + m.amount).product();
    (base + sum(AttributeModifierOperation::AddValue)) * (1. + sum(AttributeModifierOperation::AddMultipliedBase)) * times
}
async fn handle(bot: Client, event: Event, state: State) {
    if let Event::Tick = event { TICKS.fetch_add(1, Relaxed); }
    if let Event::Packet(p) = &event && let ClientboundGamePacket::SetTime(t) = &**p {
        if let Some(c) = t.clock_updates.get(&WorldClock::Overworld) {
            *CLOCK.lock().unwrap() = ((c.total_ticks % DAY as u64) as u32, TICKS.load(Relaxed), c.rate);
        }
    }
    if let Event::Packet(p) = &event && menu::asked().is_some() { menu::heard(p); }
    if let Event::Packet(p) = &event {
        use azalea::protocol::packets::game::{c_boss_event::Operation, c_game_event::EventType};
        match &**p {
            ClientboundGamePacket::UpdateAttributes(u) if bot.minecraft_id().is_ok_and(|me| me == u.entity_id) => {
                if let Some(a) = u.values.iter().find(|a| a.attribute == Attribute::MaxHealth) { *MOST.lock().unwrap() = most(a.base, &a.modifiers) as f32; }
                // 走多快，衝刺的不算。停下來要算得準，見 act::steer
                if let Some(a) = u.values.iter().find(|a| a.attribute == Attribute::MovementSpeed) {
                    let calm: Vec<AttributeModifier> = a.modifiers.iter().filter(|m| !m.id.to_string().contains("sprint")).cloned().collect();
                    let (was, now) = (act::PACE.load(Relaxed), most(a.base, &calm).to_bits());
                    if now != was { act::PACE.store(now, Relaxed); println!("        走路速度變成 {:.4}", f64::from_bits(now)); }
                }
                // 伺服器算好的總和，看得出整套裝備真的擋多少
                for (n, what) in act::BODY.into_iter().enumerate() {
                    if let Some(a) = u.values.iter().find(|a| a.attribute == what) {
                        let mut all = BODY.lock().unwrap();
                        let was = most(all[n].0, &all[n].1);
                        all[n] = (a.base, a.modifiers.clone());
                        if (most(a.base, &a.modifiers) - was).abs() > 0.05 { let [a, t, h] = [0, 1, 2].map(|n| most(all[n].0, &all[n].1)); println!("        身上的總和：護甲 {a:.1}，韌性 {t:.1}，生命 {h:.1}"); }
                    }
                }
            }
            ClientboundGamePacket::ContainerSetData(d) if d.id < 3 => enchant::COST.lock().unwrap()[d.id as usize] = d.value,
            ClientboundGamePacket::MerchantOffers(m) => *villager::OFFERS.lock().unwrap() = Some(m.offers.clone()),
            ClientboundGamePacket::GameEvent(e) => match e.event { EventType::StartRaining => mood::RAIN.store(true, Relaxed), EventType::StopRaining => mood::RAIN.store(false, Relaxed), _ => {} },
            ClientboundGamePacket::ShowDialog(d) => ticket::shown(d),
            ClientboundGamePacket::SetEntityData(d) if bot.minecraft_id().is_ok_and(|me| me == d.id) => for i in &d.packed_items.0 { if let azalea::entity::EntityDataValue::Pose(p) = &i.value { talk::posed(*p); } },
            ClientboundGamePacket::TabList(t) => coin::hear(&format!("{}\n{}", t.header, t.footer)),
            ClientboundGamePacket::SetActionBarText(t) => *magic::BAR.lock().unwrap() = t.text.to_string(),
            ClientboundGamePacket::BossEvent(e) => match &e.operation {
                Operation::Add(a) => *magic::FOE.lock().unwrap() = Some(a.progress),
                Operation::UpdateProgress(p) => *magic::FOE.lock().unwrap() = Some(*p),
                Operation::Remove => *magic::FOE.lock().unwrap() = None,
                _ => {}
            },
            _ => {}
        }
    }
    // 玩家打的字不算伺服器的回答，不然有人剛好打數字，會被當成領地的價錢
    if let Event::Chat(c) = &event && !c.sender().is_some_and(|who| talk::real(&bot, &who)) { let l = c.message().to_string(); ticket::hear(&l); lucky::hear(&l); claim::hear(l); }
    let mut log = state.0.lock().unwrap();
    match event {
        Event::Spawn => {
            if log.since.is_none() {
                log.since = Some(Instant::now());
                log.doing = "站著".into();
                std::thread::spawn(watch);
                tokio::spawn(web::serve(bot.clone(), state.clone()));
                let trip = std::env::args().find_map(|a| [("rods:", "去地獄找要塞"), ("pearls:", "去地獄找終界珍珠"), ("end:", "找終界傳送門"), ("dragon:", "去打終界龍"), ("wings:", "去終界城找鞘翅"), ("hunt:", "地底狩獵")].into_iter().find(|t| a.starts_with(t.0)).map(|t| t.1));
                if playing() || trip.is_some() { tokio::spawn(trace::record(bot.clone(), state.clone(), trip)); }
                if playing() { tokio::spawn(play::play(bot, state.clone())); }
                else if let Some(todo) = menu::asked() { tokio::spawn(menu::show(bot.clone(), todo)); }
                else if let Some((to, really)) = going() { tokio::spawn(go::go(bot, state.clone(), to, really)); }
            }
            println!("[{}] 進入世界。四周的圖：上是北，．是草地，路是石頭地，擋是過不去的地方（水、懸崖、牆）", online(&log));
        }
        Event::Tick => {
            // 每秒看一次：有變就印，沒變也至少每 10 秒印一次
            log.ticks += 1;
            if log.ticks % 20 != 0 || playing() { return; } // AI 在玩的時候改成每一步印一行
            // Azalea 會丟掉 handler 回傳的錯誤，所以在這裡印出來
            let now = status(&bot).unwrap_or_else(|e| format!("讀不到狀態：{e}"));
            if now != log.last || log.ticks % 200 == 0 {
                println!("[{}] {now}", online(&log));
                log.last = now;
            }
            // 四周有變才印
            let map = see::look(&bot, &log.fence).map_or_else(|e| format!("看不到四周：{e}\n"), |w| see::draw(&w));
            if map != log.map {
                print!("{map}");
                log.map = map;
            }
        }
        // 看選單的時候，外掛的回答常常寫在聊天裡
        Event::Chat(c) if menu::asked().is_some() => println!("  聊天：{}", c.message()),
        Event::Chat(c) => if let (Some(who), text) = c.split_sender_and_content() { talk::hear(&bot, &who, &text, &mood::current(&log.doing), c.is_whisper()) },
        Event::Death(why) => {
            // 同一次死亡會來兩個事件，只有一個可能帶著伺服器寫的死因，所以兩個都印
            let why = why.map_or("沒有附死因".into(), |p| p.message.to_string());
            let at = bot.position().map_or("讀不到".into(), |p| format!("{:.1} {:.1} {:.1}", p.x, p.y, p.z));
            println!("[{}] 死了：{why}（座標 {at}）", online(&log));
            if !log.dead { grave::note(); }
            log.dead = true;
            brawl::rest(&bot, true);
        }
        Event::Disconnect(why) => {
            let why = why.map(|w| w.to_string());
            println!("[{}] 斷線：{}", online(&log), why.as_deref().unwrap_or("沒有說明原因"));
            if playing() && !log.over { again::lost(why.as_deref().unwrap_or("")); play::end(&mut log, &trace::plain(why)); }
            bot.exit();
        }
        Event::ConnectionFailed(e) => {
            println!("連不上：{e}");
            if playing() { again::lost(""); }
            bot.exit();
        }
        _ => {}
    }
}

/// 遊戲時鐘停了 10 秒就是程式卡死了，直接結束，不要讓角色一直站在那裡。
/// 要用獨立的執行緒，卡死的時候其他的都不會動
fn watch() {
    let mut last = None;
    loop {
        std::thread::sleep(Duration::from_secs(10));
        let now = Some(TICKS.load(Relaxed));
        if now == last {
            println!("程式卡住 10 秒，結束");
            trace::last("程式卡住 10 秒");
            std::process::exit(again::failed());
        }
        last = now;
    }
}

fn playing() -> bool { std::env::args().nth(1).as_deref() == Some("play") }

/// go 或 way 要去的座標，和是不是真的要走
fn going() -> Option<(azalea::BlockPos, bool)> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let really = match a.first()?.as_str() { "go" => true, "way" => false, _ => return None };
    let n: Vec<i32> = a[1..].iter().filter_map(|n| n.parse().ok()).collect();
    let [x, y, z] = n[..] else { println!("座標要寫三個整數，例如：go 10 64 -20"); std::process::exit(1) };
    Some((azalea::BlockPos::new(x, y, z), really))
}

/// 從第一次進入世界算起的在線時間，分:秒
fn online(log: &Log) -> String {
    let s = log.since.map_or(0, |t| t.elapsed().as_secs());
    format!("{:02}:{:02}", s / 60, s % 60)
}

fn status(bot: &Client) -> azalea::Result<String> {
    let p = bot.position()?;
    let bag: Vec<String> = bag(bot)?.iter().map(|(k, n)| format!("{k}×{n}")).collect();
    Ok(format!(
        "座標 {:.2} {:.2} {:.2}  血 {:.1}  飽食 {}  背包 {}",
        p.x, p.y, p.z, bot.health()?, bot.hunger()?.food,
        if bag.is_empty() { "空的".into() } else { bag.join(" ") },
    ))
}

/// 背包裡每種東西有幾個
fn bag(bot: &Client) -> azalea::Result<BTreeMap<&'static str, i32>> {
    let menu = bot.menu()?;
    let mut bag = BTreeMap::new();
    for i in &menu.slots()[menu.player_slots_range()] {
        if i.is_present() { *bag.entry(i.kind().to_str().trim_start_matches("minecraft:")).or_insert(0) += i.count(); }
    }
    Ok(bag)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 有的伺服器把時間停在中午（流速 0），不能自己往下數
    #[test]
    fn clock_follows_the_server() {
        assert_eq!(hour((6000, 100, 0.), 9100), 6000, "停住");
        assert_eq!(hour((6000, 100, 1.), 9100), 15000, "照常走");
        assert_eq!(hour((23000, 0, 1.), 2000), 1000, "過了一天");
    }
}
