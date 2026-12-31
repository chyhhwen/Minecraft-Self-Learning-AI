//! 附魔：附魔台蓋好、等級夠、有青金石，回家出門的時候就順便去附一件。
//! 一件只能附一次，所以鐵的隨便附，鑽石的等書櫃多、等級高的時候才附。順便管怎麼走進附魔區
use crate::{act::{self, Try}, boxes, build, go, home, see, stock};
use azalea::inventory::{Menu, Player};
use azalea::prelude::*;
use azalea::protocol::packets::game::ServerboundContainerButtonClick;
use azalea::registry::builtin::{BlockKind, ItemKind, MenuKind};
use azalea::registry::item::{ItemComponentsExt, ItemStack, components::Enchantments};
use std::sync::Mutex;

/// 附魔台畫面上三個選項各要幾級，伺服器送來的。0 是還沒算好或不能選
pub static COST: Mutex<[u16; 3]> = Mutex::new([0; 3]);
/// 鐵的、鑽石的，第三個選項至少要到幾級才附。沒有書櫃最多 8 級，15 個書櫃最多 30 級
const LEAST: (u16, u16) = (5, 20);

/// 可以附魔、還沒附過的裝備。先武器，再護甲，再鎬和弓；有名字的是伺服器的特殊東西，不動
pub fn rank(k: ItemKind) -> Option<(usize, bool)> {
    let s = boxes::name(k);
    let gem = s.starts_with("diamond_") || s.starts_with("netherite_");
    if !gem && !s.starts_with("iron_") && s != "bow" { return None; }
    ["_sword", "_chestplate", "_leggings", "_helmet", "_boots", "_pickaxe", "bow"].iter().position(|e| s.ends_with(e)).map(|n| (n, gem))
}
pub fn plain(i: &ItemStack) -> bool { i.is_present() && crate::menu::title(i).is_none() && i.get_component::<Enchantments>().is_none_or(|e| e.levels.is_empty()) }
/// 三個選項選哪一個。只選最好的第三個：級數夠、青金石夠，而且值得
fn pick(cost: [u16; 3], level: u32, lapis: i32, gem: bool) -> Option<u32> {
    let least = if gem { LEAST.1 } else { LEAST.0 };
    (cost[2] >= least && cost[2] as u32 <= level && lapis >= 3).then_some(2)
}

/// 要附哪一件：在背包畫面的第幾格、是不是鑽石的
fn piece(bot: &Client, level: u32) -> azalea::Result<Option<(usize, bool)>> {
    let menu = bot.menu()?;
    let all = menu.player_slots_range().chain(Player::ARMOR_SLOTS);
    Ok(all.filter_map(|n| { let i = menu.slot(n).filter(|i| plain(i))?; let (r, gem) = rank(i.kind())?; (!gem || level >= LEAST.1 as u32).then_some((r, n, gem)) }).min().map(|a| (a.1, a.2)))
}
/// 附魔台在哪裡，而且真的蓋好了
pub fn table(bot: &Client) -> Option<azalea::BlockPos> { build::placed("enchanting_table").into_iter().find(|&p| act::block(bot, p).is_ok_and(|s| BlockKind::from(s) == BlockKind::EnchantingTable)) }

