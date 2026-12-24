//! 把 AI 選的動作在真遊戲裡做出來。每個動作都有時限，做不到就說原因，不會卡住。
use crate::see::{self, Fence};
use azalea::block::BlockState;
use azalea::bot::direction_looking_at;
use azalea::container::handle::ContainerHandle;
use azalea::core::direction::Direction;
use azalea::ecs::query::With;
use azalea::entity::metadata::{Cow, Item, ItemItem};
use azalea::interact::pick::pick_block;
use azalea::inventory::Menu;
use azalea::mining::StopMiningBlockEvent;
use azalea::prelude::*;
use azalea::registry::{HolderSet, builtin::MenuKind, holder::default::VANILLA_TAGS};
use azalea::{BlockPos, Vec3, WalkDirection};
use mc_self_learn::world::*;
use std::time::Duration;

type Try<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
type Kinds = HolderSet<ItemKind>;

/// 沒做成的原因。shut 是問題出在哪一格，之後先避開，才不會一直試同一個地方
pub struct Fail { pub why: String, pub shut: Option<BlockPos> }

/// 上下左右各是幾度
const YAW: [f32; 4] = [180., 0., 90., -90.];
const PICKS: [ItemKind; 3] = [ItemKind::IronPickaxe, ItemKind::StonePickaxe, ItemKind::WoodenPickaxe];

/// 做動作 a。w 是 AI 選的當下看到的樣子
pub async fn act(bot: &Client, w: &World, fence: &Fence, a: usize) -> Result<(), Fail> {
    let spot = spot(bot, w, a).unwrap_or(None);
    let secs = match a { 0..=3 => 4, 4 => 20, 11 => 16, _ => 8 };
    let did = tokio::time::timeout(Duration::from_secs(secs), run(bot, w, fence, a, spot)).await;
    // 不管成不成都把手腳放開，面向轉回 AI 以為的方向
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    if bot.is_mining() { bot.ecs.write().write_message(StopMiningBlockEvent { entity: bot.entity }); }
    bot.set_direction(YAW[if a < 4 { a } else { w.dir }], 0.);
    bot.wait_ticks(1).await;
    did.unwrap_or_else(|_| Err(format!("{secs} 秒內沒做完").into())).map_err(|e| Fail { why: e.to_string(), shut: spot })
}

/// 照規則可以、但真的做不到的動作：工作台或熔爐點不到；前面比較低，放下去會變成地板，AI 看不到
pub fn cannot(bot: &Client, w: &World) -> azalea::Result<u16> {
    let mut m = 0;
    if station(bot, w, Block::Table)?.is_none() { m |= 1 << 8 | 1 << 9 | 1 << 10 | 1 << 12; }
    if station(bot, w, Block::Furnace)?.is_none() { m |= 1 << 11; }
    if ground(bot, front(bot, w.dir)?)?.is_none_or(|y| y == -2) { m |= 1 << 7 | 1 << 10; }
    Ok(m)
}

/// 動作 a 會碰到哪一格：前面那格，或要用的工作台、熔爐
fn spot(bot: &Client, w: &World, a: usize) -> azalea::Result<Option<BlockPos>> {
    Ok(match a {
        0..=3 => Some(front(bot, a)?),
        4 | 7 | 10 => Some(front(bot, w.dir)?),
        8 | 9 | 12 => station(bot, w, Block::Table)?,
        11 => station(bot, w, Block::Furnace)?,
        _ => None,
    })
}

async fn run(bot: &Client, w: &World, fence: &Fence, a: usize, spot: Option<BlockPos>) -> Try {
    let to = || spot.ok_or(if a == 11 { "點不到熔爐" } else { "點不到工作台" });
    let (x, y) = if a < 4 { (w.x + DIRS[a].0, w.y + DIRS[a].1) } else { w.front() };
    match a {
        0..=3 if w.free(x, y) => {
            let to = to()?;
            walk(bot, to.up(ground(bot, to)?.ok_or("前面走不過去")? + 1)).await
        }
        0..=3 => Ok(()), // 前面有東西就只轉身，面向最後一起轉
        4 if w.cows.contains(&(x, y)) => hunt(bot, fence).await,
        4 => dig(bot, fence, to()?, w.at(x, y)).await,
        5 => craft(bot, items::PLANKS, None).await,
        6 => craft(bot, ItemKind::Stick, None).await,
        7 | 10 => {
            let item = if a == 7 { ItemKind::CraftingTable } else { ItemKind::Furnace };
            // 上次做好沒放成的先用掉
            if count(bot, &item.into())? == 0 {
                let table = if a == 10 { Some(station(bot, w, Block::Table)?.ok_or("點不到工作台")?) } else { None };
                craft(bot, item, table).await?;
            }
            place(bot, to()?, item).await
        }
        8 => craft(bot, ItemKind::WoodenPickaxe, Some(to()?)).await,
        9 => craft(bot, ItemKind::StonePickaxe, Some(to()?)).await,
        11 => smelt(bot, to()?).await,
        _ => craft(bot, ItemKind::IronPickaxe, Some(to()?)).await,
    }
}

