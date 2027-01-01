//! 把真遊戲裡看到的東西填進迷你世界的 `World`。
//! 哪些動作能做、任務怎麼拆，都直接用訓練時的 `legal` 和 `task`，不抄第二份。
use crate::farm::Farm;
use azalea::block::{BlockState, fluid_state::{FluidKind, FluidState}};
use azalea::ecs::{entity::Entity, query::{Or, QueryFilter, With}};
use azalea::entity::{Position, metadata::{AbstractAgeableBaby, AbstractMonster, Aggressive, Chicken, Cow, CustomName, Ghast, Hoglin, IronGolem, MagmaCube, Phantom, Pig, Sheep, Shulker, Slime}};
use azalea::physics::collision::BlockWithShape;
use azalea::prelude::*;
use azalea::registry::{builtin::EntityKind, holder::{default::VANILLA_TAGS, tags::key::TagKey}, item::{ItemComponentsExt, ItemStack, components::{Damage, MaxDamage}}, tags::blocks as tag};
use azalea::{BlockPos, EntityRef, Vec3, world::WorldName};
use mc_self_learn::{task::{self, Near}, world::*};
use std::{collections::HashMap, sync::LazyLock};

/// 記得住的範圍邊長幾格，會跟著 bot 走
pub const AREA: usize = 96;
/// AI 玩的時候看得到前後左右幾格
pub const EYES: i32 = 16;
/// 離別人蓋的東西幾格以內不要挖，也不要打那裡的動物
pub const HOME: i32 = 5;

/// bot 不能去的地方，AI 會看成過不去
#[derive(Clone, Default)]
pub struct Fence {
    /// 剛剛試過不行的格子，還要避開幾步
    pub shut: HashMap<(i32, i32), u32>,
    /// 自己種的田：不算別人蓋的，但也不要踩進去或挖掉
    pub farms: Vec<Farm>,
    /// 自己插的火把，也不算別人蓋的
    pub lit: std::collections::HashSet<BlockPos>,
}
impl Fence {
    pub fn out(&self, p: BlockPos) -> bool {
        self.shut.contains_key(&(p.x, p.z))
    }
    /// 自己種的小麥，走路繞開。人已經站在大田裡的話，大田就不擋路，不然會走不出來
    pub fn crop(&self, p: BlockPos, me: BlockPos) -> bool {
        self.farms.iter().any(|f| f.grows(p)) && !self.farms.iter().any(|f| f.big() && f.has(me) && self.farms.iter().any(|o| o.big() && o.grows(p)))
    }
}

/// bot 周圍現在的樣子。上是北，右是東。里程碑和步數要玩的時候才知道，這裡不填
pub fn look(bot: &Client, fence: &Fence) -> azalea::Result<World> {
    let mut w = World::sized(AREA);
    update(bot, fence, &mut w)?;
    Ok(w)
}

