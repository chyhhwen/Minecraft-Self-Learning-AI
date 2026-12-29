//! 插火把：在地底太黑就在腳邊插一支，附近才不會生怪物。這是 bot 自己的規則，模型不知道。
use crate::{act::{self, Try}, see};
use azalea::{BlockPos, block::BlockState, prelude::*, registry::builtin::ItemKind};
use mc_self_learn::world::DIRS;
use std::collections::HashSet;

/// 自己插過的火把記在這裡，不然會當成別人家，旁邊 5 格都不敢挖
const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/torches.txt");
/// 火把的亮度是 14，每走一格少 1，剩 0 才會生怪物。這麼多格內有光就先不插
const GAP: i32 = 9;

pub fn load() -> HashSet<BlockPos> { std::fs::read_to_string(FILE).unwrap_or_default().lines().filter_map(parse).collect() }
fn parse(line: &str) -> Option<BlockPos> {
    let n: Vec<i32> = line.split(' ').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    let [x, y, z] = n[..] else { return None };
    Some(BlockPos::new(x, y, z))
}
pub fn save(lit: &HashSet<BlockPos>) {
    let text: String = lit.iter().map(|p| format!("{} {} {}\n", p.x, p.y, p.z)).collect();
    if let Err(e) = crate::trial::save(FILE, text) { println!("        火把的位置存不起來：{e}"); }
}

fn shines(s: BlockState) -> bool {
    use BlockKind::*;
    matches!(s.into(), Torch | WallTorch | SoulTorch | SoulWallTorch | Lantern | SoulLantern | Lava | Glowstone | SeaLantern | Shroomlight | JackOLantern | Campfire | SoulCampfire | Fire)
}

/// 在地底，附近又沒有會發光的東西。伺服器給的亮度 Azalea 沒有存，所以用距離算；隔著牆也算有光
pub fn dark(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos) -> bool {
    see::buried(&at, me).is_some() && !(-GAP..=GAP).any(|x| {
        let y = GAP - x.abs();
        (-y..=y).any(|y| { let z = GAP - x.abs() - y.abs(); (-z..=z).any(|z| at(me + BlockPos::new(x, y, z)).is_some_and(shines)) })
    })
}

/// 插在旁邊哪一格：空的、下面是石頭或土。先挑背後，不插在自己這格，不然往上墊會被擋住
fn spot(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos, dir: usize) -> Option<BlockPos> {
    [dir ^ 1, dir ^ 2, dir ^ 3, dir].into_iter().map(|d| me + BlockPos::new(DIRS[d].0, 0, DIRS[d].1)).find(|&p| {
        use mc_self_learn::world::Block::*;
        at(p).is_some_and(|s| s.is_air()) && at(p.down(1)).and_then(see::solid).is_some_and(|b| matches!(b, Stone | Dirt | Coal | Iron | Diamond))
    })
}

/// 插一支，回傳插在哪裡
pub async fn place(bot: &Client, me: BlockPos, dir: usize) -> Try<BlockPos> {
    act::halt(bot, me).await?;
    let to = { let world = bot.world()?; let world = world.read(); spot(|p| world.get_block_state(p), me, dir) }.ok_or("旁邊沒有地方插火把")?;
    bot.hold(ItemKind::Torch)?;
    act::face(bot, act::aim(bot, to.down(1), true)?.ok_or("看不到要插火把的地方")?).await?;
    bot.block_interact(to.down(1));
    for _ in 0..30 {
        bot.wait_ticks(1).await;
        if BlockKind::from(act::block(bot, to)?) == BlockKind::Torch { return Ok(to); }
    }
    Err("伺服器沒讓它插火把".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 地面在 64，下面都是石頭。0 40 0 開始往東是一條兩格高的隧道
    fn mine(put: &[(BlockPos, BlockKind)]) -> impl Fn(BlockPos) -> Option<BlockState> + use<> {
        let put = put.to_vec();
        move |p| Some(put.iter().find(|q| q.0 == p).map_or(if p.y >= 64 || (0..30).contains(&p.x) && p.z == 0 && (40..42).contains(&p.y) { BlockKind::Air } else { BlockKind::Stone }, |q| q.1).into())
    }
    fn at(x: i32, y: i32, z: i32) -> BlockPos { BlockPos::new(x, y, z) }

    #[test]
    fn lights_up_only_dark_places() {
        assert!(dark(mine(&[]), at(12, 40, 0)), "隧道裡很黑");
        assert!(!dark(mine(&[]), at(12, 64, 0)), "地面上不用");
        let torch = [(at(3, 40, 0), BlockKind::Torch)];
        assert!(!dark(mine(&torch), at(12, 40, 0)), "9 格外有火把");
        assert!(dark(mine(&torch), at(13, 40, 0)), "走遠了再插一支");
    }

    #[test]
    fn puts_it_behind_on_solid_ground() {
        let east = 3;
        assert_eq!(spot(mine(&[]), at(12, 40, 0), east), Some(at(11, 40, 0)), "插在背後");
        assert_eq!(spot(mine(&[(at(11, 40, 0), BlockKind::Cobblestone)]), at(12, 40, 0), east), Some(at(13, 40, 0)), "背後堵住就插前面");
        assert_eq!(spot(mine(&[(at(11, 39, 0), BlockKind::Air)]), at(12, 40, 0), east), Some(at(13, 40, 0)), "下面是空的插不住");
        assert_eq!(spot(mine(&[]), at(12, 20, 0), east), None, "四面都是石頭");
    }

    #[test]
    fn remembers_its_torches() { assert_eq!((parse("-3 40 7"), parse("1 2"), parse("")), (Some(at(-3, 40, 7)), None, None)); }
}
