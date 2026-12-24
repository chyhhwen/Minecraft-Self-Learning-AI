//! 把真遊戲裡看到的東西填進迷你世界的 `World`。
//! 視野怎麼排、哪些動作能做，都直接用訓練時的 `observe` 和 `legal`，不抄第二份。
use azalea::block::{BlockState, fluid_state::{FluidKind, FluidState}};
use azalea::ecs::{entity::Entity, query::{QueryFilter, With}};
use azalea::entity::{Position, metadata::Cow};
use azalea::physics::collision::BlockWithShape;
use azalea::prelude::*;
use azalea::registry::{holder::{default::VANILLA_TAGS, tags::key::TagKey}, tags::blocks as tag};
use azalea::{BlockPos, EntityRef, Vec3, world::WorldName};
use mc_self_learn::world::*;
use std::collections::HashMap;

/// bot 不能去的地方，AI 會看成過不去
#[derive(Clone, Default)]
pub struct Fence {
    /// 活動範圍的中心，範圍跟迷你世界一樣大。沒設就不限制
    pub home: Option<BlockPos>,
    /// 剛剛試過不行的格子，還要避開幾步
    pub shut: HashMap<(i32, i32), u32>,
}
impl Fence {
    pub fn out(&self, p: BlockPos) -> bool {
        let c = SIZE as i32 / 2;
        self.shut.contains_key(&(p.x, p.z))
            || self.home.is_some_and(|h| [p.x - h.x, p.z - h.z].iter().any(|d| !(-c..c).contains(d)))
    }
}

/// bot 周圍現在的樣子。上是北，右是東。里程碑和步數要玩的時候才知道，這裡不填
pub fn look(bot: &Client, fence: &Fence) -> azalea::Result<World> {
    let mut w = World::blank();
    let me = block_at(bot.position()?);
    {
        let world = bot.world()?;
        let world = world.read();
        // 還沒載入的、不能去的地方都當成過不去
        terrain(&mut w, |p| world.get_block_state(me + p).filter(|_| !fence.out(me + p)).unwrap_or(BlockKind::Water.into()));
    }
    for cow in near::<With<Cow>>(bot)? {
        let d = block_at(cow.position()?) - me;
        if d.x.abs() <= RADIUS && d.y.abs() <= 1 && d.z.abs() <= RADIUS { w.cows.push((w.x + d.x, w.y + d.z)); }
    }
    w.dir = facing(bot.direction()?.y_rot());
    w.hp = bot.health()?.ceil() as i32;
    w.food = bot.hunger()?.food as i32;
    w.inv = bag(bot)?;
    Ok(w)
}

/// 四周的生物和掉在地上的東西，近的排前面。
/// 不能用 Azalea 的 nearest_entities：它拿著一個讀取鎖又去拿第二個，中間剛好有人要寫入，整個程式就卡死
pub fn near<F: QueryFilter>(bot: &Client) -> azalea::Result<Vec<EntityRef>> {
    let (world, me) = (bot.world_name()?, bot.position()?);
    let mut found: Vec<(Entity, f64)> = {
        let mut ecs = bot.ecs.write();
        let mut all = ecs.query_filtered::<(Entity, &WorldName, &Position), F>();
        all.iter(&ecs).filter(|e| *e.1 == world).map(|e| (e.0, e.2.distance_squared_to(me))).collect()
    };
    found.sort_by(|a, b| a.1.total_cmp(&b.1));
    Ok(found.into_iter().map(|e| bot.entity_ref_for(e.0)).collect())
}

/// 背包裡迷你世界認得的東西各有幾個
pub fn bag(bot: &Client) -> azalea::Result<[u32; ITEMS]> {
    let menu = bot.menu()?;
    let mut n = [0; ITEMS];
    for i in &menu.slots()[menu.player_slots_range()] {
        if let Some(k) = item(i.kind()) { n[k] += i.count() as u32; }
    }
    Ok(n)
}

