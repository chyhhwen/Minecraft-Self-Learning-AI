//! 打指令被伺服器說沒有權限，就開一張工單（/ticket new）請管理員開放。
//! 同一個指令只開一張，記在 runs/ticket.txt，一行一個：ok 是工單清單裡看得到，try 是送過但清單裡還沒看到。
use crate::act::Try;
use azalea::{prelude::*, protocol::{common::optional_nbt_tag::OptionalNbtTag, packets::game::{ClientboundShowDialog, ServerboundCustomClickAction}}, registry::Holder};
use simdnbt::owned::{Nbt, NbtCompound, NbtTag};
use std::{sync::Mutex, time::{Duration, Instant}};

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/ticket.txt");
/// 伺服器在打完指令幾秒內回的話，才算是在回這個指令
const SOON: Duration = Duration::from_secs(4);
/// 清單裡一直看不到的話，最多送幾次
const TRIES: usize = 2;

/// 剛打的指令
static LAST: Mutex<Option<(Instant, String)>> = Mutex::new(None);
/// 等著開工單的：哪個指令、伺服器怎麼說
static WANT: Mutex<Vec<(String, String)>> = Mutex::new(vec![]);
/// 伺服器剛開給她看的表單
static FORM: Mutex<Option<NbtCompound>> = Mutex::new(None);

/// 打指令。都從這裡打，被拒絕的時候才知道是哪一個
pub fn run(bot: &Client, what: impl Into<String>) {
    let what = what.into();
    if what.starts_with('/') { *LAST.lock().unwrap() = Some((Instant::now(), what.clone())); }
    bot.chat(what);
}
/// 指令的名字，不含後面的內容。有些外掛每個子指令的權限是分開的，所以多留一個字
fn key(cmd: &str) -> String {
    let mut w = cmd.split_whitespace();
    let first = w.next().unwrap_or_default().to_lowercase();
    match w.next() { Some(sub) if ["/res", "/ds", "/foila"].contains(&first.as_str()) => format!("{first} {}", sub.to_lowercase()), _ => first }
}
/// 伺服器這句話是不是在說這個指令沒有權限。別人領地裡不能做的事不算，那本來就不該做
fn refused(cmd: &str, line: &str) -> bool {
    let l = line.to_lowercase();
    ["沒有權限", "權限不足", "權限不夠", "don't have permission", "do not have permission", "no permission", "insufficient permission"].iter().any(|w| l.contains(w))
        && (cmd.starts_with("/res") || !l.contains("領地")) && !cmd.starts_with("/ticket")
}
/// 聽伺服器說的話
pub fn hear(line: &str) {
    let Some((at, cmd)) = LAST.lock().unwrap().clone() else { return };
    if at.elapsed() > SOON || !refused(&cmd, line) { return; }
    let (k, mut want) = (key(&cmd), WANT.lock().unwrap());
    if want.iter().any(|w| w.0 == k) { return; }
    println!("        {k} 沒有權限，記下來，回家開工單");
    want.push((k, line.trim().to_string()));
}
/// 記下伺服器開的表單
pub fn shown(d: &ClientboundShowDialog) { if let Holder::Direct(Nbt::Some(n)) = &d.dialog { *FORM.lock().unwrap() = Some((**n).clone()); } }

/// 她用這個指令做什麼
fn why(k: &str) -> &'static str {
    match k.split(' ').next().unwrap_or_default() {
        "/trash" => "把背包裡沒用的東西丟掉，不要丟在地上",
        "/hat" => "戴上外型不是頭盔的頭部裝備，才能穿齊一套",
        "/home" => "回家放東西，遇到危險時躲回家",
        "/ds" => "把多的石頭、農作物和魚賣給商店",
        "/rpgshop" => "看裝備和買裝備",
        "/graves" => "死掉以後拿回自己的東西",
        "/foila" => "看角色狀態、分配點數和放技能",
        "/res" => "保護和擴大自己的領地",
        _ => "平常玩的時候會用到",
    }
}
/// 工單的標題（最多 60 字）和內容（最多 1000 字）
fn words(k: &str, said: &str) -> (String, String) {
    let cut = |s: String, n: usize| s.chars().take(n).collect::<String>();
    (cut(format!("bot 沒有權限用 {k}"), 60),
     cut(format!("我是自動玩的 bot。打 {k} 的時候，伺服器回：「{}」。\n用途：{}。\n想請管理員開放這個指令的權限。\n這張是自動開的，同一個指令只開一張。", cut(said.into(), 200), why(k)), 1000))
}