// ---------- 走路

/// 走到隔壁那格的正中央。to 是腳要站的那格
async fn walk(bot: &Client, to: BlockPos) -> Try {
    loop {
        let body = bot.physics()?;
        let Some((yaw, jump)) = steer(bot.position()?, body.velocity, body.on_ground(), to.center_bottom()) else { return Ok(()) };
        if let Some(yaw) = yaw { bot.set_direction(yaw, 0.); }
        bot.walk(if yaw.is_some() { WalkDirection::Forward } else { WalkDirection::None });
        bot.set_jumping(jump);
        bot.wait_ticks(1).await;
    }
}

/// 這一刻要往幾度按前進、要不要跳，才會剛好停在 to。不用按就讓它自己滑過去，到了就是 None
fn steer(at: Vec3, v: Vec3, on_ground: bool, to: Vec3) -> Option<(Option<f32>, bool)> {
    let up = to.y - at.y;
    // 放開之後還會滑：地上每 tick 剩 0.546 倍，加起來 2.2 倍。往下走會有一段在空中，要更早放
    let slide = if up < -0.6 { 5. } else { 2.2 };
    let (x, z) = (to.x - at.x - v.x * slide, to.z - at.z - v.z * slide);
    let off = x.hypot(z);
    if on_ground && up.abs() < 0.6 && off < 0.11 && v.x.hypot(v.z) < 0.01 { return None; }
    Some(((off > 0.11).then(|| (-x).atan2(z).to_degrees() as f32), up > 0.6))
}

/// 往遠一點的地方走一 tick。下一格不能走就停
fn toward(bot: &Client, fence: &Fence, to: Vec3) -> azalea::Result<()> {
    let (at, w) = (bot.position()?, see::look(bot, fence)?);
    let d = to - at;
    let far = d.horizontal_distance().max(0.01);
    let me = see::block_at(at);
    let next = see::block_at(at + Vec3::new(d.x / far * 0.7, 0., d.z / far * 0.7)) - me;
    // 斜著走會擦到旁邊兩格，也要能走
    let ok = [(next.x, next.z), (next.x, 0), (0, next.z)].iter().all(|&(x, z)| (x, z) == (0, 0) || w.free(w.x + x, w.y + z));
    bot.set_direction((-d.x).atan2(d.z).to_degrees() as f32, 0.);
    bot.walk(if ok && far > 0.2 { WalkDirection::Forward } else { WalkDirection::None });
    bot.set_jumping(ok && (next.x, next.z) != (0, 0) && ground(bot, me + BlockPos::new(next.x, 0, next.z))? == Some(0));
    Ok(())
}

// ---------- 挖和撿

/// 挖掉前面的方塊，把掉的東西撿起來
async fn dig(bot: &Client, fence: &Fence, column: BlockPos, kind: Block) -> Try {
    let at = find(bot, column, kind)?.ok_or("那裡沒有東西可以挖")?;
    let point = aim(bot, at, false)?.ok_or("看不到那個方塊")?;
    if kind != Block::Tree { PICKS.iter().any(|&p| bot.hold(p).is_ok()); } // 拿最好的鎬
    let item = match kind { Block::Tree => LOG, Block::Stone => COBBLE, Block::Coal => COAL, Block::Iron => ORE, _ => DIAMOND };
    let before = see::bag(bot)?[item];
    face(bot, point).await?;
    bot.start_mining(at);
    bot.wait_ticks(2).await;
    while bot.is_mining() { bot.wait_ticks(1).await; }
    for t in 0..60 {
        if see::bag(bot)?[item] > before { return Ok(()); }
        // 伺服器不同意的話，方塊會變回來
        if t == 15 && find(bot, column, kind)? == Some(at) { return Err("伺服器沒讓它挖掉".into()); }
        if t >= 15 && let Some(p) = drop_of(bot, |k| see::item(k) == Some(item))? { toward(bot, fence, p)?; }
        bot.wait_ticks(1).await;
    }
    println!("        挖掉了，但東西沒撿到");
    Ok(())
}