/// 腳站在哪一格。站在半磚或農地上時高度有小數，加 0.5 才不會算到地板裡
pub fn block_at(p: Vec3) -> BlockPos {
    BlockPos::new(p.x.floor() as i32, (p.y + 0.5).floor() as i32, p.z.floor() as i32)
}

/// 遊戲的 0 度是南，順時針增加；迷你世界的 0～3 是上下左右
fn facing(yaw: f32) -> usize {
    [1, 2, 0, 3][(yaw / 90.0).round().rem_euclid(4.0) as usize]
}

/// 填周圍 9×9 的地形。at 的座標以腳站的那格為準：東、上、南
fn terrain(w: &mut World, at: impl Fn(BlockPos) -> BlockState) {
    let roof = !space(at(BlockPos::new(0, 2, 0))); // 頭頂有東西就跳不起來
    for z in -RADIUS..=RADIUS {
        for x in -RADIUS..=RADIUS {
            let column = |y| at(BlockPos::new(x, y, z));
            let stuck = roof && x.abs() + z.abs() == 1 && ground(&column) == Some(0);
            let b = match cell(&column) {
                Block::Grass | Block::Path if stuck => Block::Water,
                b => b,
            };
            w.set(w.x + x, w.y + z, b);
        }
    }
}

/// 一根柱子變成一格。at(0) 是腳的高度，at(1) 是頭，at(-1) 是地板
fn cell(at: impl Fn(i32) -> BlockState) -> Block {
    // 擋在前面的兩格裡有認得的東西就是它。礦排前面，才不會被同一柱的石頭蓋掉
    let front = [known(at(0)), known(at(1))];
    let order = [Block::Diamond, Block::Iron, Block::Coal, Block::Table, Block::Furnace, Block::Tree, Block::Stone];
    if let Some(b) = order.into_iter().find(|&b| front.contains(&Some(b))) { return b; }
    match ground(&at) {
        Some(y) => if tagged(at(y), tag::BASE_STONE_OVERWORLD) { Block::Path } else { Block::Grass },
        None => Block::Water, // 不認得又擋路的也算在這裡，AI 才不會去挖別人蓋的東西
    }
}

/// 走進這根柱子會踩在哪個高度：平走 -1、往下走一格 -2、往上跳一格 0。走不進去就沒有
pub fn ground(at: impl Fn(i32) -> BlockState) -> Option<i32> {
    let y = if space(at(0)) && space(at(1)) {
        [-1, -2].into_iter().find(|&y| !space(at(y)))
    } else {
        Some(0).filter(|_| space(at(1)) && space(at(2)))
    };
    y.filter(|&y| stand(at(y)))
}

fn tagged(s: BlockState, t: &TagKey<BlockKind>) -> bool { VANILLA_TAGS[t].contains(&s.into()) }

/// 迷你世界認得的方塊
pub fn known(s: BlockState) -> Option<Block> {
    Some(match BlockKind::from(s) {
        BlockKind::Stone | BlockKind::Deepslate => Block::Stone,
        BlockKind::CraftingTable => Block::Table,
        BlockKind::Furnace => Block::Furnace,
        _ if tagged(s, tag::LOGS) => Block::Tree,
        _ if tagged(s, tag::COAL_ORES) => Block::Coal,
        _ if tagged(s, tag::IRON_ORES) => Block::Iron,
        _ if tagged(s, tag::DIAMOND_ORES) => Block::Diamond,
        _ => return None,
    })
}