/// 表單裡看得到的字
fn text(c: &NbtCompound) -> String {
    let mut all = vec![];
    fn walk(name: &str, t: &NbtTag, all: &mut Vec<String>) {
        if let Some(s) = t.string() { if ["", "text", "label", "title", "contents"].contains(&name) { all.push(s.to_string()); } }
        if let Some(c) = t.compound() { for (k, t) in c.iter() { walk(&k.to_str(), t, all); } }
        if let Some(l) = t.list() { for t in l.as_nbt_tags() { walk("", &t, all); } }
    }
    for (k, t) in c.iter() { walk(&k.to_str(), t, &mut all); }
    all.retain(|s| !s.trim().is_empty());
    all.join("｜")
}
/// 填好開工單的表單，回傳按下「送出」要送的東西。表單跟看過的不一樣就不送
fn fill(form: &NbtCompound, subject: &str, body: &str) -> Option<(String, NbtCompound)> {
    let inputs = form.list("inputs")?.compounds()?;
    let keys: Vec<String> = inputs.iter().filter_map(|i| i.string("key")).map(|k| k.to_string()).collect();
    if keys != ["subject", "description"] { return None; }
    let send = form.list("actions")?.compounds()?.iter().find(|a| text(a).contains("送出"))?.compound("action")?;
    if send.string("type")?.to_str() != "minecraft:dynamic/custom" { return None; }
    let mut all = send.compound("additions").cloned().unwrap_or_default();
    all.insert("subject", subject);
    all.insert("description", body);
    Some((send.string("id")?.to_string(), all))
}
/// 打開 /ticket 的一頁，等表單送來
async fn open(bot: &Client, what: &str) -> Try<NbtCompound> {
    *FORM.lock().unwrap() = None;
    run(bot, what);
    for _ in 0..60 { bot.wait_ticks(1).await; if let Some(f) = FORM.lock().unwrap().take() { return Ok(f); } }
    Err(format!("{what} 沒有打開").into())
}

