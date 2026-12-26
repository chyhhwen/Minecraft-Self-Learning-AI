//! 打開伺服器外掛的選單，把裡面寫的字印出來。只有明講要點哪一格才會點。
//! 用法：menu 後面依序寫要做的事：sf 是蹲下加 F，f 是按 F，/開頭是指令，數字是點那一格，r 加數字是點右鍵，
//! cast1 是對天空放技能列第 1 格。例如 menu sf 11 /rpgshop
use crate::act::Try;
use azalea::{BlockPos, core::direction::Direction, prelude::*, registry::item::{ItemComponentsExt, ItemStack, components::{CustomName, ItemName, Lore}}, protocol::packets::game::{ClientboundGamePacket, ServerboundPlayerAction, s_player_action::Action}};

/// 要依序做的事：數字是點那一格，其他是打開選單
pub fn asked() -> Option<Vec<String>> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    (a.first()? == "menu").then(|| a[1..].to_vec())
}

pub async fn show(bot: Client, todo: Vec<String>) {
    if let Err(e) = look(&bot, &todo).await { println!("看不了選單：{e}"); }
    if let Ok(open) = bot.get_container() && open.id() != 0 { open.send_close(); }
    bot.wait_ticks(10).await;
    bot.disconnect();
}

async fn look(bot: &Client, todo: &[String]) -> Try {
    // 開選單的時候不能動。血少又在地底就先把自己圍起來，再等血回來，也讓外掛載入這個玩家的資料。被打就離線
    let mut hp = bot.health()?;
    let me = crate::see::block_at(bot.position()?);
    let under = { let world = bot.world()?; let world = world.read(); crate::see::buried(|p| world.get_block_state(p), me).is_some() };
    if hp < 16. && under {
        for (e, kind) in crate::see::foes(bot)? { if let Ok(p) = e.position() { println!("附近有 {kind:?} 在 {:.0} {:.0} {:.0}", p.x, p.y, p.z); } }
        let (put, shut) = crate::act::shell(bot, me, 0).await?;
        println!("放了 {} 塊，{}", put.len(), if shut { "四面都堵住了" } else { "還有洞" });
    }
    for t in 0..1800 {
        let now = bot.health()?;
        if now < hp { return Err(format!("被打了，血 {now:.1}，先離線").into()); }
        hp = now;
        if t >= 60 && (hp >= 16. || bot.hunger()?.food < 18) { break; }
        bot.wait_ticks(1).await;
    }
    for what in todo {
        if bot.health()? < hp { return Err("被打了，先離線".into()); }
        println!("== {what}");
        if let Some(n) = what.strip_prefix("cast").and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=8).contains(n)) {
            cast(bot, n).await?;
            continue;
        }
        if let Ok(n) = what.trim_start_matches('r').parse::<usize>() {
            let open = bot.get_container()?;
            if open.id() == 0 { return Err("選單已經關了，不點".into()); }
            if n >= open.menu()?.slots().len() - 36 { return Err("那一格不在選單裡".into()); }
            if what.starts_with('r') { open.right_click(n); } else { open.left_click(n); }
        } else {
            if let Ok(open) = bot.get_container() && open.id() != 0 { open.send_close(); bot.wait_ticks(10).await; }
            match what.as_str() {
                "f" | "sf" => {
                    bot.set_crouching(what == "sf");
                    bot.wait_ticks(10).await;
                    press_f(bot);
                    bot.wait_ticks(10).await;
                    bot.set_crouching(false);
                }
                _ => bot.chat(what),
            }
        }
        bot.wait_ticks(40).await;
        print(bot)?;
    }
    Ok(())
}

fn press_f(bot: &Client) {
    bot.write_packet(ServerboundPlayerAction { action: Action::SwapItemWithOffhand, pos: BlockPos::new(0, 0, 0), direction: Direction::Down, seq: 0 });
}
/// 對天空試放一次技能列第 n 格：按 F 進技能模式，切到快捷欄第 n 格，再按 F 離開
async fn cast(bot: &Client, n: u8) -> Try {
    if let Ok(open) = bot.get_container() && open.id() != 0 { open.send_close(); bot.wait_ticks(10).await; }
    let left = |bot: &Client| bot.menu().map(|m| m.slot(45usize).map_or(String::new(), words));
    let had = left(bot)?;
    bot.set_direction(0., -80.);
    bot.set_selected_hotbar_slot(8); // 本來就在第 n 格的話，切過去不會送出去
    bot.wait_ticks(10).await;
    println!("  按 F");
    press_f(bot);
    bot.wait_ticks(20).await;
    println!("  按 {n}，手上現在是第 {} 格", bot.selected_hotbar_slot()? + 1);
    bot.set_selected_hotbar_slot(n - 1);
    bot.wait_ticks(40).await;
    println!("  再按 F，手上現在是第 {} 格", bot.selected_hotbar_slot()? + 1);
    press_f(bot);
    bot.wait_ticks(30).await;
    println!("  左手本來是「{had}」，現在是「{}」", left(bot)?);
    Ok(())
}