/// 追牛、打死、撿肉。肚子餓就吃，不餓就留著
async fn hunt(bot: &Client, fence: &Fence) -> Try {
    let Some(cow) = bot.nearest_entities::<With<Cow>>()?.first().cloned() else { return Err("牛不見了".into()) };
    PICKS.iter().any(|&p| bot.hold(p).is_ok()); // 沒有劍，鎬打起來也比空手快
    while cow.exists() && cow.is_alive() {
        let body = cow.position()?.up(cow.dimensions()?.height as f64 / 2.);
        let eye = bot.eye_position()?;
        toward(bot, fence, body)?;
        if eye.distance_to(body) < 3. {
            bot.walk(WalkDirection::None);
            let d = direction_looking_at(eye, body);
            bot.set_direction(d.y_rot(), d.x_rot());
            if !bot.has_attack_cooldown() { cow.attack(); }
        }
        bot.wait_ticks(1).await;
    }
    let before = count(bot, &meat())?;
    for _ in 0..80 {
        if count(bot, &meat())? > before { break; }
        if let Some(p) = drop_of(bot, |k| meat().contains(k, &VANILLA_TAGS))? { toward(bot, fence, p)?; }
        bot.wait_ticks(1).await;
    }
    while eat(bot).await? {}
    Ok(())
}

fn meat() -> Kinds { vec![ItemKind::Beef, ItemKind::CookedBeef].into() }

/// 有肉又吃得下就吃一塊，回傳有沒有吃到
pub async fn eat(bot: &Client) -> Try<bool> {
    let food = bot.hunger()?.food;
    if food > 17 || count(bot, &meat())? == 0 { return Ok(false); }
    bot.hold(meat())?;
    bot.walk(WalkDirection::None);
    bot.set_direction(bot.direction()?.y_rot(), -90.); // 看天空，才不會點到前面的東西
    bot.wait_ticks(2).await;
    bot.start_use_item();
    for _ in 0..50 {
        if bot.hunger()?.food > food { return Ok(true); }
        bot.wait_ticks(1).await;
    }
    Err("肉吃不下去".into())
}

/// 附近掉在地上的東西，最近的那個在哪
fn drop_of(bot: &Client, want: impl Fn(ItemKind) -> bool) -> azalea::Result<Option<Vec3>> {
    let me = bot.position()?;
    for e in bot.nearest_entities::<With<Item>>()? {
        let p = e.position()?;
        if p.distance_to(me) > 6. { break; }
        if e.get_component::<ItemItem>().is_some_and(|i| want(i.0.kind())) { return Ok(Some(p)); }
    }
    Ok(None)
}

// ---------- 合成、放東西、燒

/// 合成一次。table 是工作台，沒有就用背包裡的 2×2
async fn craft(bot: &Client, what: impl Into<Kinds>, table: Option<BlockPos>) -> Try {
    let what = what.into();
    let before = count(bot, &what)?;
    match table {
        Some(t) => {
            face(bot, aim(bot, t, false)?.ok_or("點不到工作台")?).await?;
            let table = bot.open_crafting_table_at_with_timeout_ticks(t, Some(40)).await?;
            table.craft(what.clone()).await?;
            bot.wait_ticks(3).await; // 太早關的話，伺服器送來的背包修正會被丟掉
        }
        None => {
            bot.open_inventory()?.craft(what.clone()).await?;
            bot.wait_ticks(3).await;
        }
    }
    if count(bot, &what)? > before { Ok(()) } else { Err("做好的東西沒進背包".into()) }
}

/// 把背包裡的方塊放在前面的地上
async fn place(bot: &Client, column: BlockPos, item: ItemKind) -> Try {
    let floor = column.up(ground(bot, column)?.ok_or("前面沒有地面")?);
    let at = floor.up(1);
    walk(bot, see::block_at(bot.position()?)).await?; // 身體超出自己這格會擋住，先站回正中央
    if !block(bot, at)?.is_air() {
        // 花草會擋住，先拔掉
        face(bot, at.center()).await?;
        bot.start_mining(at);
        while !block(bot, at)?.is_air() { bot.wait_ticks(1).await; }
    }
    bot.hold(item)?;
    face(bot, aim(bot, floor, true)?.ok_or("看不到前面的地面")?).await?;
    bot.block_interact(floor);
    for _ in 0..40 {
        bot.wait_ticks(1).await;
        if matches!((item, block(bot, at)?.into()), (ItemKind::CraftingTable, BlockKind::CraftingTable) | (ItemKind::Furnace, BlockKind::Furnace)) { return Ok(()); }
    }
    Err("伺服器沒讓它放下去".into())
}