/// 記錄：這個指令送過幾次，和清單裡看到了沒
fn past(all: &str, k: &str) -> (usize, bool) {
    let mine = all.lines().filter_map(|l| l.split_once(' ')).filter(|l| l.1 == k);
    mine.fold((0, false), |(n, ok), l| (n + 1, ok || l.0 == "ok"))
}
fn save(state: &str, k: &str) -> Try {
    use std::io::Write;
    Ok(writeln!(std::fs::OpenOptions::new().create(true).append(true).open(FILE)?, "{state} {k}")?)
}
/// 送出去的工單在請管理員開放哪些指令，給畫面看
pub fn sent() -> Vec<String> {
    let all = std::fs::read_to_string(FILE).unwrap_or_default();
    all.lines().filter_map(|l| l.strip_prefix("ok ")).filter(|k| *k != "test").map(String::from).collect()
}
/// 把記下來的都開成工單。在家、沒事的時候做，做不成也不影響玩
pub async fn file(bot: &Client) {
    let want = std::mem::take(&mut *WANT.lock().unwrap());
    for (k, said) in want {
        let (n, ok) = past(&std::fs::read_to_string(FILE).unwrap_or_default(), &k);
        if ok || n >= TRIES { continue; }
        match tokio::time::timeout(Duration::from_secs(30), one(bot, &k, words(&k, &said))).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => println!("        工單沒開成（{k}）：{e}"),
            Err(_) => println!("        工單沒開成（{k}）：30 秒沒做完"),
        }
    }
}
/// 開一張寫明是測試的工單，看送不送得出去
pub async fn test(bot: &Client) -> Try {
    one(bot, "test", ("【測試】bot 開工單測試，不用處理".into(), "這是測試，確認 bot 能不能自己開工單。不用處理，可以直接關掉。".into())).await
}
async fn one(bot: &Client, k: &str, (subject, body): (String, String)) -> Try {
    // 清單裡已經有了就不要再開
    if text(&open(bot, "/ticket list").await?).contains(&subject) { return save("ok", k); }
    let form = open(bot, "/ticket new").await?;
    let Some((id, all)) = fill(&form, &subject, &body) else { return Err(format!("表單跟以前不一樣：{}", text(&form)).into()) };
    save("try", k)?; // 先記再送，中途斷線才不會一直重送
    crate::claim::listen();
    bot.write_packet(ServerboundCustomClickAction { id: id.as_str().into(), payload: OptionalNbtTag(Some(all.into())) });
    bot.wait_ticks(60).await;
    for l in crate::claim::heard() { println!("          伺服器：{l}"); }
    if let Some(f) = FORM.lock().unwrap().take() { println!("          表單：{}", text(&f)); }
    let list = text(&open(bot, "/ticket list").await?);
    if !list.contains(&subject) { return Err(format!("送出了，但清單裡沒看到：{list}").into()); }
    println!("        開了工單：{subject}");
    save("ok", k)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 跟真伺服器的 /ticket new 一樣的表單
    fn form(key: &str) -> NbtCompound {
        let label = |t: &str| NbtCompound::from_values(vec![("text".into(), t.into())]);
        let input = |k: &str| NbtCompound::from_values(vec![("key".into(), k.into()), ("label".into(), label("標題").into())]);
        let act = NbtCompound::from_values(vec![("type".into(), "minecraft:dynamic/custom".into()), ("id".into(), "paper:dialog_click_callback".into()),
            ("additions".into(), NbtCompound::from_values(vec![("id".into(), NbtTag::IntArray(vec![1, -2, 3, -4]))]).into())]);
        let button = NbtCompound::from_values(vec![("action".into(), act.into()), ("label".into(), label("送出工單").into())]);
        NbtCompound::from_values(vec![("title".into(), label("其他問題").into()), ("actions".into(), NbtTag::List(vec![button].into())), ("inputs".into(), NbtTag::List(vec![input("subject"), input(key)].into()))])
    }
    #[test]
    fn fills_the_ticket() {
        let (s, b) = words("/trash", "你沒有權限");
        let (id, all) = fill(&form("description"), &s, &b).unwrap();
        assert_eq!(id, "paper:dialog_click_callback");
        assert_eq!(all.int_array("id"), Some(&[1, -2, 3, -4][..])); // 沒帶回去的話伺服器不知道是哪個按鈕
        assert_eq!(all.string("subject").unwrap().to_string(), "bot 沒有權限用 /trash");
        assert!(all.string("description").unwrap().to_string().contains("你沒有權限"));
        assert!(fill(&form("player"), &s, &b).is_none(), "表單不一樣就不送");
        assert!(text(&form("description")).contains("其他問題"));
        let (s, b) = words(&"長".repeat(99), &"長".repeat(2000));
        assert!(s.chars().count() <= 60 && b.chars().count() <= 1000);
    }
    #[test]
    fn knows_when_refused() {
        assert!(refused("/trash", "你沒有權限"));
        assert!(refused("/hat", "You do not have permission to use this"));
        assert!(refused("/res create a", "你沒有權限建立領地"));
        assert!(!refused("/home estate", "你在這個領地沒有權限"), "別人的領地");
        assert!(!refused("/res info a", "領地權限：使用容器(container) ..."), "只是列出來");
        assert!(!refused("/ticket new", "你沒有權限"), "連工單都不能開，就不要一直試");
        assert_eq!((key("/home estate"), key("/ds shop"), key("/hat")), ("/home".into(), "/ds shop".into(), "/hat".into()));
        assert_eq!(past("try /hat\nok /trash\ntry /hat\n", "/hat"), (2, false));
        assert!(past("try /trash\nok /trash\n", "/trash").1);
    }
}
