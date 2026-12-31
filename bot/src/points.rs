//! 升級拿到的屬性點和技能點，牠自己點。只點名字完全對得上的格子，不會碰到選職業和重設職業。
//! 屬性點和技能點花了不能退（重設職業才會退技能點），所以每一步都先看過選單上的字
use crate::{act::Try, menu, mood};
use azalea::prelude::*;
use std::sync::{Mutex, atomic::{AtomicI32, Ordering::Relaxed}};

/// 想學的技能，照順序。點數不夠就先存著；那一層還沒開的先跳過，學後面的。
/// 目前只會放第一格的火球術，所以先學讓它更痛的被動，再來是一點就有用的。
/// 燃燒要先在火系投入 6 點，烈焰波是用來湊這個的
const WANT: [(&str, &str); 6] = [("fire", "引燃"), ("fire", "火焰精通"), ("frost", "冰甲"), ("arcane", "秘法心智"), ("fire", "烈焰波"), ("fire", "燃燒")];
/// 已經學會的，不用再開選單看
static KNOWN: Mutex<Vec<&str>> = Mutex::new(vec![]);
/// 上次決定先存著的時候有幾點。沒有多就不用再看
static SAVED: AtomicI32 = AtomicI32::new(0);
/// 技能樹首頁上，三個分支在第幾格
const TREE: [(&str, usize); 3] = [("arcane", 10), ("fire", 11), ("frost", 12)];

/// 字串裡 key 後面的數字
fn number(s: &str, key: &str) -> Option<i32> { s.split_once(key)?.1.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok() }

/// 下一點屬性加什麼：魔法靠智力，但是血太少容易死，所以智力兩點配體力一點
fn grow(int: i32, vit: i32) -> &'static str { if vit * 2 < int { "體力" } else { "智力" } }

/// 一個技能現在怎樣
#[derive(Debug, PartialEq)]
enum Step { Known, Learn, Save, Shut }
/// 看選單上的說明。真的發生過：燃燒那一層還沒開就停手，三點技能點放了好幾天都沒用
fn step(says: &[String]) -> Step {
    let has = |w: &str| says.iter().any(|l| l.contains(w));
    if has("已學會") { Step::Known } else if !has("還不能學") { Step::Learn } else if has("技能點不足") { Step::Save } else { Step::Shut }
}

/// 選單一格：第幾格、名字、說明
pub type Cell = (usize, String, Vec<String>);
/// 現在開著的選單：標題和每一格
fn look(bot: &Client) -> Try<(String, Vec<Cell>)> {
    let open = bot.get_container()?;
    if open.id() == 0 { return Err("選單沒有打開".into()); }
    let slots = open.menu()?.slots();
    let end = slots.len().saturating_sub(36);
    let cells = slots[..end].iter().enumerate().filter(|(_, i)| i.is_present()).map(|(n, i)| (n, menu::title(i).unwrap_or_default().trim().to_string(), menu::lore(i))).collect();
    Ok((open.title()?.map_or(String::new(), |t| t.to_string()), cells))
}
pub async fn open(bot: &Client, what: &str) -> Try<(String, Vec<Cell>)> {
    shut(bot).await;
    crate::ticket::run(bot, what);
    for _ in 0..60 { bot.wait_ticks(1).await; if bot.get_container().is_ok_and(|o| o.id() != 0) { break; } }
    bot.wait_ticks(10).await; // 等裡面的東西送來
    look(bot)
}
pub async fn click(bot: &Client, n: usize) -> Try<(String, Vec<Cell>)> {
    bot.get_container()?.left_click(n);
    bot.wait_ticks(30).await;
    look(bot)
}
pub async fn shut(bot: &Client) { if let Ok(o) = bot.get_container() && o.id() != 0 { o.send_close(); bot.wait_ticks(10).await; } }

