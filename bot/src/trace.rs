//! 真伺服器的重播：每 2 秒記一筆她在哪裡、血量、在做什麼，存在 docs/games/，一場一個檔。
//! docs/ 會放上 GitHub Pages，網頁是 docs/index.html。每一行都是 L("…")，網頁才能直接載入，用檔案開也行
use crate::{State, build, hell, home, mood, see};
use azalea::prelude::*;
use std::{fs, io::Write, path::PathBuf, sync::Mutex, time::{Duration, Instant, SystemTime}};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/games");
/// 有哪幾場，網頁先讀這個
const LIST: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/list.js");
/// 這場的檔案，和什麼時候開始的
static NOW: Mutex<Option<(PathBuf, Instant)>> = Mutex::new(None);

#[derive(Clone, PartialEq, Default)]
struct Spot { at: [i32; 3], hp: String, food: u32, hell: bool, doing: String, mind: String }
/// 一行：秒數、座標、血、飽食、是不是在地獄、在做什麼、OS。後兩個跟上一筆一樣就留空，檔案才不會太大
fn line(t: u64, old: &Spot, new: &Spot) -> String {
    let clean = |old: &str, new: &str| if old == new { String::new() } else { new.replace(['\t', '\n', '\r'], " ") };
    format!("{t}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", new.at[0], new.at[1], new.at[2], new.hp, new.food, new.hell as u8, clean(&old.doing, &new.doing), clean(&old.mind, &new.mind))
}
fn wrap(s: &str) -> String { format!("L({})\n", serde_json::json!(s.trim_end_matches('\n'))) }
fn unwrap(l: &str) -> Option<String> { serde_json::from_str(l.strip_prefix("L(")?.strip_suffix(')')?).ok() }
fn add(s: &str) {
    let now = NOW.lock().unwrap();
    let Some((file, _)) = &*now else { return };
    if let Err(e) = fs::OpenOptions::new().append(true).open(file).and_then(|mut f| f.write_all(wrap(s).as_bytes())) { println!("        重播記不下來：{e}"); }
}
/// 特別的事，例如成績和這場怎麼結束的
pub fn mark(what: &str) {
    let Some(t) = NOW.lock().unwrap().as_ref().map(|n| n.1.elapsed().as_secs()) else { return };
    add(&format!("!\t{t}\t{what}\n"));
}