/// 水、岩漿，或是碰到會受傷、會卡住的東西
fn harmful(s: BlockState) -> bool {
    use BlockKind::{Cobweb, MagmaBlock, PowderSnow, WitherRose};
    FluidState::from(s).kind != FluidKind::Empty
        || [tag::PATHFINDING_DAMAGING, tag::FIRE, tag::CAMPFIRES].iter().any(|t| tagged(s, t))
        || matches!(BlockKind::from(s), Cobweb | MagmaBlock | PowderSnow | WitherRose)
}
/// 身體可以穿過去
fn space(s: BlockState) -> bool { s.is_collision_shape_empty() && !harmful(s) }
/// 可以站在上面。柵欄和牆高 1.5 格，跳不上去
fn stand(s: BlockState) -> bool {
    !s.is_collision_shape_empty() && !harmful(s) && s.base_collision_shape().bounds().max.y <= 1.0
}

/// 背包裡的東西算迷你世界的哪一種
pub fn item(k: ItemKind) -> Option<usize> {
    Some(match k {
        ItemKind::Stick => STICK,
        ItemKind::RawIron => ORE,
        ItemKind::IronIngot => INGOT,
        ItemKind::Diamond => DIAMOND,
        ItemKind::WoodenPickaxe => WOOD_PICK,
        ItemKind::StonePickaxe => STONE_PICK,
        ItemKind::IronPickaxe => IRON_PICK,
        _ if VANILLA_TAGS[items::LOGS].contains(&k) => LOG,
        _ if VANILLA_TAGS[items::PLANKS].contains(&k) => PLANK,
        _ if VANILLA_TAGS[items::COALS].contains(&k) => COAL,
        _ if VANILLA_TAGS[items::STONE_TOOL_MATERIALS].contains(&k) => COBBLE,
        _ => return None,
    })
}