/// 燒一個鐵錠，要等 10 秒
async fn smelt(bot: &Client, at: BlockPos) -> Try {
    let ingot = ItemKind::IronIngot.into();
    let before = count(bot, &ingot)?;
    face(bot, aim(bot, at, false)?.ok_or("點不到熔爐")?).await?;
    let furnace = bot.open_container_at_with_timeout_ticks(at, Some(40)).await?;
    if furnace.kind()? != Some(MenuKind::Furnace) { return Err("那不是熔爐".into()); }
    bot.wait_ticks(2).await; // 等裡面的東西送過來
    let empty = |i: usize| furnace.menu().map(|m| m.slot(i).is_none_or(|s| s.is_empty()));
    if empty(Menu::FURNACE_RESULT_SLOT)? {
        let lit = block(bot, at)?.to_trait().property_map().get("lit").is_some_and(|v| *v == "true");
        if empty(Menu::FURNACE_INGREDIENT_SLOT)? { put(&furnace, ItemKind::RawIron, Menu::FURNACE_INGREDIENT_SLOT)?; }
        if !lit && empty(Menu::FURNACE_FUEL_SLOT)? { put(&furnace, items::COALS, Menu::FURNACE_FUEL_SLOT)?; }
        while empty(Menu::FURNACE_RESULT_SLOT)? { bot.wait_ticks(1).await; }
    }
    furnace.shift_click(Menu::FURNACE_RESULT_SLOT);
    bot.wait_ticks(5).await;
    if count(bot, &ingot)? > before { Ok(()) } else { Err("鐵錠沒進背包".into()) }
}

/// 從背包拿一個放進容器的第 to 格
fn put(into: &ContainerHandle, what: impl Into<Kinds>, to: usize) -> Try {
    let (menu, what) = (into.menu()?, what.into());
    let from = menu.player_slots_range().find(|&i| menu.slot(i).is_some_and(|s| what.contains(s.kind(), &VANILLA_TAGS))).ok_or("材料不夠")?;
    into.left_click(from);
    into.right_click(to);
    into.left_click(from);
    Ok(())
}

// ---------- 看和數

fn block(bot: &Client, at: BlockPos) -> azalea::Result<BlockState> {
    Ok(bot.world()?.read().get_block_state(at).unwrap_or_default())
}

/// 面向 dir 的時候前面那根柱子，高度是腳那格
fn front(bot: &Client, dir: usize) -> azalea::Result<BlockPos> {
    Ok(see::block_at(bot.position()?) + BlockPos::new(DIRS[dir].0, 0, DIRS[dir].1))
}

fn ground(bot: &Client, column: BlockPos) -> azalea::Result<Option<i32>> {
    let world = bot.world()?;
    let world = world.read();
    Ok(see::ground(|y| world.get_block_state(column.up(y)).unwrap_or_default()))
}

/// 這根柱子裡 AI 看到的那個方塊：先看頭的高度，再看腳
fn find(bot: &Client, column: BlockPos, kind: Block) -> azalea::Result<Option<BlockPos>> {
    let world = bot.world()?;
    let world = world.read();
    Ok([1, 0].map(|y| column.up(y)).into_iter().find(|&p| world.get_block_state(p).and_then(see::known) == Some(kind)))
}

/// 視野裡最近又點得到的工作台或熔爐
fn station(bot: &Client, w: &World, kind: Block) -> azalea::Result<Option<BlockPos>> {
    let me = see::block_at(bot.position()?);
    let mut all = vec![];
    for z in -RADIUS..=RADIUS { for x in -RADIUS..=RADIUS {
        if w.at(w.x + x, w.y + z) == kind && let Some(p) = find(bot, me + BlockPos::new(x, 0, z), kind)? { all.push((x * x + z * z, p)); }
    } }
    all.sort_by_key(|a| a.0);
    for (_, p) in all { if aim(bot, p, false)?.is_some() { return Ok(Some(p)); } }
    Ok(None)
}