/// 程式要自己結束以前，記下為什麼。放在別的執行緒做，最多等一秒：卡死或出錯的時候，檔案可能正被鎖著。
/// 真的發生過：69 場裡有一大半沒有結束原因，不知道是程式自己停的，還是被關掉的
pub fn last(why: &str) {
    let what = format!("這場結束：{why}");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { mark(&what); let _ = tx.send(()); });
    let _ = rx.recv_timeout(Duration::from_secs(1));
}
/// 伺服器說的斷線原因。會公開在網頁上，所以網址和 IP 遮掉，太長的截短
pub fn plain(why: Option<String>) -> String {
    let Some(why) = why else { return "斷線（連線斷掉，伺服器沒說原因）".into() };
    let s: String = mask(&why).chars().take(60).collect();
    if s.is_empty() { plain(None) } else { format!("斷線（{s}）") }
}
/// 網址和 IP 遮掉
fn mask(s: &str) -> String {
    // 中文字中間沒有空格，所以碰到空格和中文都要切開
    s.split_whitespace().collect::<Vec<_>>().join(" ").split_inclusive(|c: char| !c.is_ascii_graphic()).map(|w| {
        let end = w.trim_end_matches(|c: char| !c.is_ascii_graphic()).len();
        if address(&w[..end]) { format!("…{}", &w[end..]) } else { w.into() }
    }).collect()
}
/// 一串英文、數字和符號裡面有沒有網址或 IP。IP 有四段，網址最後一段都是字母，所以版本號和 Lv.91 不會被遮掉
fn address(w: &str) -> bool {
    w.contains("://") || w.contains("::") || w.matches(':').count() > 6 || w.split(|c: char| !c.is_ascii_alphanumeric() && !"-_.".contains(c)).any(|p| {
        let all: Vec<&str> = p.trim_matches('.').split('.').collect();
        let end = all[all.len() - 1];
        all.iter().all(|a| !a.is_empty()) && (all.len() > 3 || all.len() > 1 && end.len() > 1 && end.chars().all(|c| c.is_ascii_alphabetic()))
    })
}
/// 她現在穿的和帶的，給網頁看附魔和加成。只留要看的，會公開所以網址遮掉
const GEAR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/gear.js");
fn gear(bot: &Client) -> azalea::Result<()> {
    use azalea::{entity::inventory::Inventory, inventory::Player};
    let menu = bot.query_self::<&Inventory, _>(|i| i.inventory_menu.clone())?;
    fn clean(v: &mut serde_json::Value) { match v { serde_json::Value::String(s) => *s = mask(s), serde_json::Value::Array(a) => a.iter_mut().for_each(clean), _ => {} } }
    let one = |n: usize| -> Option<serde_json::Value> {
        let mut all = crate::web::stack(menu.slot(n).filter(|i| i.is_present())?);
        let o = all.as_object_mut()?;
        o.retain(|k, v| ["id", "name", "n", "left", "most", "ench", "plus", "lore"].contains(&k.as_str()) && !v.is_null() && *v != 0);
        o.values_mut().for_each(clean);
        Some(all)
    };
    let worn: Vec<_> = Player::ARMOR_SLOTS.chain([Player::OFFHAND_SLOT]).map(one).collect();
    let bag: Vec<_> = Player::INVENTORY_SLOTS.filter_map(one).collect();
    let at = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let all = serde_json::json!({ "at": at, "worn": worn, "bag": bag });
    if let Err(e) = fs::write(format!("{GEAR}.new"), format!("window.GEAR={all}\n")).and_then(|_| fs::rename(format!("{GEAR}.new"), GEAR)) { println!("        裝備記不下來：{e}"); }
    Ok(())
}

/// 從進伺服器開始記，一直記到離線。trip 是有特別要做的事，不是自己玩
pub async fn record(bot: Client, state: State, trip: Option<&'static str>) {
    let start = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let file = PathBuf::from(DIR).join(format!("{start}.js"));
    if let Err(e) = fs::create_dir_all(DIR).and_then(|_| fs::write(&file, wrap(&format!("# {start}")))) { return println!("重播記不了：{e}"); }
    *NOW.lock().unwrap() = Some((file, Instant::now()));
    make();
    let (mut old, begun) = (Spot::default(), Instant::now());
    for n in 1u32.. {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let doing = trip.map_or_else(|| mood::current(&state.0.lock().unwrap().doing), |t| t.into());
        crate::talk::meet(&bot, &doing);
        mood::drift(&bot, &doing);
        crate::brawl::rest(&bot, false);
        if let Ok(new) = spot(&bot, doing) && new != old { add(&line(begun.elapsed().as_secs(), &old, &new)); old = new; }
        // 重播的底圖。剛上線附近還沒送來，等 20 秒
        if n >= 10 && n.is_multiple_of(5) { let _ = crate::chart::update(&bot).await; }
        // 剛上線背包還沒送來，等一分鐘
        if n % 150 == 30 { let _ = gear(&bot); }
        if n.is_multiple_of(150) { let _ = tokio::task::spawn_blocking(make).await; }
    }
}
fn spot(bot: &Client, doing: String) -> azalea::Result<Spot> {
    let p = see::block_at(bot.position()?);
    Ok(Spot { at: [p.x, p.y, p.z], hp: format!("{:.1}", bot.health()?), food: bot.hunger()?.food, hell: hell::inside(bot)?, doing, mind: mood::MIND.lock().unwrap().clone() })
}