/// 把 AI 看到的 9×9 畫成文字，給人對照遊戲畫面
pub fn draw(w: &World) -> String {
    let mut s = String::new();
    for y in w.y - RADIUS..=w.y + RADIUS {
        for x in w.x - RADIUS..=w.x + RADIUS {
            s.push(if (x, y) == (w.x, w.y) { '我' } else if w.cows.contains(&(x, y)) { '牛' } else {
                match w.at(x, y) {
                    Block::Grass => '．', Block::Tree => '樹', Block::Water => '擋', Block::Stone => '石',
                    Block::Coal => '煤', Block::Iron => '鐵', Block::Diamond => '鑽', Block::Table => '桌',
                    Block::Furnace => '爐', Block::Path => '路',
                }
            });
        }
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes::{Scene, scenes};
    use mc_self_learn::rng::Rng;
    use std::collections::HashMap;

    /// 平坦草地，再擺上這些方塊
    fn world(put: Vec<(i32, i32, i32, BlockKind)>) -> impl Fn(BlockPos) -> BlockState {
        let put: HashMap<_, _> = put.into_iter().map(|(x, y, z, k)| (BlockPos::new(x, y, z), k)).collect();
        move |p| put.get(&p).copied().unwrap_or(match p.y { 0.. => BlockKind::Air, -1 => BlockKind::GrassBlock, _ => BlockKind::Dirt }).into()
    }
    fn one(column: &[(i32, BlockKind)]) -> Block {
        let at = world(column.iter().map(|&(y, k)| (0, y, 0, k)).collect());
        cell(|y| at(BlockPos::new(0, y, 0)))
    }

    #[test]
    fn ten_scenes() {
        assert_eq!(scenes().len(), 10);
        for Scene { name, put, want } in scenes() {
            let mut w = World::blank();
            terrain(&mut w, world(put));
            let got = draw(&w);
            assert!(got == want, "{name}\n要：\n{want}\n得到：\n{got}");
        }
    }

    /// 同樣的地形，從真的方塊轉過來，跟迷你世界自己看到的，AI 的輸入和能做的動作要一模一樣
    #[test]
    fn same_input_as_training() {
        let mut rng = Rng::new(9);
        let mut kinds = [0; 10];
        for seed in 0..50 {
            let mut mini = World::new(seed);
            mini.cows.clear();
            for _ in 0..60 {
                let m = mini.legal();
                let a = loop { let k = rng.below(ACTIONS); if m >> k & 1 == 1 { break k; } };
                mini.step(a);
                mini.cows.clear();
            }
            // 這三種很少遇到，自己擺；往地圖中間擺才不會出界
            let inward = |v: i32| if v < SIZE as i32 / 2 { 1 } else { -1 };
            let (x, y) = (mini.x + inward(mini.x), mini.y + 2 * inward(mini.y));
            mini.set(x, y, Block::Table);
            mini.set(x + inward(mini.x), y, Block::Furnace);
            mini.set(x, y + inward(mini.y), Block::Path);
            let mut put = vec![];
            for z in -RADIUS..=RADIUS { for x in -RADIUS..=RADIUS {
                let b = mini.at(mini.x + x, mini.y + z);
                kinds[b as usize] += 1;
                let (y, k) = match b {
                    Block::Grass => continue,
                    Block::Tree => (0, BlockKind::BirchLog), Block::Water => (-1, BlockKind::Water),
                    Block::Stone => (0, BlockKind::Stone), Block::Coal => (0, BlockKind::DeepslateCoalOre),
                    Block::Iron => (0, BlockKind::IronOre), Block::Diamond => (0, BlockKind::DeepslateDiamondOre),
                    Block::Table => (0, BlockKind::CraftingTable), Block::Furnace => (0, BlockKind::Furnace),
                    Block::Path => (-1, BlockKind::Stone),
                };
                put.push((x, y, z, k));
            } }
            let mut real = World::blank();
            (real.dir, real.hp, real.food, real.steps, real.inv, real.goals) = (mini.dir, mini.hp, mini.food, mini.steps, mini.inv, mini.goals);
            terrain(&mut real, world(put));
            let (mut a, mut b) = (vec![], vec![]);
            mini.observe(&mut a);
            real.observe(&mut b);
            assert_eq!(a, b, "世界 {seed}");
            assert_eq!(mini.legal(), real.legal(), "世界 {seed}");
        }
        assert!(kinds.iter().all(|&n| n > 0), "每種方塊都要測到：{kinds:?}");
    }

    #[test]
    fn danger_is_not_walkable() {
        use BlockKind::*;
        for k in [Water, Lava, Cactus, MagmaBlock] { assert_eq!(one(&[(-1, k)]), Block::Water, "{k:?} 在地板"); }
        for k in [Water, Lava, Fire, SoulFire, Campfire, Cactus, SweetBerryBush, Cobweb, PowderSnow, WitherRose, Kelp] {
            assert_eq!(one(&[(0, k)]), Block::Water, "{k:?} 在腳邊");
        }
    }

    /// 遊戲裡每一種方塊的每一種狀態都轉一次：不能當掉，木頭一定是樹，水和岩漿一定過不去
    #[test]
    fn every_block_in_the_game() {
        let grass = BlockState::from(BlockKind::GrassBlock);
        let (mut logs, mut all) = (0, 0);
        for s in (0..=BlockState::MAX_ID).map(|i| BlockState::try_from(i).unwrap()) {
            let foot = cell(|y| match y { 0 => s, 1.. => BlockState::AIR, _ => grass });
            let floor = cell(|y| match y { 0.. => BlockState::AIR, _ => s });
            let name = BlockKind::from(s).to_str();
            all += 1;
            if name.ends_with("_log") || name.ends_with("_wood") {
                logs += 1;
                assert_eq!(foot, Block::Tree, "{s:?}");
            }
            if FluidState::from(s).kind != FluidKind::Empty { assert_eq!((foot, floor), (Block::Water, Block::Water), "{s:?}"); }
        }
        assert!(all > 20000 && logs >= 100, "{all} 種狀態，{logs} 種木頭");
    }

    /// 一邊一直找生物、一邊一直寫入，不能卡死。用 Azalea 的 nearest_entities 查幾十次就會卡住
    #[test]
    fn finding_mobs_never_locks_up() {
        use std::sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}, mpsc};
        let mut ecs = azalea::ecs::world::World::new();
        let mut spawn = |x| ecs.spawn((WorldName(azalea::Identifier::new("a")), Position::new(Vec3::new(x, 0., 0.)), azalea::entity::Jumping(false))).id();
        let me = spawn(0.);
        for i in [5, 3, 9] { spawn(i as f64); }
        let bot = Client::new(me, Arc::new(ecs.into()));
        let xs: Vec<f64> = near::<()>(&bot).unwrap().iter().map(|e| e.position().unwrap().x).collect();
        assert_eq!(xs, [0., 3., 5., 9.]);

        let (stop, (done, wait)) = (Arc::new(AtomicBool::new(false)), mpsc::channel());
        let (b, s) = (bot.clone(), stop.clone());
        std::thread::spawn(move || while !s.load(Relaxed) { b.set_jumping(true); });
        std::thread::spawn(move || { for _ in 0..50_000 { near::<()>(&bot).unwrap(); } done.send(()).unwrap(); });
        let ok = wait.recv_timeout(std::time::Duration::from_secs(30)).is_ok();
        stop.store(true, Relaxed);
        assert!(ok, "卡死了");
    }

    /// 範圍外面和剛試過不行的格子要看成過不去；頭頂有東西就跳不上去
    #[test]
    fn fence_and_roof() {
        let mut f = Fence { home: Some(BlockPos::new(100, 64, -50)), ..Default::default() };
        for (x, z, out) in [(100, -50, false), (76, -74, false), (123, -27, false), (75, -50, true), (124, -50, true), (100, -75, true), (100, -26, true)] {
            assert_eq!(f.out(BlockPos::new(x, 64, z)), out, "{x} {z}");
        }
        f.shut.insert((101, -50), 3);
        assert!(f.out(BlockPos::new(101, 70, -50)) && !Fence::default().out(BlockPos::new(9999, 0, 9999)));

        // 北邊高一格、東邊平的、西邊低一格
        let hill = vec![(0, 0, -1, BlockKind::Dirt), (-1, -1, 0, BlockKind::Air)];
        for (roof, north) in [(BlockKind::Air, Block::Grass), (BlockKind::OakLeaves, Block::Water)] {
            let mut w = World::blank();
            terrain(&mut w, world(hill.iter().copied().chain([(0, 2, 0, roof)]).collect()));
            assert_eq!([w.at(w.x, w.y - 1), w.at(w.x + 1, w.y), w.at(w.x - 1, w.y)], [north, Block::Grass, Block::Grass], "頭頂是 {roof:?}");
        }
    }

    #[test]
    fn directions_heights_items() {
        for (yaw, dir) in [(0.0, 1), (90.0, 2), (180.0, 0), (-180.0, 0), (270.0, 3), (-90.0, 3), (359.0, 1), (-725.0, 1), (44.0, 1), (46.0, 2)] {
            assert_eq!(facing(yaw), dir, "{yaw} 度");
        }
        for (y, want) in [(64.0, 64), (63.5, 64), (63.9375, 64), (-60.0, -60)] {
            assert_eq!(block_at(Vec3::new(-0.5, y, 1.2)), BlockPos::new(-1, want, 1), "高度 {y}");
        }
        use ItemKind::*;
        for (k, want) in [(OakLog, Some(LOG)), (CherryPlanks, Some(PLANK)), (Stick, Some(STICK)), (Cobblestone, Some(COBBLE)), (CobbledDeepslate, Some(COBBLE)),
            (Coal, Some(COAL)), (Charcoal, Some(COAL)), (RawIron, Some(ORE)), (IronIngot, Some(INGOT)), (ItemKind::Diamond, Some(DIAMOND)),
            (WoodenPickaxe, Some(WOOD_PICK)), (StonePickaxe, Some(STONE_PICK)), (IronPickaxe, Some(IRON_PICK)), (Dirt, None), (Air, None)] {
            assert_eq!(item(k), want, "{k:?}");
        }
    }
}
