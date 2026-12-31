//! 升級拿到的屬性點和技能點，牠自己點。只點名字完全對得上的格子，不會碰到選職業和重設職業。
//! 屬性點和技能點花了不能退（重設職業才會退技能點），所以每一步都先看過選單上的字
use crate::{act::Try, menu, mood};
use azalea::prelude::*;

/// 想學的技能，照順序。前一個還學不了就先把點數存著。目前只會放第一格的火球術，所以先學讓它更痛的被動
const WANT: [(&str, &str); 5] = [("fire", "引燃"), ("fire", "火焰精通"), ("fire", "燃燒"), ("arcane", "秘法心智"), ("frost", "冰甲")];
/// 技能樹首頁上，三個分支在第幾格
const TREE: [(&str, usize); 3] = [("arcane", 10), ("fire", 11), ("frost", 12)];

/// 字串裡 key 後面的數字
fn number(s: &str, key: &str) -> Option<i32> { s.split_once(key)?.1.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok() }

/// 下一點屬性加什麼：魔法靠智力，但是血太少容易死，所以智力兩點配體力一點
fn grow(int: i32, vit: i32) -> &'static str { if vit * 2 < int { "體力" } else { "智力" } }

/// 選單一格：第幾格、名字、說明
type Cell = (usize, String, Vec<String>);
/// 現在開著的選單：標題和每一格
fn look(bot: &Client) -> Try<(String, Vec<Cell>)> {
    let open = bot.get_container()?;
    if open.id() == 0 { return Err("選單沒有打開".into()); }
    let slots = open.menu()?.slots();
    let end = slots.len().saturating_sub(36);
    let cells = slots[..end].iter().enumerate().filter(|(_, i)| i.is_present()).map(|(n, i)| (n, menu::title(i).unwrap_or_default().trim().to_string(), menu::lore(i))).collect();
    Ok((open.title()?.map_or(String::new(), |t| t.to_string()), cells))
}
async fn open(bot: &Client, what: &str) -> Try<(String, Vec<Cell>)> {
    shut(bot).await;
    crate::ticket::run(bot, what);
    for _ in 0..60 { bot.wait_ticks(1).await; if bot.get_container().is_ok_and(|o| o.id() != 0) { break; } }
    bot.wait_ticks(10).await; // 等裡面的東西送來
    look(bot)
}
async fn click(bot: &Client, n: usize) -> Try<(String, Vec<Cell>)> {
    bot.get_container()?.left_click(n);
    bot.wait_ticks(30).await;
    look(bot)
}
async fn shut(bot: &Client) { if let Ok(o) = bot.get_container() && o.id() != 0 { o.send_close(); bot.wait_ticks(10).await; } }

/// 有點數就花掉。回傳點了哪些
pub async fn spend(bot: &Client) -> Try<Vec<String>> {
    let lines = menu::RPG.lock().unwrap().lines.join("，");
    let mut did = vec![];
    if number(&lines, "屬性點").is_some_and(|n| n > 0) { attributes(bot, &mut did).await?; }
    if number(&lines, "技能點").is_some_and(|n| n > 0) { skills(bot, &mut did).await?; }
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
        let (title, _) = open(bot, "/foila menu").await?;
        let Some(left) = number(&title, "技能點").filter(|&n| n > 0) else { return Ok(()) };
        let (title, cells) = click(bot, TREE.iter().find(|t| t.0 == tree).ok_or("沒有這一系")?.1).await?;
        if !title.contains(tree) { return Err(format!("打開的是「{title}」，不是 {tree}").into()); }
        let (n, _, says) = cells.into_iter().find(|c| c.1 == name).ok_or("沒有這個技能")?;
        if says.iter().any(|l| l.contains("已學會")) { continue; }
        if says.iter().any(|l| l.contains("還不能學")) { return Ok(()); }
        click(bot, n).await?;
        let (title, _) = open(bot, "/foila menu").await?;
        if number(&title, "技能點").is_none_or(|n| n >= left) { return Err(format!("{name} 沒學成").into()); }
        did.push(name.into());
    }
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
    /// 已經有 3 點智力，接下來先補體力，之後維持二比一
    #[test]
    fn keeps_two_to_one() {
        let (mut int, mut vit, mut all) = (3, 0, vec![]);
        for _ in 0..6 { let w = grow(int, vit); if w == "智力" { int += 1 } else { vit += 1 } all.push(w); }
        assert_eq!((int, vit), (6, 3));
        assert_eq!(all[0], "體力");
    }
}