/// 伺服器送來的、可能跟選單有關的東西
pub fn heard(p: &ClientboundGamePacket) {
    use ClientboundGamePacket::*;
    match p {
        SetActionBarText(t) => println!("  畫面下方：{}", t.text),
        SetTitleText(t) => println!("  畫面中間：{}", t.text),
        ShowDialog(_) => println!("  收到對話框"),
        BossEvent(e) => println!("  上方血條：{}", format!("{e:?}").chars().take(200).collect::<String>()),
        SetHeldSlot(s) => println!("  伺服器把手換到第 {} 格", s.slot + 1),
        AddEntity(e) => println!("  出現 {:?}", e.entity_type),
        SystemChat(c) if c.overlay => println!("  畫面下方：{}", c.content),
        TabList(t) => println!("  Tab 畫面：{} ／ {}", t.header.to_string().replace('\n', "｜"), t.footer.to_string().replace('\n', "｜")),
        Commands(_) => println!("  收到指令清單"),
        GameEvent(e) => println!("  遊戲事件：{e:?}"),
        Login(l) => println!("  遊戲模式：{:?}", l.common.game_type),
        SetExperience(e) => println!("  經驗條：{} 級 {:.2}", e.experience_level, e.experience_progress),
        SetObjective(_) | SetDisplayObjective(_) | CustomPayload(_) | ContainerSetSlot(_) | ContainerSetContent(_) | SetPlayerInventory(_) | Cooldown(_) | UpdateAttributes(_) =>
            println!("  收到：{}", format!("{p:?}").chars().take(260).collect::<String>()),
        _ => {}
    }
}

/// 角色的 RPG 狀態，從 /foila 的選單讀來的。lines 是等級、職業、點數，skills 是技能列 1～8
#[derive(Clone, Default, PartialEq)]
pub struct Rpg { pub lines: Vec<String>, pub skills: Vec<String> }
pub static RPG: std::sync::Mutex<Rpg> = std::sync::Mutex::new(Rpg { lines: vec![], skills: vec![] });

/// 選單的一格如果寫著角色狀態就記下來
fn note(rpg: &mut Rpg, lore: &[String]) {
    if let Some(n) = lore.iter().position(|l| l.starts_with("等級 ") && l.contains("經驗")) { rpg.lines = lore[n..].to_vec(); }
    let bar: Vec<String> = lore.iter().filter_map(|l| l.split_once('：')).filter(|(n, _)| n.parse::<u8>().is_ok()).map(|(_, s)| s.to_string()).collect();
    if bar.len() == 8 { rpg.skills = bar; }
}

/// 開 /foila 的選單，讀角色狀態給畫面用。不會點任何東西
pub async fn read(bot: &Client) -> Try {
    for what in ["/foila hub", "/foila menu"] {
        bot.chat(what);
        for _ in 0..40 {
            bot.wait_ticks(1).await;
            if bot.get_container().is_ok_and(|o| o.id() != 0) { break; }
        }
        bot.wait_ticks(5).await; // 等裡面的東西送來
        let open = bot.get_container()?;
        if open.id() == 0 { return Err(format!("{what} 沒有打開").into()); }
        for i in open.menu()?.slots() { note(&mut RPG.lock().unwrap(), &lore(&i)); }
        open.send_close();
        bot.wait_ticks(10).await;
    }
    Ok(())
}

fn print(bot: &Client) -> Try {
    let open = bot.get_container()?;
    if open.id() == 0 { println!("沒有打開選單"); return Ok(()); }
    { println!("選單「{}」", open.title()?.map_or(String::new(), |t| t.to_string())); }
    let slots = open.menu()?.slots();
    let end = slots.len().saturating_sub(36); // 後面 36 格是自己的背包
    for i in &slots[..end] { note(&mut RPG.lock().unwrap(), &lore(i)); }
    for (n, i) in slots[..end].iter().enumerate().filter(|(_, i)| i.is_present()) {
        println!("  {n}：{}", words(i));
    }
    Ok(())
}

/// 外掛給的東西叫什麼，普通的東西沒有
pub fn title(i: &ItemStack) -> Option<String> { i.get_component::<CustomName>().map(|n| n.name.to_string()) }
fn lore(i: &ItemStack) -> Vec<String> { i.get_component::<Lore>().map_or(vec![], |l| l.lines.iter().map(|t| t.to_string()).filter(|t| !t.trim().is_empty()).collect()) }
/// 東西的名字和說明
fn words(i: &ItemStack) -> String {
    let name = title(i).or_else(|| i.get_component::<ItemName>().map(|n| n.name.to_string()));
    let lore = lore(i);
    format!("{}×{} {}{}", i.kind().to_str().trim_start_matches("minecraft:"), i.count(), name.unwrap_or_default(), if lore.is_empty() { String::new() } else { format!("｜{}", lore.join("｜")) })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 真伺服器選單上的字
    #[test]
    fn reads_the_character() {
        let lines = |s: &str| s.split('｜').map(String::from).collect::<Vec<_>>();
        let mut rpg = Rpg::default();
        note(&mut rpg, &lines("這是你在RPG 世界的進度（各世界群組分開計算）｜等級 2　經驗 94｜職業 法師　技能點 1｜屬性點 3（每升一級獲得）"));
        note(&mut rpg, &lines("1：火球術｜2：－｜3：－｜4：－｜5：－｜6：－｜7：－｜8：－｜按 F 進入技能模式，快捷欄 1～8 施放"));
        note(&mut rpg, &lines("主動　第 1 層　消耗 1 點｜對準心目標造成 160% 魔攻的魔法傷害｜資源 15　冷卻 3 秒｜左鍵學習"));
        assert_eq!(rpg.lines, ["等級 2　經驗 94", "職業 法師　技能點 1", "屬性點 3（每升一級獲得）"]);
        assert_eq!((rpg.skills.len(), rpg.skills[0].as_str()), (8, "火球術"));
    }
}