/// 從現在的位置看得到那個方塊的哪一點，太遠或被擋住就沒有。top 是一定要點在頂面
fn aim(bot: &Client, at: BlockPos, top: bool) -> azalea::Result<Option<Vec3>> {
    let (eye, reach) = (bot.eye_position()?, bot.attributes()?.block_interaction_range.calculate());
    let world = bot.world()?;
    let world = world.read();
    let (c, h) = (at.center(), 0.49);
    Ok([c, c.up(h), c.north(h), c.south(h), c.east(h), c.west(h), c.down(h)].into_iter().find(|&p| {
        let hit = pick_block(direction_looking_at(eye, p), eye, &world.chunks, reach);
        !hit.miss && hit.block_pos == at && (!top || hit.direction == Direction::Up)
    }))
}

async fn face(bot: &Client, p: Vec3) -> azalea::Result<()> {
    let d = direction_looking_at(bot.eye_position()?, p);
    bot.set_direction(d.y_rot(), d.x_rot());
    bot.wait_ticks(2).await; // 等伺服器收到新的面向和手上的東西
    Ok(())
}

/// 背包裡有幾個
fn count(bot: &Client, what: &Kinds) -> azalea::Result<i32> {
    let menu = bot.menu()?;
    Ok(menu.slots()[menu.player_slots_range()].iter().filter(|i| what.contains(i.kind(), &VANILLA_TAGS)).map(|i| i.count()).sum())
}

#[cfg(test)]
mod tests {
    use super::*;
    use azalea::core::position::ChunkPos;
    use azalea::entity::{Jumping, LookDirection, Physics};
    use azalea::pathfinder::simulation::{SimulatedPlayerBundle, Simulation};
    use azalea::world::{Chunk, ChunkStorage, PartialChunkStorage};
    use azalea::ClientMovementState;

    /// 用 Azalea 的物理引擎真的走一次：四個方向、平走、上一格、下一格，從格子裡各種偏的位置出發
    #[test]
    fn stops_in_the_middle_of_the_next_cell() {
        let from = BlockPos::new(8, 70, 8);
        for (dir, (dx, dz)) in DIRS.into_iter().enumerate() {
            for up in [-1, 0, 1] {
                let to = from + BlockPos::new(dx, up, dz);
                // 腳下和目的地各一根柱子，再過去是懸崖：衝過頭就會掉下去
                let (mut near, mut chunks) = (PartialChunkStorage::default(), ChunkStorage::default());
                near.set(&ChunkPos::new(0, 0), Some(Chunk::default()), &mut chunks);
                for p in [from, to] { chunks.set_block_state(p.down(1), BlockKind::Stone.into()); }
                for (ox, oz) in [(0., 0.), (0.25, 0.25), (-0.25, 0.25), (0.25, -0.25), (-0.25, -0.25)] {
                    let start = from.center_bottom() + Vec3::new(ox, 0., oz);
                    let mut sim = Simulation::new(chunks.clone(), SimulatedPlayerBundle::new(start));
                    for _ in 0..5 { sim.tick(); } // 等它落地
                    let mut t = 0;
                    loop {
                        let (at, body) = (sim.position(), sim.component::<Physics>());
                        let Some((yaw, jump)) = steer(at, body.velocity, body.on_ground(), to.center_bottom()) else { break };
                        let mut me = sim.app.world_mut().entity_mut(sim.entity);
                        if let Some(yaw) = yaw { me.insert(LookDirection::new(yaw, 0.)); }
                        me.get_mut::<ClientMovementState>().unwrap().move_direction = if yaw.is_some() { WalkDirection::Forward } else { WalkDirection::None };
                        **me.get_mut::<Jumping>().unwrap() = jump;
                        sim.tick();
                        t += 1;
                        // 身體半寬 0.3，過了正中央再多 0.2 就會碰到再過去那格，那裡可能是岩漿
                        let past = sim.position() - to.center_bottom();
                        assert!(past.x * dx as f64 + past.z * dz as f64 <= 0.15, "方向 {dir} 高低 {up} 從 {ox} {oz}：衝過頭 {past:?}");
                        assert!(t < 60 && sim.position().y > 68., "方向 {dir} 高低 {up} 從 {ox} {oz}：{t} tick 後在 {:?}", sim.position());
                    }
                    let off = sim.position() - to.center_bottom();
                    assert!(off.x.abs() < 0.15 && off.z.abs() < 0.15 && off.y.abs() < 0.01, "方向 {dir} 高低 {up} 從 {ox} {oz}：停在偏 {off:?}");
                }
            }
        }
    }
}