/// 有點數就花掉。回傳點了哪些
pub async fn spend(bot: &Client) -> Try<Vec<String>> {
    let lines = menu::RPG.lock().unwrap().lines.join("，");
    let mut did = vec![];
    if number(&lines, "屬性點").is_some_and(|n| n > 0) { attributes(bot, &mut did).await?; }
    if number(&lines, "技能點").is_some_and(|n| n > 0 && n != SAVED.load(Relaxed)) { skills(bot, &mut did).await?; }
    shut(bot).await;
    if !did.is_empty() {
        println!("        自己點了：{}", did.join("、"));
        mood::tell(bot, format!("升級了，我點了{}", did.join("、")));
        menu::read(bot).await?;
    }
    Ok(did)
}
async fn attributes(bot: &Client, did: &mut Vec<String>) -> Try {
    for _ in 0..30 {
        let (title, cells) = open(bot, "/foila attr").await?;
        let Some(left) = number(&title, "剩").filter(|&n| n > 0 && title.contains("屬性")) else { return Ok(()) };
        let given = |who: &str| cells.iter().find(|c| c.1.starts_with(who) && !c.1.contains('+')).and_then(|c| c.2.iter().find_map(|l| number(l, "已分配")));
        let what = grow(given("智力").ok_or("看不懂智力")?, given("體力").ok_or("看不懂體力")?);
        let one = format!("{what} +1");
        let n = cells.iter().find(|c| c.1 == one).ok_or("沒有那個屬性")?.0;
        let (_, sure) = click(bot, n).await?;
        let yes = sure.iter().find(|c| c.1 == "確認" && c.2.iter().any(|l| l.starts_with(&one))).ok_or("確認的畫面不一樣，不點")?.0;
        click(bot, yes).await.ok(); // 點完有時會自己關掉
        let (title, _) = open(bot, "/foila attr").await?;
        if number(&title, "剩") != Some(left - 1) { return Err("屬性點沒有加上去".into()); }
        did.push(one);
    }
    Ok(())
}
async fn skills(bot: &Client, did: &mut Vec<String>) -> Try {
    for (tree, name) in WANT {
        if KNOWN.lock().unwrap().contains(&name) { continue; }
        let (title, _) = open(bot, "/foila menu").await?;
        let Some(left) = number(&title, "技能點").filter(|&n| n > 0) else { return Ok(()) };
        let (title, cells) = click(bot, TREE.iter().find(|t| t.0 == tree).ok_or("沒有這一系")?.1).await?;
        if !title.contains(tree) { return Err(format!("打開的是「{title}」，不是 {tree}").into()); }
        let (n, _, says) = cells.into_iter().find(|c| c.1 == name).ok_or("沒有這個技能")?;
        match step(&says) {
            Step::Known => { KNOWN.lock().unwrap().push(name); continue; }
            Step::Shut => continue,
            Step::Save => { SAVED.store(left, Relaxed); println!("        技能點先存著，要學{name}，現在有 {left} 點"); return Ok(()); }
            Step::Learn => {}
        }
        click(bot, n).await?;
        let (title, _) = open(bot, "/foila menu").await?;
        if number(&title, "技能點").is_none_or(|n| n >= left) { return Err(format!("{name} 沒學成").into()); }
        did.push(name.into());
    }
    // 想學的都學了，或都還沒開，等多一點再看
    let (title, _) = open(bot, "/foila menu").await?;
    SAVED.store(number(&title, "技能點").unwrap_or(0), Relaxed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 真伺服器選單上的字
    #[test]
    fn reads_the_points() {
        assert_eq!(number("RPG 世界・屬性（剩 3 點）", "剩"), Some(3));
        assert_eq!(number("技能樹（技能點 0）", "技能點"), Some(0));
        let line = "等級 3　經驗 207，職業 法師　技能點 1，屬性點 3（每升一級獲得）";
        assert_eq!((number(line, "技能點"), number(line, "屬性點")), (Some(1), Some(3)));
        assert_eq!(number("已分配 12 點", "已分配"), Some(12));
        assert_eq!(number("等級 3", "技能點"), None);
    }
    /// 真伺服器選單上的說明。那一層還沒開的跳過，點數不夠的才存
    #[test]
    fn skips_a_closed_tier() {
        let of = |s: &str| step(&s.split('｜').map(String::from).collect::<Vec<_>>());
        assert_eq!(of("被動　第 3 層　消耗 3 點｜暴擊率 +5%、暴擊傷害倍率 +0.3｜前置：火焰精通｜還不能學：同一分支投入的點數不夠開這一層"), Step::Shut);
        assert_eq!(of("被動　第 1 層　消耗 1 點｜魔法攻擊 +3｜還不能學：技能點不足"), Step::Save);
        assert_eq!(of("被動　第 1 層　消耗 1 點｜魔防 +3、物防 +2｜左鍵學習"), Step::Learn);
        assert_eq!(of("主動　第 1 層　消耗 1 點｜資源 15　冷卻 3 秒｜已學會：右鍵放進技能列"), Step::Known);
        // 燃燒要火系投入 6 點：火球術 1、引燃 1、火焰精通 2，只差烈焰波的 2
        let at = |n: &str| WANT.iter().position(|w| w.1 == n).unwrap();
        assert!(at("烈焰波") < at("燃燒") && at("引燃") < at("火焰精通"));
    }
    /// 已經有 3 點智力，接下來先補體力，之後維持二比一
    #[test]
    fn keeps_two_to_one() {
        let (mut int, mut vit, mut all) = (3, 0, vec![]);
        for _ in 0..6 { let w = grow(int, vit); if w == "智力" { int += 1 } else { vit += 1 } all.push(w); }
        assert_eq!((int, vit), (6, 3));
        assert_eq!(all[0], "體力");
    }
}
