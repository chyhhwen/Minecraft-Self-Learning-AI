//! 烽火台：有地獄之星才蓋。領地的空地上放 9 個鐵磚，上面放烽火台，餵一個鐵錠選挖得快。
//! 地獄之星要打倒凋零怪才有，她不會自己去叫凋零怪
use crate::{act::{self, Try}, boxes, build, home, manor, see::{self, Fence}, stock};
use azalea::block::BlockState;
use azalea::entity::ActiveEffects;
use azalea::inventory::Menu;
use azalea::physics::collision::BlockWithShape;
use azalea::prelude::*;
use azalea::protocol::packets::game::ServerboundSetBeacon;
use azalea::registry::builtin::{BlockKind, ItemKind, MenuKind, MobEffect};
use azalea::BlockPos;

/// 蓋在哪裡
const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/beacon.txt");
/// 9 個鐵磚和餵的那一個，做完還要留幾個補裝備
const IRON: i32 = 81 + 1 + 24;

/// 離蓋的東西幾格以上。整個帝國都畫滿了，再遠就沒有地方
const FAR: i32 = 2;

/// 在家裡：材料都夠了就帶著。回傳等一下要不要去蓋
pub async fn pack(bot: &Client) -> Try<bool> {
    let have = stock::with(&stock::bag(bot)?, &boxes::all());
    if std::path::Path::new(FILE).exists() || !ready(&have) { return Ok(false); }
    manor::craft(bot, &[("beacon".to_string(), 1), ("iron_block".to_string(), 9), ("iron_ingot".to_string(), 1)].into()).await?;
    Ok(act::count(bot, &ItemKind::Beacon.into())? > 0 && act::count(bot, &ItemKind::IronBlock.into())? >= 9)
}
/// 有星星（或做好的烽火台）、鐵也夠
fn ready(have: &stock::Pile) -> bool {
    let of = |k: &str| have.get(k).copied().unwrap_or(0);
    let head = of("beacon") > 0 || of("nether_star") > 0 && of("obsidian") >= 3 && of("glass") >= 5;
    // 鐵磚變不回鐵錠，多的不能算
    head && of("iron_block").min(9) * 9 + of("iron_ingot") >= IRON
}
/// 出門以後：挑離家最近的一塊平地蓋起來
pub async fn raise(bot: &Client, fence: &Fence) -> Try {
    let door = build::door().ok_or("沒有家")?;
    let cells = build::vacant(FAR);
    let mid = { let world = bot.world()?; let world = world.read(); flat(|p| world.get_block_state(p), &cells, door) }.ok_or("領地裡沒有平的空地可以放烽火台")?;
    build::pass(bot, fence, mid.west(2)).await?;
    put(bot, fence, mid).await?;
    crate::trial::save(FILE, format!("{} {} {}\n", mid.x, mid.y + 1, mid.z))?;
    light(bot, mid.up(1)).await?;
    println!("        烽火台亮了，在 {} {} {}", mid.x, mid.y + 1, mid.z);
    Ok(())
}
/// 站在西邊，把底下 9 個鐵磚和上面的烽火台放好。遠的先放，才不會擋到
pub async fn put(bot: &Client, fence: &Fence, mid: BlockPos) -> Try {
    let is = |k: BlockKind| move |s: BlockState| BlockKind::from(s) == k;
    for (x, z) in [1, 0, -1].into_iter().flat_map(|x| [-1, 0, 1].map(|z| (x, z))) { home::lay(bot, fence, mid.west(2), mid + BlockPos::new(x, 0, z), ItemKind::IronBlock, is(BlockKind::IronBlock)).await?; }
    home::lay(bot, fence, mid.west(2), mid.up(1), ItemKind::Beacon, is(BlockKind::Beacon)).await
}
/// 餵一個鐵錠，選挖得快。底座要等 4 秒才算得出來
pub async fn light(bot: &Client, at: BlockPos) -> Try {
    bot.wait_ticks(100).await;
    let open = act::unbox(bot, at).await?;
    let did = if open.kind()? != Some(MenuKind::Beacon) { Err("打開的不是烽火台".into()) } else { act::put(&open, ItemKind::IronIngot, Menu::BEACON_PAYMENT_SLOT, 1) };
    bot.wait_ticks(5).await;
    if did.is_ok() { bot.write_packet(ServerboundSetBeacon { primary: Some(MobEffect::Haste as u32), secondary: None }); }
    bot.wait_ticks(5).await;
    open.close();
    did?;
    for _ in 0..200 { bot.wait_ticks(1).await; if bot.component::<ActiveEffects>()?.0.contains_key(&MobEffect::Haste) { return Ok(()); } }
    Err("餵了鐵錠，烽火台沒有亮".into())
}
/// 離 door 最近、放得下的平地，回傳正中間那格。底下是實心的，上面看得到天，西邊留兩格站人
fn flat(at: impl Fn(BlockPos) -> Option<BlockState>, cells: &[(i32, i32)], door: BlockPos) -> Option<BlockPos> {
    let free: std::collections::HashSet<(i32, i32)> = cells.iter().copied().collect();
    let empty = |p: BlockPos| at(p).is_some_and(|s| s.is_air() || act::replaceable(s) && !crate::go::wet(s));
    let mut all: Vec<BlockPos> = cells.iter().flat_map(|&(x, z)| (-4..=4).map(move |y| BlockPos::new(x, door.y + y, z))).collect();
    all.sort_by_key(|p| (p.distance_squared_to(door), p.x, p.y, p.z));
    all.into_iter().find(|&m| {
        let around = || (-3..=1).flat_map(|x| (-1..=1).map(move |z| m + BlockPos::new(x, 0, z)));
        around().all(|p| free.contains(&(p.x, p.z)) && at(p.down(1)).is_some_and(|s| s.is_collision_shape_full()) && (0..3).all(|y| empty(p.up(y))))
            && (3..=60).all(|y| at(m.up(y)).is_none_or(|s| see::solid(s).is_none()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 星星、黑曜石、玻璃、鐵少一樣都不蓋；鐵磚和鐵錠一起算
    #[test]
    fn builds_only_with_everything() {
        let full = [("nether_star", 1), ("obsidian", 3), ("glass", 5), ("iron_ingot", IRON)];
        let pile = |all: &[(&str, i32)]| -> stock::Pile { all.iter().map(|&(k, n)| (k.to_string(), n)).collect() };
        assert!(ready(&pile(&full)));
        for n in 0..full.len() { let mut less = full; less[n].1 -= 1; assert!(!ready(&pile(&less)), "{:?}", full[n]); }
        assert!(ready(&pile(&[("beacon", 1), ("iron_block", 9), ("iron_ingot", 25)])));
        assert!(!ready(&pile(&[("beacon", 1), ("iron_block", 64)])), "還要一個鐵錠餵它");
    }
    /// 現在的領地放在哪裡：NOW=網頁 /blocks 存下來的檔 cargo test recorded_land
    #[test]
    fn recorded_land_fits_a_beacon() {
        let Some((_near, chunks, by)) = build::recorded() else { return };
        let cells: Vec<(i32, i32)> = build::vacant(FAR).into_iter().map(|c| (c.0 - by.x, c.1 - by.z)).collect();
        let got = flat(|p| chunks.get_block_state(p), &cells, build::door().unwrap() - by).map(|p| p + by);
        println!("烽火台：{got:?}");
        assert!(got.is_some());
    }
    /// 挑近的平地：水上、上面有屋頂、不平的、不是自己的空地都不要
    #[test]
    fn needs_flat_open_ground() {
        let door = BlockPos::new(0, 64, 0);
        let cells: Vec<(i32, i32)> = (4..30).flat_map(|x| (-6..=6).map(move |z| (x, z))).collect();
        let land = |p: BlockPos| Some(match p.y { ..=63 => BlockKind::GrassBlock, _ => BlockKind::Air }.into());
        let p = flat(land, &cells, door).unwrap();
        assert!(p.y == 64 && p.x == 7 && p.z == 0, "{p:?}");
        assert_eq!(flat(land, &cells[..20], door), None, "太窄");
        assert_eq!(flat(|p| if p.y == 63 { Some(BlockKind::Water.into()) } else { land(p) }, &cells, door), None, "水上");
        assert_eq!(flat(|p| if p.y == 80 { Some(BlockKind::Stone.into()) } else { land(p) }, &cells, door), None, "上面有東西就照不到天");
        assert!(flat(|p| if p.x < 15 && (p.x + p.z).rem_euclid(3) == 0 && p.y == 64 { Some(BlockKind::Stone.into()) } else { land(p) }, &cells, door).unwrap().x >= 16, "不平的跳過");
    }
}