/// 把現在看到的填進 w，以前看過的地方留著。w.x、w.y、w.z、w.steps 要先設好
pub fn update(bot: &Client, fence: &Fence, w: &mut World) -> azalea::Result<()> {
    let me = crate::go::afloat(bot)?.unwrap_or(block_at(bot.position()?));
    let cows = animals(bot)?;
    let built;
    {
        let world = bot.world()?;
        let world = world.read();
        built = theirs(buildings(|p| world.get_block_state(p), me, w.eyes, &fence.farms), fence);
        // 還沒載入的、不能去的地方、別人家旁邊的都當成牆：不要挖
        w.look(|x, y, z| {
            let p = me + BlockPos::new(x, z, y);
            if fence.out(p) { return Some(Block::Wall); }
            if crop(p, me, &fence.farms) { return Some(Block::Water); }
            let b = cell_at(|p| world.get_block_state(p), p);
            guarded(if x.abs().max(y.abs()) > RADIUS { exposed(b, p, |p| world.get_block_state(p)) } else { b }, p, &built)
        });
    }
    {
        let world = bot.world()?;
        let world = world.read();
        w.see_water(|x, z| crate::go::surface(|p| world.get_block_state(p), me + BlockPos::new(x, 0, z)).filter(|p| !fence.out(*p)).map(|p| p.y - me.y));
    }
    let mut seen = vec![];
    for cow in cows {
        let Ok(at) = cow.position().map(block_at) else { continue }; // 剛好消失了
        if fence.out(at) || close(at, &built) { continue; } // 別人家旁邊的可能是養的
        let d = at - me;
        let far = d.x.abs().max(d.z.abs());
        if far <= w.eyes && d.y.abs() <= if far <= RADIUS { 1 } else { 4 } { seen.push((w.x + d.x, w.y + d.z)); }
    }
    // 走不到的不算，不然會一直以為有東西吃
    w.cows = seen;
    let seen = if Near::of(w, task::COW).reaches_cow() { std::mem::take(&mut w.cows) } else { vec![] };
    w.see_cows(seen);
    w.clock = crate::clock();
    let night = w.night();
    let (bold, eye) = (crate::act::bold(bot)?, bot.eye_position()?);
    let mut seen = vec![];
    for (foe, kind) in foes(bot)? {
        // 剛好消失就當牠不在。真的發生過，裝備快齊了，卻因為讀不到一隻怪物的位置就結束整場
        let (Ok(feet), Ok(what), Ok(size)) = (foe.position(), foe.kind(), foe.dimensions()) else { continue };
        let at = block_at(feet);
        let d = at - me;
        if d.x.abs() > SIGHT || d.z.abs() > SIGHT { continue; }
        // 蜘蛛白天不會主動打人，沉屍白天只打水裡的人
        if !night && match what { EntityKind::Spider | EntityKind::CaveSpider => true, EntityKind::Drowned => !bot.physics()?.is_in_water(), _ => false } { continue; }
        let world = bot.world()?;
        let world = world.read();
        let get = |p| world.get_block_state(p);
        let body = feet.up(size.height as f64 / 2.);
        if threat(get, me, at) && minds(bold, body.distance_to(eye), || crate::magic::clear(get, eye, body)) { seen.push(Foe { kind, x: w.x + d.x, y: w.y + d.z, z: w.z + d.y }); }
    }
    w.see_foes(seen);
    w.dir = facing(bot.direction()?.y_rot());
    w.hp = bot.health()?.ceil() as i32;
    w.food = bot.hunger()?.food as i32;
    (w.inv, w.left) = (bag(bot)?, left(bot)?);
    Ok(())
}

/// 一看就是人蓋的方塊。工作台、熔爐和鵝卵石不算，bot 自己也會放。
/// 只用原木和石頭蓋的房子認不出來
pub fn made(s: BlockState) -> bool {
    static MADE: LazyLock<Vec<bool>> = LazyLock::new(|| (0..=BlockState::MAX_ID).map(|id| BlockState::try_from(id).is_ok_and(|s| {
        let k = BlockKind::from(s);
        let k = k.to_str().trim_start_matches("minecraft:");
        !k.contains("moss") && (["planks", "glass", "brick", "door", "fence", "stairs", "slab", "wool", "carpet", "chest", "torch", "lantern", "sign", "banner",
            "concrete", "glazed", "polished", "stripped", "shelf", "rail", "candle", "shulker_box", "chiseled"].iter().any(|w| k.contains(w))
            || k.ends_with("_bed") || k.ends_with("_wall") || ["barrel", "hopper", "farmland", "hay_block", "ladder", "scaffolding", "anvil", "campfire", "composter",
            "wheat", "carrots", "potatoes", "beetroots", "smooth_stone", "beacon", "enchanting_table", "smoker", "blast_furnace", "bell", "flower_pot", "iron_block", "gold_block", "diamond_block"].contains(&k))
    })).collect());
    MADE[s.id() as usize]
}
/// 遠處的礦要露在外面才看得到，埋著的看起來就是石頭
fn exposed(b: Option<Block>, p: BlockPos, at: impl Fn(BlockPos) -> Option<BlockState>) -> Option<Block> {
    let ore = matches!(b, Some(Block::Coal | Block::Iron | Block::Diamond));
    let open = || [p.up(1), p.down(1), p.north(1), p.south(1), p.east(1), p.west(1)].into_iter().any(|n| at(n).is_some_and(space));
    if ore && !open() { Some(Block::Stone) } else { b }
}
/// 扣掉自己插的火把
pub fn theirs(mut built: Vec<BlockPos>, fence: &Fence) -> Vec<BlockPos> {
    built.retain(|p| !fence.lit.contains(p));
    built
}
/// 前後左右 eyes 格內的東西，5 格內有哪些人蓋的方塊
pub fn buildings(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos, eyes: i32, farms: &[Farm]) -> Vec<BlockPos> {
    let r = eyes + 1 + HOME;
    (-r..=r).flat_map(|x| (-3 - HOME..=6 + HOME).flat_map(move |y| (-r..=r).map(move |z| me + BlockPos::new(x, y, z)))).filter(|&p| at(p).is_some_and(made) && !farms.iter().any(|f| f.has(p))).collect()
}
/// 自己田裡腳的高度那層，AI 會看成過不去。人已經在田裡的話，走道要留給它走出來
fn crop(p: BlockPos, me: BlockPos, farms: &[Farm]) -> bool {
    { let within = farms.iter().any(|f| f.big() && f.has(me)); farms.iter().any(|f| p.y == f.spot.y && f.has(p) && !(within && f.big()) && (!f.has(me) || f.grows(p))) }
}
pub fn close(p: BlockPos, built: &[BlockPos]) -> bool { built.iter().any(|b| (b.x - p.x).abs().max((b.y - p.y).abs()).max((b.z - p.z).abs()) <= HOME) }
/// 別人家旁邊的方塊當成牆：站得上去，但不要挖
fn guarded(b: Option<Block>, p: BlockPos, built: &[BlockPos]) -> Option<Block> {
    b.map(|b| if b != Block::Water && close(p, built) { Block::Wall } else { b })
}

