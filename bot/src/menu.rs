//! 打開伺服器外掛的選單，把裡面寫的字印出來。只有明講要點哪一格才會點。
//! 用法：menu sf（蹲下加 F）、menu f（按 F）、menu /指令；後面可以接要點的格子，例如 menu sf 11 13
use crate::act::Try;
use azalea::{BlockPos, core::direction::Direction, prelude::*, registry::item::{ItemComponentsExt, ItemStack, components::{CustomName, ItemName, Lore}}, protocol::packets::game::{ServerboundPlayerAction, s_player_action::Action}};

/// 要怎麼打開，和打開後依序點哪幾格
pub fn asked() -> Option<(String, Vec<usize>)> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.first()? != "menu" { return None; }
    let how = a.get(1).cloned().unwrap_or("sf".into());
    let clicks = a.iter().skip(2).map(|n| n.parse().unwrap_or_else(|_| { println!("要點的格子要寫數字"); std::process::exit(1) })).collect();
    Some((how, clicks))
}

pub async fn show(bot: Client, how: String, clicks: Vec<usize>) {
    if let Err(e) = look(&bot, &how, &clicks).await { println!("看不了選單：{e}"); }
    if let Ok(open) = bot.get_container() && open.id() != 0 { open.send_close(); }
    bot.wait_ticks(10).await;
    bot.disconnect();
}

async fn look(bot: &Client, how: &str, clicks: &[usize]) -> Try {
    bot.wait_ticks(60).await; // 等外掛載入這個玩家的資料
    match how {
        "f" | "sf" => {
            bot.set_crouching(how == "sf");
            bot.wait_ticks(5).await;
            bot.write_packet(ServerboundPlayerAction { action: Action::SwapItemWithOffhand, pos: BlockPos::new(0, 0, 0), direction: Direction::Down, seq: 0 });
            bot.wait_ticks(5).await;
            bot.set_crouching(false);
        }
        _ => bot.chat(how),
    }
    bot.wait_ticks(40).await;
    print(bot)?;
    for &n in clicks {
        println!("== 點第 {n} 格");
        let open = bot.get_container()?;
        if open.id() == 0 { return Err("選單已經關了，不點".into()); }
        if n >= open.menu()?.slots().len() - 36 { return Err("那一格不在選單裡".into()); }
        open.left_click(n);
        bot.wait_ticks(40).await;
        print(bot)?;
    }
    Ok(())
}

fn print(bot: &Client) -> Try {
    let open = bot.get_container()?;
    if open.id() == 0 { println!("沒有打開選單"); }
    else { println!("選單「{}」", open.title()?.map_or(String::new(), |t| t.to_string())); }
    let slots = open.menu()?.slots();
    let end = if open.id() == 0 { slots.len() } else { slots.len().saturating_sub(36) }; // 後面 36 格是自己的背包
    for (n, i) in slots[..end].iter().enumerate().filter(|(_, i)| i.is_present()) {
        println!("  {n}：{}", words(i));
    }
    Ok(())
}

/// 東西的名字和說明
fn words(i: &ItemStack) -> String {
    let name = i.get_component::<CustomName>().map(|n| n.name.to_string()).or_else(|| i.get_component::<ItemName>().map(|n| n.name.to_string()));
    let lore = i.get_component::<Lore>().map_or(vec![], |l| l.lines.iter().map(|t| t.to_string()).filter(|t| !t.trim().is_empty()).collect());
    format!("{}×{} {}{}", i.kind().to_str().trim_start_matches("minecraft:"), i.count(), name.unwrap_or_default(), if lore.is_empty() { String::new() } else { format!("｜{}", lore.join("｜")) })
}
