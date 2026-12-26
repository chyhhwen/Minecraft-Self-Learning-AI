//! 打開伺服器外掛的選單，把裡面寫的字印出來。只有明講要點哪一格才會點。
//! 用法：menu 後面依序寫要做的事：sf 是蹲下加 F，f 是按 F，/開頭是指令，數字是點那一格。例如 menu sf 11 /rpgshop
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
        if let Ok(n) = what.parse::<usize>() {
            let open = bot.get_container()?;
            if open.id() == 0 { return Err("選單已經關了，不點".into()); }
            if n >= open.menu()?.slots().len() - 36 { return Err("那一格不在選單裡".into()); }
            open.left_click(n);
        } else {
            if let Ok(open) = bot.get_container() && open.id() != 0 { open.send_close(); bot.wait_ticks(10).await; }
            match what.as_str() {
                "f" | "sf" => {
                    bot.set_crouching(what == "sf");
                    bot.wait_ticks(10).await;
                    bot.write_packet(ServerboundPlayerAction { action: Action::SwapItemWithOffhand, pos: BlockPos::new(0, 0, 0), direction: Direction::Down, seq: 0 });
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

/// 伺服器送來的、可能跟選單有關的東西
pub fn heard(p: &ClientboundGamePacket) {
    use ClientboundGamePacket::*;
    if matches!(p, OpenScreen(_) | ShowDialog(_) | SetActionBarText(_) | SetTitleText(_) | SetSubtitleText(_)) {
        println!("  收到：{}", format!("{p:?}").chars().take(600).collect::<String>());
    }
}

fn print(bot: &Client) -> Try {
    let open = bot.get_container()?;
    if open.id() == 0 { println!("沒有打開選單"); return Ok(()); }
    { println!("選單「{}」", open.title()?.map_or(String::new(), |t| t.to_string())); }
    let slots = open.menu()?.slots();
    let end = slots.len().saturating_sub(36); // 後面 36 格是自己的背包
    for (n, i) in slots[..end].iter().enumerate().filter(|(_, i)| i.is_present()) {
        println!("  {n}：{}", words(i));
    }
    Ok(())
}

/// 外掛給的東西叫什麼，普通的東西沒有
pub fn title(i: &ItemStack) -> Option<String> { i.get_component::<CustomName>().map(|n| n.name.to_string()) }
/// 東西的名字和說明
fn words(i: &ItemStack) -> String {
    let name = title(i).or_else(|| i.get_component::<ItemName>().map(|n| n.name.to_string()));
    let lore = i.get_component::<Lore>().map_or(vec![], |l| l.lines.iter().map(|t| t.to_string()).filter(|t| !t.trim().is_empty()).collect());
    format!("{}×{} {}{}", i.kind().to_str().trim_start_matches("minecraft:"), i.count(), name.unwrap_or_default(), if lore.is_empty() { String::new() } else { format!("｜{}", lore.join("｜")) })
}