/// 在地底的話，這根柱子的地面在哪個高度。上面只有樹或蓋著薄薄一層不算
pub fn buried(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos) -> Option<i32> {
    let earth = |y: &i32| at(BlockPos::new(me.x, *y, me.z)).and_then(solid).is_some_and(|b| matches!(b, Block::Dirt | Block::Stone | Block::Coal | Block::Iron | Block::Diamond));
    let top = (me.y + 2..320).rev().find(earth)? + 1;
    (top - me.y > 5).then_some(top)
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

/// 遊戲不算在「怪物」這一類、但會打人的也要看：史萊姆、夜魅、地獄的惡魂和豬布獸，還有伺服器拿鐵巨人的身體做的頭目
type Hostile = Or<(With<AbstractMonster>, With<Slime>, With<MagmaCube>, With<Phantom>, With<Ghast>, With<Hoglin>, With<Shulker>, With<IronGolem>)>;
/// 附近的怪物，近的排前面，和算哪一種
pub fn foes(bot: &Client) -> azalea::Result<Vec<(EntityRef, Kind)>> {
    let mut all = vec![];
    for e in near::<Hostile>(bot)? {
        let Ok(k) = e.kind() else { continue };
        let gilt = k == EntityKind::Piglin && crate::act::gilded(bot)?;
        if let Some(kind) = sort(k, named(&e), angry(&e), gilt) { all.push((e, kind)); }
    }
    Ok(all)
}
/// 有取名字。伺服器的精英怪都有
pub fn named(e: &EntityRef) -> bool { e.get_component::<CustomName>().is_some_and(|n| n.0.is_some()) }
/// 正在追著打人，伺服器會標出來
pub fn angry(e: &EntityRef) -> bool { e.get_component::<Aggressive>().is_some_and(|a| a.0) }
/// 終界使者、殭屍豬布林、豬布林和鐵巨人不惹就不打人，不算；有名字的是伺服器的精英怪，要算。
/// 終界使者和殭屍豬布林在生氣就算。人沒穿金的（gilt），豬布林看到就打，牠們多半拿十字弓，貼著打比較好
fn sort(k: EntityKind, named: bool, angry: bool, gilt: bool) -> Option<Kind> {
    use EntityKind::*;
    Some(match k {
        EntityKind::Creeper => Kind::Creeper,
        Skeleton | Stray | Bogged | Parched | Pillager | Witch | Ghast | Shulker => Kind::Archer,
        Piglin if !named && !gilt => Kind::Archer,
        Piglin | IronGolem if !named => return None,
        Enderman | ZombifiedPiglin if !named && !angry => return None,
        _ => Kind::Melee,
    })
}
/// 夠強的時候（見 act::bold），看不到又不在身邊的普通怪物就不管。far 是多遠。
/// 真的發生過：為了躲兩隻看不到的怪物，挖洞、傳送回家、出門再挖洞，20 分鐘都在做這個
fn minds(bold: bool, far: f64, sees: impl FnOnce() -> bool) -> bool { !bold || far <= NEAR || sees() }
/// 這麼近的話，看不到也要管
const NEAR: f64 = 5.;

/// 站在 foe 的怪物要不要管：在露天的地方（樹葉不算遮住，不然從洞裡看不到樹下的），或中間沒有方塊擋住。
/// 迷你世界的怪物都在地面上；關在洞穴裡的打不到人，算進去的話白天也會一直躲。高低差 8 格以上的也不管
pub fn threat(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos, foe: BlockPos) -> bool {
    let clear = |p: BlockPos| at(p).is_none_or(space);
    let (a, d) = (me.up(1), foe - me);
    if d.y.abs() > SIGHT / 2 { return false; }
    let n = d.x.abs().max(d.y.abs()).max(d.z.abs());
    let part = |d: i32, i: i32| (d as f32 * i as f32 / n as f32).round() as i32;
    (2..=SIGHT).all(|y| clear(foe.up(y)) || at(foe.up(y)).is_some_and(|s| VANILLA_TAGS[tag::LEAVES].contains(&s.into()))) || (1..n).all(|i| clear(a + BlockPos::new(part(d.x, i), part(d.y, i), part(d.z, i))))
}

/// 水當成空的。看精英怪過不過得來的時候用：牠們會從水裡上來，水擋不住
pub fn dry(s: BlockState) -> BlockState { if s.is_collision_shape_empty() && FluidState::from(s).kind == FluidKind::Water { BlockState::AIR } else { s } }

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

/// 木鎬、石鎬、鐵鎬各還能用幾次
fn left(bot: &Client) -> azalea::Result<[u32; 3]> {
    let menu = bot.menu()?;
    let mut n = [0; 3];
    for i in &menu.slots()[menu.player_slots_range()] {
        if let Some(k @ WOOD_PICK..=IRON_PICK) = item(i.kind()) { n[k - WOOD_PICK] += uses(i); }
    }
    Ok(n)
}
/// 身上這種工具裡最好的那個還能用幾次，沒有就是 0
pub fn lasts(bot: &Client, k: ItemKind) -> azalea::Result<u32> { let menu = bot.menu()?; Ok(menu.slots()[menu.player_slots_range()].iter().filter(|i| i.kind() == k).map(uses).max().unwrap_or(0)) }
/// 身上這幾種工具全部加起來還能用幾次
pub fn total(bot: &Client, kinds: &[ItemKind]) -> azalea::Result<u32> { let menu = bot.menu()?; Ok(sum(&menu.slots()[menu.player_slots_range()], kinds)) }
fn sum(all: &[ItemStack], kinds: &[ItemKind]) -> u32 { all.iter().filter(|i| kinds.contains(&i.kind())).map(uses).sum() }
/// 一個工具還能用幾次
pub fn uses(i: &ItemStack) -> u32 {
    let most = i.get_component::<MaxDamage>().map_or(0, |d| d.amount);
    (most - i.get_component::<Damage>().map_or(0, |d| d.amount)).max(0) as u32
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
    // 傳送門走進去就到別的世界了，要去的時候才自己走進去
    use BlockKind::{Cobweb, EndPortal, MagmaBlock, NetherPortal, PowderSnow, WitherRose};
    FluidState::from(s).kind != FluidKind::Empty
        || [tag::PATHFINDING_DAMAGING, tag::FIRE, tag::CAMPFIRES].iter().any(|t| tagged(s, t))
        || matches!(BlockKind::from(s), Cobweb | MagmaBlock | PowderSnow | WitherRose | NetherPortal | EndPortal)
}
/// 身體可以穿過去
fn space(s: BlockState) -> bool { s.is_collision_shape_empty() && !harmful(s) }
/// 可以站在上面。柵欄和牆高 1.5 格，跳不上去；梯子只有靠牆的一小條，站上去會滑下來
fn stand(s: BlockState) -> bool {
    BlockKind::from(s) != BlockKind::Ladder && !s.is_collision_shape_empty() && !harmful(s) && s.base_collision_shape().bounds().max.y <= 1.0
}

/// 真的方塊算迷你世界的哪一種，身體可以穿過去就是 None。找路一次要問幾百萬遍，所以先全部算好
pub fn solid(s: BlockState) -> Option<Block> {
    static ALL: LazyLock<Vec<Option<Block>>> = LazyLock::new(|| (0..=BlockState::MAX_ID).map(|id| BlockState::try_from(id).ok().and_then(known)).collect());
    ALL[s.id() as usize]
}
fn known(s: BlockState) -> Option<Block> {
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
        // 真的發生過：金礦和青金石當成拆不得的牆，自己挖的隧道旁邊看得到也不挖，所以從來沒有金子，也沒東西附魔
        GoldOre | DeepslateGoldOre | LapisOre | DeepslateLapisOre | RedstoneOre | DeepslateRedstoneOre | CopperOre | DeepslateCopperOre | EmeraldOre | DeepslateEmeraldOre => Block::Dirt,
        Netherrack | Basalt | SmoothBasalt | Blackstone | AncientDebris | NetherQuartzOre => Block::Dirt, // 地獄的金礦不挖，豬布林會生氣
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
        ItemKind::Dirt | ItemKind::CoarseDirt => DIRT,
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

    /// 四把石鎬加起來夠挖一趟，不是只算最好的一把
    #[test]
    fn adds_up_all_the_picks() {
        let one = |k: ItemKind, worn: i32| ItemStack::from(k).with_component(Damage { amount: worn });
        let bag = [one(ItemKind::StonePickaxe, 0), one(ItemKind::StonePickaxe, 20), one(ItemKind::StonePickaxe, 0), one(ItemKind::StonePickaxe, 0), one(ItemKind::DiamondPickaxe, 0), ItemStack::Empty];
        assert_eq!(sum(&bag, &[ItemKind::StonePickaxe, ItemKind::IronPickaxe]), 131 * 4 - 20);
    }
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

    /// 新的鎬能用幾次要跟迷你世界寫的一樣，磨損要扣掉
    #[test]
    fn tools_wear_out() {
        for (k, kind) in [ItemKind::WoodenPickaxe, ItemKind::StonePickaxe, ItemKind::IronPickaxe].into_iter().enumerate() {
            assert_eq!(uses(&kind.into()), USES[k], "{kind:?}");
            assert_eq!(uses(&ItemStack::from(kind).with_component(Damage { amount: 9 })), USES[k] - 9, "{kind:?}");
        }
    }

    /// 地面上的和看得到的怪物要管，關在洞穴裡的不用
    #[test]
    fn ignores_monsters_in_caves() {
        use BlockKind::*;
        let on = |put: Vec<_>, me, foe| { let at = world(put); threat(|p| Some(at(p)), me, foe) };
        let (me, down) = (BlockPos::new(0, 0, 0), BlockPos::new(0, -3, 0));
        let cave = |x: i32| (x..=6).flat_map(|x| [(x, -5, 0, Air), (x, -4, 0, Air)]).collect::<Vec<_>>();
        assert!(on(vec![], me, BlockPos::new(9, 0, 4)), "平地上");
        assert!(on(vec![], down, BlockPos::new(2, 0, 0)), "躲在地下，牠在上面");
        assert!(on(vec![(5, 0, 0, Stone), (5, 1, 0, Stone)], me, BlockPos::new(9, 0, 0)), "牆後面，但在露天");
        assert!(on(vec![(9, 4, 0, OakLeaves)], me, BlockPos::new(9, 0, 0)), "樹下，看得到");
        assert!(on(vec![(2, 3, 0, OakLeaves)], down, BlockPos::new(2, 0, 0)), "躲在地下，牠在上面的樹下");
        assert!(!on(cave(3), me, BlockPos::new(5, -5, 0)), "腳下的洞穴");
        assert!(on(cave(0), BlockPos::new(0, -5, 0), BlockPos::new(5, -5, 0)), "跟牠在同一個洞穴");
        assert!(!on(vec![], BlockPos::new(0, -12, 0), BlockPos::new(2, 0, 0)), "在很深的地底，牠在地面上走");
    }

    /// 躲在深水裡的精英怪也過得來。真的發生過：統領在 3 格深的水裡，沒算到，游過去兩下掉了 25 滴血
    #[test]
    fn water_does_not_stop_an_elite() {
        use BlockKind::*;
        let river: Vec<_> = (3..=15).flat_map(|x| (-4..0).flat_map(move |y| (-2..=2).map(move |z| (x, y, z, Water)))).collect();
        let (me, foe) = (BlockPos::new(0, 0, 0), BlockPos::new(11, -4, 0));
        let at = world(river.clone());
        assert!(!threat(|p| Some(at(p)), me, foe), "普通的怪物照舊，水當成擋住");
        assert!(threat(|p| Some(dry(at(p))), me, foe));
        // 河底下的洞穴，中間隔著土，還是過不來
        let at = world(river.into_iter().chain([(11, -7, 0, Air), (11, -6, 0, Air)]).collect());
        assert!(!threat(|p| Some(dry(at(p))), me, BlockPos::new(11, -7, 0)));
        // 泡水的半磚、岩漿不是空的
        assert_eq!(dry(Lava.into()), Lava.into());
        assert_eq!(dry(Stone.into()), Stone.into());
    }

    /// 開場在地底要知道地面多高；站在地上、樹下都不算地底
    #[test]
    fn knows_when_it_starts_underground() {
        use BlockKind::*;
        let up = |put: Vec<_>, y| { let at = world(put); buried(|p| Some(at(p)), BlockPos::new(0, y, 0)) };
        assert_eq!(up(vec![(0, -20, 0, Air), (0, -19, 0, Air)], -20), Some(0));
        assert_eq!(up(vec![], 0), None);
        assert_eq!(up((8..14).map(|y| (0, y, 0, OakLog)).chain([(0, 14, 0, OakLeaves)]).collect(), 0), None);
    }

    /// 遠處埋著的礦看不到，露在外面的才看得到
    #[test]
    fn no_x_ray() {
        use BlockKind::*;
        for (air, want) in [(vec![], Block::Stone), (vec![(9, 1, 0, Air)], Block::Iron)] {
            // 東邊一整塊石頭，裡面有一塊鐵礦
            let put: Vec<_> = (6..=14).flat_map(|x| (0..=6).flat_map(move |y| (-3..=3).map(move |z| (x, y, z, Stone)))).chain([(9, 0, 0, IronOre)]).chain(air).collect();
            let at = world(put);
            let p = BlockPos::new(9, 0, 0);
            assert_eq!(exposed(cell_at(|p| Some(at(p)), p), p, |p| Some(at(p))), Some(want));
        }
    }

    /// 別人家旁邊的牆、樹和地板都不挖；自己放的東西和天然的不算別人家
    #[test]
    fn leaves_houses_alone() {
        use BlockKind::*;
        for k in [OakPlanks, Glass, OakDoor, Chest, RedBed, WallTorch, StoneBricks, CobblestoneWall, Farmland, OakFence] { assert!(made(k.into()), "{k:?}"); }
        for k in [Air, Stone, Dirt, GrassBlock, OakLog, OakLeaves, Cobblestone, CraftingTable, Furnace, Bedrock, Water, MossCarpet, PlayerHead, IronOre, SmoothBasalt, Sandstone] { assert!(!made(k.into()), "{k:?}"); }
        // 東邊是原木牆，再過去幾格有一扇門
        for (door, want) in [(6, Block::Water), (7, Block::Tree)] {
            let at = world(vec![(1, 0, 0, OakLog), (1, 1, 0, OakLog), (door, 0, 0, OakDoor)]);
            let built = buildings(|p| Some(at(p)), BlockPos::new(0, 0, 0), RADIUS, &[]);
            let mut w = World::blank();
            w.look(|x, y, z| { let p = BlockPos::new(x, z, y); guarded(cell_at(|p| Some(at(p)), p), p, &built) });
            assert_eq!((w.at(w.x + 1, w.y), w.at(w.x, w.y + 1)), (want, Block::Grass), "門在 {door} 格外");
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
        for k in [Water, Lava, NetherPortal, Fire, SoulFire, Campfire, Cactus, SweetBerryBush, Cobweb, PowderSnow, WitherRose, Kelp] {
            assert_eq!(one(&[(0, k)]), Block::Water, "{k:?} 在腳邊");
        }
    }

    /// 伺服器拿鐵巨人、終界使者的身體做頭目，要認得出來；沒名字的不惹就不打人
    #[test]
    fn knows_who_fights() {
        use EntityKind::*;
        for k in [IronGolem, Enderman, ZombifiedPiglin, Piglin] { assert!(sort(k, false, false, true).is_none() && sort(k, true, false, true) == Some(Kind::Melee), "{k:?}"); }
        // 被惹到的要還手；村莊的鐵巨人在追殭屍，不算
        for k in [Enderman, ZombifiedPiglin] { assert_eq!(sort(k, false, true, true), Some(Kind::Melee), "{k:?}"); }
        assert!(sort(IronGolem, false, true, true).is_none() && sort(Piglin, false, true, true).is_none() && sort(Piglin, false, false, false) == Some(Kind::Archer));
        for (k, want) in [(EntityKind::Creeper, Kind::Creeper), (Pillager, Kind::Archer), (Ghast, Kind::Archer), (Zombie, Kind::Melee), (Slime, Kind::Melee), (Vindicator, Kind::Melee)] { assert_eq!(sort(k, false, false, true), Some(want), "{k:?}"); }
    }
    /// 夠強的時候只管看得到的和很近的；不夠強就全部都管
    #[test]
    fn ignores_far_hidden_ones_when_strong() {
        assert!(!minds(true, 12., || false), "以前為了這種一直挖洞、回家");
        assert!(minds(true, 12., || true) && minds(true, 3., || false) && minds(false, 12., || false));
    }

    /// 遊戲裡每一種方塊的每一種狀態都轉一次：不能當掉，木頭一定是樹，水和岩漿一定過不去
    #[test]
    fn every_block_in_the_game() {
        let grass = BlockState::from(BlockKind::GrassBlock);
        let logs = crate::act::tests::share(BlockState::MAX_ID as usize + 1, |i| {
            let s = BlockState::try_from(i as u32).unwrap();
            let foot = cell(|y| match y { 0 => s, 1.. => BlockState::AIR, _ => grass });
            let floor = cell(|y| match y { 0.. => BlockState::AIR, _ => s });
            let name = BlockKind::from(s).to_str();
            let log = name.ends_with("_log") || name.ends_with("_wood");
            if log { assert_eq!(foot, Block::Tree, "{s:?}"); }
            if FluidState::from(s).kind != FluidKind::Empty { assert_eq!((foot, floor), (Block::Water, Block::Water), "{s:?}"); }
            log
        });
        let (all, logs) = (logs.len(), logs.iter().filter(|l| **l).count());
        assert!(all > 20000 && logs >= 100, "{all} 種狀態，{logs} 種木頭");
    }

    /// 一邊一直找生物、一邊一直寫入，不能卡死。用 Azalea 的 nearest_entities 查一兩百次就會卡住
    #[test]
    fn finding_mobs_never_locks_up() {
        use std::{sync::{Arc, atomic::{AtomicBool, AtomicU32, Ordering::Relaxed}}, time::{Duration, Instant}};
        let mut ecs = azalea::ecs::world::World::new();
        let mut spawn = |x| ecs.spawn((WorldName(azalea::Identifier::new("a")), Position::new(Vec3::new(x, 0., 0.)), azalea::entity::Jumping(false))).id();
        let me = spawn(0.);
        for i in [5, 3, 9] { spawn(i as f64); }
        let bot = Client::new(me, Arc::new(ecs.into()));
        let xs: Vec<f64> = near::<()>(&bot).unwrap().iter().map(|e| e.position().unwrap().x).collect();
        assert_eq!(xs, [0., 3., 5., 9.]);

        const ALL: u32 = 50_000;
        let (stop, count) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU32::new(0)));
        let (b, s, c) = (bot.clone(), stop.clone(), count.clone());
        std::thread::spawn(move || while !s.load(Relaxed) { b.set_jumping(true); });
        std::thread::spawn(move || for _ in 0..ALL { near::<()>(&bot).unwrap(); c.fetch_add(1, Relaxed); });
        // 卡死是完全不動，所以看有沒有進展，不看一共多久。電腦忙的時候全部做完要三十幾秒
        let (mut last, mut since) = (0, Instant::now());
        while last < ALL {
            std::thread::sleep(Duration::from_millis(50));
            let n = count.load(Relaxed);
            if n > last { (last, since) = (n, Instant::now()); }
            assert!(since.elapsed() < Duration::from_secs(10), "做到第 {n} 次就卡死了");
        }
        stop.store(true, Relaxed);
    }

    /// 範圍外面和剛試過不行的格子要看成過不去；頭頂有東西就跳不上去
    #[test]
    fn fence_and_roof() {
        let mut f = Fence::default();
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
            (WoodenPickaxe, Some(WOOD_PICK)), (StonePickaxe, Some(STONE_PICK)), (IronPickaxe, Some(IRON_PICK)), (Dirt, Some(DIRT)), (Air, None)] {
            assert_eq!(item(k), want, "{k:?}");
        }
    }
}
