//! 連進伺服器，印出座標、血量、飽食、背包。斷線就結束，不自動重連。
use azalea::prelude::*;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 沒設 MC_SERVER 就連本機測試伺服器
const LOCAL: &str = "127.0.0.1";

#[derive(Clone, Component, Default)]
struct State(Arc<Mutex<Log>>);

#[derive(Default)]
struct Log { since: Option<Instant>, ticks: u32, last: String }

#[tokio::main]
async fn main() {
    let server = std::env::var("MC_SERVER").unwrap_or_else(|_| LOCAL.into());
    println!("連到 {server}");
    ClientBuilder::new()
        .set_handler(handle)
        .reconnect_after(None::<Duration>)
        .start(Account::offline("bot"), server.as_str())
        .await;
}

async fn handle(bot: Client, event: Event, state: State) {
    let mut log = state.0.lock().unwrap();
    match event {
        Event::Spawn => {
            log.since.get_or_insert_with(Instant::now);
            println!("[{}] 進入世界", online(&log));
        }
        Event::Tick => {
            // 每秒看一次：有變就印，沒變也至少每 10 秒印一次
            log.ticks += 1;
            if log.ticks % 20 != 0 { return; }
            // Azalea 會丟掉 handler 回傳的錯誤，所以在這裡印出來
            let now = status(&bot).unwrap_or_else(|e| format!("讀不到狀態：{e}"));
            if now != log.last || log.ticks % 200 == 0 {
                println!("[{}] {now}", online(&log));
                log.last = now;
            }
        }
        Event::Death(_) => println!("[{}] 死了", online(&log)),
        Event::Disconnect(why) => {
            println!("[{}] 斷線：{}", online(&log), why.map_or("沒有說明原因".into(), |w| w.to_string()));
            bot.exit();
        }
        Event::ConnectionFailed(e) => {
            println!("連不上：{e}");
            bot.exit();
        }
        _ => {}
    }
}

/// 從第一次進入世界算起的在線時間，分:秒
fn online(log: &Log) -> String {
    let s = log.since.map_or(0, |t| t.elapsed().as_secs());
    format!("{:02}:{:02}", s / 60, s % 60)
}

fn status(bot: &Client) -> azalea::Result<String> {
    let p = bot.position()?;
    let menu = bot.menu()?;
    let mut bag = BTreeMap::new();
    for i in &menu.slots()[menu.player_slots_range()] {
        if i.is_present() { *bag.entry(i.kind().to_str()).or_insert(0) += i.count(); }
    }
    let bag: Vec<String> = bag.iter().map(|(k, n)| format!("{}×{n}", k.trim_start_matches("minecraft:"))).collect();
    Ok(format!(
        "座標 {:.2} {:.2} {:.2}  血 {:.1}  飽食 {}  背包 {}",
        p.x, p.y, p.z, bot.health()?, bot.hunger()?.food,
        if bag.is_empty() { "空的".into() } else { bag.join(" ") },
    ))
}
