//! 每日獎勵：在家的時候打開 /reward，今天的可以領就領。選單會寫還要等多久，時間到了才再開。
//! 送的是金幣、職業經驗和抽獎鑰匙，不花錢。拿到鑰匙以後由 lucky.rs 去抽
use crate::{act::{self, Try}, points::{self, Cell}};
use azalea::prelude::*;
use std::{sync::Mutex, time::{Duration, Instant}};

/// 什麼時候再看
static NEXT: Mutex<Option<Instant>> = Mutex::new(None);
/// 看不懂或沒領成，隔這麼久再試
const AGAIN: Duration = Duration::from_secs(3600);
/// 背包至少空幾格才領，鑰匙才有地方放
const SPACE: usize = 2;

fn day(c: &Cell) -> bool { c.1.starts_with('第') && c.1.contains('天') }
fn says(c: &Cell, w: &str) -> bool { c.1.contains(w) || c.2.iter().any(|l| l.contains(w)) }
/// 現在可以領的那一天在第幾格。只點寫著可以領的，看不懂就不點
fn due(cells: &[Cell]) -> Option<usize> {
    cells.iter().find(|c| day(c) && says(c, "領取") && !["再等", "還沒到", "已領", "已簽", "已經"].iter().any(|w| says(c, w))).map(|c| c.0)
}
/// 還要等幾秒，選單上寫「再等 05:19:27 就能領取」
fn wait(cells: &[Cell]) -> Option<u64> {
    let line = cells.iter().filter(|c| day(c)).flat_map(|c| c.2.iter()).find_map(|l| l.split_once("再等"))?.1.trim_start();
    let part: Vec<u64> = line.split(' ').next()?.split(':').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    (part.len() == 3).then(|| part[0] * 3600 + part[1] * 60 + part[2])
}

/// 站在家裡：時間到了就領今天的獎勵
pub async fn claim(bot: &Client) -> Try {
    if NEXT.lock().unwrap().is_some_and(|t| Instant::now() < t) { return Ok(()); }
    // 真的發生過：背包滿的，每次回家都沒領，也沒說為什麼
    let room = act::room(bot)?;
    if room < SPACE { return Err(format!("背包只空 {room} 格，鑰匙沒地方放").into()); }
    *NEXT.lock().unwrap() = Some(Instant::now() + AGAIN);
    let did = tokio::time::timeout(Duration::from_secs(60), take(bot)).await.unwrap_or_else(|_| Err("60 秒內沒領完".into()));
    points::shut(bot).await;
    did
}
async fn take(bot: &Client) -> Try {
    let mut cells = look(bot).await?;
    if let Some(n) = due(&cells) {
        let what = cells.iter().find(|c| c.0 == n).map_or(String::new(), |c| format!("{}：{}", c.1, c.2.iter().filter_map(|l| l.trim().strip_prefix('▸')).map(str::trim).collect::<Vec<_>>().join("、")));
        points::click(bot, n).await.ok(); // 點完有時會自己關掉
        cells = look(bot).await?;
        if due(&cells).is_some() { return Err("點了還是可以領，不再點".into()); }
        println!("        領了每日獎勵，{what}");
        crate::trace::mark(&format!("領了每日獎勵，{what}"));
    }
    match wait(&cells) {
        Some(s) => { *NEXT.lock().unwrap() = Some(Instant::now() + Duration::from_secs(s + 30)); println!("        下一次每日獎勵還要等 {} 分鐘", s / 60); }
        None => for c in cells.iter().filter(|c| day(c)) { println!("          {}：{}｜{}", c.0, c.1, c.2.join("｜")); },
    }
    Ok(())
}
async fn look(bot: &Client) -> Try<Vec<Cell>> {
    let (title, cells) = points::open(bot, "/reward").await?;
    if !title.contains("簽到") { return Err(format!("打開的是「{title}」，不是每日簽到").into()); }
    Ok(cells)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cell(n: usize, name: &str, says: &[&str]) -> Cell { (n, name.into(), says.iter().map(|s| s.to_string()).collect()) }
    /// 前兩格是真伺服器選單上的字，可以領的那格是照著猜的
    #[test]
    fn claims_only_what_is_due() {
        let next = cell(10, "第 1 天 ｜ 下一個", &["再等 05:19:27 就能領取", "獎勵：", "▸ 100 金幣"]);
        let later = cell(11, "第 2 天 ｜ 還沒到", &["連續簽到就會解鎖", "▸ 50 職業經驗"]);
        let back = cell(22, "⬅ 返回主選單", &["回到冒險者功能總覽"]);
        let all = [next.clone(), later.clone(), back.clone()];
        assert_eq!((due(&all), wait(&all)), (None, Some(5 * 3600 + 19 * 60 + 27)));
        let ready = cell(10, "第 1 天 ｜ 可以領取", &["點一下領取", "▸ 100 金幣"]);
        assert_eq!((due(&[back, ready, later]), wait(&[next.clone()]).is_some()), (Some(10), true));
        assert_eq!(due(&[cell(10, "第 1 天 ｜ 已領取", &["▸ 100 金幣"])]), None);
        assert_eq!(wait(&[cell(10, "第 1 天", &["再等一下"])]), None);
    }
}