/// 重新整理有哪幾場
pub fn make() { if let Err(e) = write() { println!("        重播的清單沒做成：{e}"); } }
fn write() -> std::io::Result<()> {
    let mut all: Vec<PathBuf> = fs::read_dir(DIR)?.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "js")).collect();
    all.sort();
    let (mut games, mut trips) = (vec![], vec![]);
    for f in all.iter().rev() { let s = fs::read(f)?; let s = String::from_utf8_lossy(&s); games.extend(brief(&s)); trips.extend(below(&s)); }
    let home = build::door().or(home::load().map(|h| h.0)).map(|p| [p.x, p.y, p.z]);
    fs::write(format!("{LIST}.new"), format!("LIST({})\n", serde_json::json!({ "games": games, "home": home, "nether": { "trips": trips, "gate": hell::gate(), "seen": crate::blaze::known().0, "fort": crate::blaze::known().1 } })).replace("},{", "},\n{"))?;
    fs::rename(format!("{LIST}.new"), LIST)
}
/// 一場裡進地獄的每一趟，新的在前：哪一場、走過的 [秒, x, y, z, 血]、最後怎樣。走不到 3 格又沒掉血的點省略
fn below(s: &str) -> Vec<serde_json::Value> {
    let rows: Vec<String> = s.lines().filter_map(unwrap).collect();
    let Some(start) = rows.first().and_then(|r| r.strip_prefix("# ")?.parse::<u64>().ok()) else { return vec![] };
    let mut trips: Vec<(Vec<[f64; 5]>, Option<String>)> = vec![];
    let mut inside = false;
    for r in &rows[1..] {
        let w: Vec<&str> = r.split('\t').collect();
        if w[0] == "!" { if let (Some(what), Some(t)) = (w.get(2).filter(|m| m.starts_with("地獄：") || m.contains("死了")), trips.last_mut()) { if t.1.is_none() && (inside || what.starts_with("地獄：")) { t.1 = Some(what.trim_start_matches("地獄：").to_string()); } } continue; }
        let n: Vec<f64> = [0, 1, 2, 3, 4].iter().filter_map(|&i| w.get(i)?.parse().ok()).collect();
        let Ok(p) = <[f64; 5]>::try_from(n) else { continue };
        let now = w.get(6) == Some(&"1");
        if now {
            if !inside { trips.push((vec![], None)); }
            let path = &mut trips.last_mut().unwrap().0;
            if path.last().is_none_or(|o| (o[1] - p[1]).abs().max((o[2] - p[2]).abs()).max((o[3] - p[3]).abs()) >= 3. || (o[4] - p[4]).abs() >= 0.5) { path.push(p); }
        } else if inside && let Some(o) = trips.last_mut().unwrap().0.last().copied() { trips.last_mut().unwrap().0.push([p[0], o[1], o[2], o[3], p[4]]); } // 什麼時候離開的
        inside = now;
    }
    trips.into_iter().rev().map(|(path, end)| serde_json::json!({ "start": start, "path": path, "end": end })).collect()
}
/// 一場的開始時間、幾秒、結果。還沒動過的不算
fn brief(s: &str) -> Option<serde_json::Value> {
    let rows: Vec<String> = s.lines().filter_map(unwrap).collect();
    let start: u64 = rows.first()?.strip_prefix("# ")?.parse().ok()?;
    let marks: Vec<&str> = rows.iter().filter(|r| r.starts_with('!')).filter_map(|r| r.split('\t').nth(2)).collect();
    let secs = rows.iter().filter_map(|r| r.trim_start_matches("!\t").split('\t').next()?.parse::<u64>().ok()).max()?;
    (rows.len() - marks.len() > 2).then(|| serde_json::json!({ "start": start, "secs": secs, "marks": marks }))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 斷線原因看得到，但是 IP 和網址不會放上網頁
    #[test]
    fn hides_addresses_in_the_reason() {
        assert_eq!(plain(None), "斷線（連線斷掉，伺服器沒說原因）");
        assert_eq!(plain(Some("Server closed".into())), "斷線（Server closed）");
        assert_eq!(plain(Some("Kicked for flying\nby 10.0.0.1:25565 see https://a.example.com/x or mc.example.net".into())), "斷線（Kicked for flying by … see … or …）");
        assert!(plain(Some("字".repeat(200))).chars().count() < 70);
        // 中文裡面沒有空格、後面接標點、IPv6 也要遮
        for (said, shown) in [
            ("請使用mc.example.com重新連線", "請使用…重新連線"), ("你的IP是192.0.2.7，已被封鎖", "你的IP是…，已被封鎖"), ("Please join play.example.org.", "Please join …"),
            ("Banned IP (192.0.2.7).", "Banned IP …"), ("from [2001:db8::1]:25565", "from …"), ("from 2001:db8:0:0:0:0:0:1 again", "from … again"),
            ("請用 v26.4.1 版，12:30:05 後再試... Timed out.", "請用 v26.4.1 版，12:30:05 後再試... Timed out."), ("要到 Lv.91 才能進", "要到 Lv.91 才能進"),
        ] { assert_eq!(plain(Some(said.into())), format!("斷線（{shown}）")); }
    }
    /// 一樣的字不重複寫，換行不會把一筆拆成兩筆
    #[test]
    fn one_line_each() {
        let a = Spot { at: [-294, 64, -38], hp: "31.0".into(), food: 20, hell: false, doing: "回家一趟".into(), mind: "好累\n\t喔".into() };
        assert_eq!(line(2, &Spot::default(), &a), "2\t-294\t64\t-38\t31.0\t20\t0\t回家一趟\t好累  喔\n");
        assert_eq!(line(4, &a, &Spot { hell: true, ..a.clone() }), "4\t-294\t64\t-38\t31.0\t20\t1\t\t\n");
    }
    /// 一場進兩次地獄算兩趟，沒動的點不重複記，最後怎樣要接在對的那趟
    #[test]
    fn finds_every_trip_below() {
        let all: String = ["# 100", "2\t0\t64\t0\t20\t20\t0\t走路\t", "4\t-49\t52\t-13\t20\t20\t1\t\t", "6\t-49\t52\t-14\t20\t20\t1\t\t", "8\t-40\t52\t-14\t15\t20\t1\t\t", "10\t0\t64\t0\t15\t20\t0\t\t", "!\t10\t地獄：6 秒，太危險", "20\t-49\t52\t-13\t20\t20\t1\t\t", "!\t22\t這場結束：死了"].map(wrap).concat();
        assert_eq!(serde_json::Value::from(below(&all)), serde_json::json!([
            { "start": 100, "path": [[20., -49., 52., -13., 20.]], "end": "這場結束：死了" },
            { "start": 100, "path": [[4., -49., 52., -13., 20.], [8., -40., 52., -14., 15.], [10., -40., 52., -14., 15.]], "end": "6 秒，太危險" }]));
        assert!(below(&wrap("# 100")).is_empty());
    }
    /// 寫進去的讀得回來，引號也不會壞掉。只有開頭的不列出來
    #[test]
    fn lists_what_was_written() {
        let odd = "說 \"嗨\" \\ </script>";
        assert_eq!(unwrap(wrap(&format!("{odd}\n")).trim_end()).unwrap(), odd);
        let all: String = ["# 100", "2\t0\t64\t0\t20\t20\t0\t走路\t", "4\t1\t64\t0\t20\t20\t0\t\t", "!\t9\t這場結束：死了"].map(wrap).concat();
        assert_eq!(brief(&all).unwrap(), serde_json::json!({ "start": 100, "secs": 9, "marks": ["這場結束：死了"] }));
        assert!(brief(&wrap("# 100")).is_none());
    }
}