/// 在家裡先把青金石帶上。回傳等一下要不要去
pub async fn pack(bot: &Client) -> Try<bool> {
    let level = bot.experience()?.level;
    if level < LEAST.0 as u32 || table(bot).is_none() || piece(bot, level)?.is_none() { return Ok(false); }
    let have = stock::bag(bot)?.get("lapis_lazuli").copied().unwrap_or(0);
    if have < 3 {
        if have + boxes::holds("lapis_lazuli") < 3 { println!("        {level} 級可以附魔了，但是青金石不到 3 個"); return Ok(false); }
        boxes::some(bot, &build::boxes(bot)?.unwrap_or_default(), "lapis_lazuli", 1).await?;
    }
    Ok(true)
}
/// 走進附魔區，站在附魔台南邊兩格。門會關好
pub async fn enter(bot: &Client, table: azalea::BlockPos) -> Try {
    let door = table.south(4);
    if see::block_at(bot.position()?) != door.south(1) { go::travel(bot, door.south(1), true).await?; }
    home::swing(bot, door, true).await?;
    for p in [door, door.north(1), door.north(2)] { act::walk(bot, p).await?; }
    home::swing(bot, door, false).await
}
/// 走出來，門關好
pub async fn exit(bot: &Client, table: azalea::BlockPos) -> Try {
    let door = table.south(4);
    act::walk(bot, door.north(2)).await?;
    home::swing(bot, door, true).await?;
    for p in [door.north(1), door, door.south(1)] { act::walk(bot, p).await?; }
    act::walk(bot, door.south(2)).await?;
    home::swing(bot, door, false).await
}
/// 站在附魔台前面，把等級花完為止，一次附一件
pub async fn work(bot: &Client, table: azalea::BlockPos) -> Try {
    for _ in 0..3 {
        let level = bot.experience()?.level;
        let Some((mut at, gem)) = piece(bot, level)? else { break };
        let menu = bot.menu()?;
        // 穿在身上的要先脫下來
        if Player::ARMOR_SLOTS.contains(&at) {
            let Some(free) = menu.player_slots_range().find(|&n| menu.slot(n).is_some_and(|i| i.is_empty())) else { return Err("背包沒有空格，護甲脫不下來".into()) };
            let bag = bot.open_inventory()?;
            bag.left_click(at);
            bag.left_click(free);
            bot.wait_ticks(5).await;
            at = free;
        }
        let kind = bot.menu()?.slot(at).map(|i| i.kind()).ok_or("東西不見了")?;
        let first = *bot.menu()?.player_slots_range().start();
        let did = one(bot, table, at - first, gem, level).await;
        act::wear(bot, see::block_at(bot.position()?)).await?;
        match did? { true => println!("        {} 附好魔了，剩 {} 級", kind.to_str(), bot.experience()?.level), false => break }
    }
    Ok(())
}
/// 附背包第 n 格的東西。級數不夠好就不附，回傳有沒有附
async fn one(bot: &Client, table: azalea::BlockPos, n: usize, gem: bool, level: u32) -> Try<bool> {
    *COST.lock().unwrap() = [0; 3];
    let open = act::unbox(bot, table).await?;
    if open.kind()? != Some(MenuKind::Enchantment) { open.close(); return Err("打開的不是附魔台".into()); }
    let first = *open.menu()?.player_slots_range().start();
    open.shift_click(first + n);
    bot.wait_ticks(5).await;
    let lapis = { let m = open.menu()?; m.player_slots_range().find(|&i| m.slot(i).is_some_and(|s| s.kind() == ItemKind::LapisLazuli)) };
    if let Some(i) = lapis { open.shift_click(i); }
    let mut cost = [0; 3];
    for _ in 0..40 { bot.wait_ticks(1).await; cost = *COST.lock().unwrap(); if cost[2] > 0 { break; } }
    let blue = open.menu()?.slot(Menu::ENCHANTMENT_LAPIS_SLOT).map_or(0, |s| s.count());
    println!("        附魔台要 {cost:?} 級，現在 {level} 級，青金石 {blue} 個");
    let choice = pick(cost, level, blue, gem);
    let mut did = false;
    if let Some(b) = choice {
        bot.write_packet(ServerboundContainerButtonClick { container_id: open.id(), button_id: b });
        for _ in 0..40 { bot.wait_ticks(1).await; did = open.menu()?.slot(Menu::ENCHANTMENT_ITEM_SLOT).is_some_and(|i| i.is_present() && !plain(i)); if did { break; } }
    }
    // 東西一定要拿回來
    for i in [Menu::ENCHANTMENT_ITEM_SLOT, Menu::ENCHANTMENT_LAPIS_SLOT] { open.shift_click(i); bot.wait_ticks(3).await; }
    open.close();
    bot.wait_ticks(10).await;
    if choice.is_some() && !did { return Err("按了附魔，東西沒有變".into()); }
    Ok(did)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 鐵的有得附就附，鑽石的要等書櫃多；級數或青金石不夠就不附
    #[test]
    fn waits_for_a_good_enchantment() {
        assert_eq!(pick([1, 4, 8], 10, 3, false), Some(2));
        assert_eq!(pick([1, 4, 8], 30, 3, true), None, "鑽石的不隨便附");
        assert_eq!(pick([7, 18, 30], 30, 3, true), Some(2));
        assert_eq!(pick([7, 18, 30], 29, 64, true), None);
        assert_eq!(pick([7, 18, 30], 40, 2, false), None);
        assert_eq!(pick([0; 3], 40, 64, false), None, "還沒算好");
    }
    #[test]
    fn enchants_the_sword_first() {
        use ItemKind::*;
        let mut all = [IronBoots, Bow, DiamondChestplate, DiamondPickaxe, IronSword];
        all.sort_by_key(|&k| rank(k));
        assert_eq!(all, [IronSword, DiamondChestplate, IronBoots, DiamondPickaxe, Bow]);
        for k in [StonePickaxe, GoldenBoots, Shield, Bread, WoodenSword] { assert_eq!(rank(k), None); }
    }
    /// 附魔台南邊第四格真的是門，中間走得過去，站的地方看得到附魔台和釀造台
    #[test]
    fn walks_into_the_library() {
        use crate::estate::{self, Part, Taste};
        for (seed, east) in [(2, true), (5, false), (7, true)] {
            let plan = estate::design(&Taste::new(seed, east), &estate::manor());
            let find = |k: &str| plan.iter().find(|(_, w)| w.split(' ').next() == Some(k)).map(|a| *a.0);
            let (x, y, z) = find("enchanting_table").unwrap();
            assert!(plan[&(x, y, z + 4)].starts_with("oak_door"));
            for n in [1, 2, 3] { for h in 0..2 { assert!(plan.get(&(x, y + h, z + n)).is_none_or(|w| w == "air"), "{n} {h} 擋住了"); } }
            for n in [1, 2] { assert!(plan.get(&(x, y, z + 4 + n)).is_none_or(|w| w == "air" || w.contains("torch")), "門外擋住了：{:?}", plan.get(&(x, y, z + 4 + n))); }
            let _ = Part::Enchant;
            let (a, b, c) = find("brewing_stand").unwrap();
            assert!(b == y && (a - x).abs() <= 3 && c == z + 3, "釀造台要在門裡面旁邊");
        }
    }
}
