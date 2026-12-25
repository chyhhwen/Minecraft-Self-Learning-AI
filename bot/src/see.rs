//! 把真遊戲裡看到的東西填進迷你世界的 `World`。
//! 哪些動作能做、任務怎麼拆，都直接用訓練時的 `legal` 和 `task`，不抄第二份。
use azalea::block::{BlockState, fluid_state::{FluidKind, FluidState}};
use azalea::ecs::{entity::Entity, query::{Or, QueryFilter, With}};
use azalea::entity::{Position, metadata::{AbstractAgeableBaby, Chicken, Cow, CustomName, Pig, Sheep}};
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
    update(bot, fence, &mut w)?;
    Ok(w)
}

/// 把現在看到的填進 w，以前看過的地方留著。w.x、w.y、w.z、w.steps 要先設好
pub fn update(bot: &Client, fence: &Fence, w: &mut World) -> azalea::Result<()> {
    let me = block_at(bot.position()?);
    let cows = animals(bot)?;
    {
        let world = bot.world()?;
        let world = world.read();
        // 還沒載入的、不能去的地方都當成牆：過不去，也不要挖
        w.look(|x, y, z| {
            let p = me + BlockPos::new(x, z, y);
            if fence.out(p) { Some(Block::Wall) } else { cell_at(|p| world.get_block_state(p), p) }
        });
    }
    w.cows.clear();
    for cow in cows {
        let d = block_at(cow.position()?) - me;
        if d.x.abs() <= RADIUS && d.y.abs() <= 1 && d.z.abs() <= RADIUS { w.cows.push((w.x + d.x, w.y + d.z)); }
    }
    w.dir = facing(bot.direction()?.y_rot());
    w.hp = bot.health()?.ceil() as i32;
    w.food = bot.hunger()?.food as i32;
    w.inv = bag(bot)?;
    Ok(())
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

/// 可以打來吃的動物，近的排前面。幼獸沒有肉；有名字的是別人養的
pub fn animals(bot: &Client) -> azalea::Result<Vec<EntityRef>> {
    let mut all = near::<Or<(With<Cow>, With<Pig>, With<Sheep>, With<Chicken>)>>(bot)?;
    all.retain(|e| !e.get_component::<AbstractAgeableBaby>().is_some_and(|b| b.0) && !e.get_component::<CustomName>().is_some_and(|n| n.0.is_some()));
    Ok(all)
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

fn tagged(s: BlockState, t: &TagKey<BlockKind>) -> bool { VANILLA_TAGS[t].contains(&s.into()) }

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

/// 真的方塊算迷你世界的哪一種，身體可以穿過去就是 None
pub fn solid(s: BlockState) -> Option<Block> {
    use BlockKind::*;
    if space(s) { return None; }
    let k = BlockKind::from(s);
    Some(match k {
        Stone | Deepslate => Block::Stone,
        CraftingTable => Block::Table,
        Furnace => Block::Furnace,
        _ if tagged(s, tag::LOGS) => Block::Tree,
        _ if tagged(s, tag::COAL_ORES) => Block::Coal,
        _ if tagged(s, tag::IRON_ORES) => Block::Iron,
        _ if tagged(s, tag::DIAMOND_ORES) => Block::Diamond,
        _ if !stand(s) => Block::Water,
        Dirt | GrassBlock | CoarseDirt | RootedDirt | Podzol | Mycelium | Mud | Clay | Gravel | Sand | RedSand | SnowBlock => Block::Dirt,
        _ if tagged(s, tag::BASE_STONE_OVERWORLD) => Block::Dirt, // 花崗岩這些掉的東西用不到，當成土挖開就好
        _ => Block::Wall,
    })
}

/// p 那一格算哪一種。沒載入的當成牆。
/// 湖底的沙和礫石當成水：挖了整疊會掉下來，水跟著灌進洞裡
pub fn cell_at(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos) -> Option<Block> {
    let falls = |s: BlockState| matches!(s.into(), BlockKind::Sand | BlockKind::RedSand | BlockKind::Gravel);
    let Some(s) = at(p) else { return Some(Block::Wall) };
    if falls(s) {
        let top = (1..=16).find_map(|n| at(p.up(n)).filter(|&s| !falls(s)));
        if top.is_some_and(|s| FluidState::from(s).kind != FluidKind::Empty) { return Some(Block::Water); }
    }
    solid(s)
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
                    Block::Furnace => '爐', Block::Path => '路', Block::Dirt => '土', Block::Wall => '牆',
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
    /// 東邊那根柱子換成這樣，AI 看到什麼
    fn cell(column: impl Fn(i32) -> BlockState) -> Block {
        let flat = world(vec![]);
        let w = seen(|p| if (p.x, p.z) == (1, 0) { column(p.y) } else { flat(p) });
        w.at(w.x + 1, w.y)
    }
    /// 在湖底下面：頭頂是一疊沙，最上面是水就不能挖，是空氣就可以
    #[test]
    fn never_drains_a_lake() {
        for (top, ok) in [(BlockKind::Water, false), (BlockKind::Air, true)] {
            let w = seen(|p| match p.y { 0 | 1 if (p.x, p.z) == (0, 0) => BlockKind::Air, 2..=4 => BlockKind::Sand, 5.. => top, _ => BlockKind::Dirt }.into());
            assert_eq!(w.legal() >> UP & 1 == 1, ok, "上面是 {top:?}");
        }
    }
    fn seen(at: impl Fn(BlockPos) -> BlockState) -> World {
        let mut w = World::blank();
        w.look(|x, y, z| cell_at(|p| Some(at(p)), BlockPos::new(x, z, y)));
        w
    }

    #[test]
    fn ten_scenes() {
        assert_eq!(scenes().len(), 10);
        for Scene { name, put, want } in scenes() {
            let w = seen(world(put));
            let got = draw(&w);
            assert!(got == want, "{name}\n要：\n{want}\n得到：\n{got}");
        }
    }

    /// 可以往下挖的地板、旁邊有岩漿的牆
    #[test]
    fn digs_only_where_safe() {
        use BlockKind::*;
        let down = |put| seen(world(put)).legal() >> DOWN & 1 == 1;
        assert!(down(vec![]), "泥土地");
        for k in [OakPlanks, Cobblestone, OakLeaves] { assert!(!down(vec![(0, -1, 0, k)]), "{k:?} 不要挖"); }
        for (x, y, z, k) in [(0, -2, 0, Lava), (0, -2, 0, Air), (1, -1, 0, Lava), (0, -1, 1, Water)] { assert!(!down(vec![(x, y, z, k)]), "{x} {y} {z} 是 {k:?}"); }
        for (near, want) in [(Stone, Block::Dirt), (Lava, Block::Water)] {
            let w = seen(world(vec![(1, 0, 0, Dirt), (1, 1, 0, Dirt), (2, 1, 0, near)]));
            assert_eq!(w.at(w.x + 1, w.y), want, "土牆後面是 {near:?}");
        }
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
        for (roof, north) in [(BlockKind::Air, Block::Grass), (BlockKind::OakLeaves, Block::Dirt)] {
            let w = seen(world(hill.iter().copied().chain([(0, 2, 0, roof)]).collect()));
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
