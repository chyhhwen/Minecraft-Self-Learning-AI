//! 去地獄拿烈焰棒：在地獄岩裡挖路找要塞，看到怪物就圍起來躲，遇到烈焰人先蓋好掩體再打，拿到就傳送回家。
//! 找終界珍珠、逛有終界傳送門的要塞也是同一套，差在要找什麼（Goal）。
//! 什麼時候去見 will.rs，也可以用 menu rods、pearls、end 叫。要塞只算親眼看得到的，伺服器先送來、被牆擋住的不看
use crate::{act::{self, Try}, hell, magic, mood, potion::{self, Plight}, see, trek::{self, Rules}};
use azalea::block::BlockState;
use azalea::core::position::{ChunkBlockPos, ChunkPos};
use azalea::ecs::query::{With, Without};
use azalea::entity::{LocalEntity, metadata::{Item, ItemItem}};
use azalea::physics::collision::BlockWithShape;
use azalea::prelude::*;
use azalea::registry::builtin::{BlockKind, EntityKind, ItemKind};
use azalea::world::ChunkStorage;
use azalea::{BlockPos, EntityRef, Vec3, WalkDirection};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// 去找什麼：地獄要塞的烈焰棒、扭曲森林的終界珍珠、要塞裡的終界傳送門
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Goal { Rods, Pearls, Gate, Debris, Loot }
impl Goal {
    /// 看過哪些區塊、那個地方在哪裡，下一趟接著找
    fn file(self) -> &'static str { match self { Goal::Rods => concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/fort.txt"), Goal::Pearls => concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/warped.txt"), Goal::Gate => concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/hold.txt"), Goal::Debris => concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/debris.txt"), Goal::Loot => concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/ruins.txt") } }
    /// 要拿的東西，和拿到幾個就回家。12 個終界之眼要 6 根烈焰棒和 12 顆珍珠，找路時還會丟壞幾個
    pub fn prize(self) -> Option<(ItemKind, i32)> { match self { Goal::Rods => Some((ItemKind::BlazeRod, 6)), Goal::Pearls => Some((ItemKind::EnderPearl, 16)), Goal::Gate => None, Goal::Debris => Some((ItemKind::AncientDebris, 20)), Goal::Loot => Some((ItemKind::NetheriteUpgradeSmithingTemplate, 1)) } }
    pub fn name(self) -> &'static str { match self { Goal::Rods => "烈焰棒", Goal::Pearls => "終界珍珠", Goal::Gate => "終界傳送門", Goal::Debris => "遠古遺骸", Goal::Loot => "升級模板" } }
    /// 看得到 BRICKS 塊這種方塊才算找到那個地方
    fn sign(self, k: BlockKind) -> bool {
        use BlockKind::*;
        match self { Goal::Rods => k == NetherBricks, Goal::Pearls => k == WarpedNylium, Goal::Gate => matches!(k, StoneBricks | MossyStoneBricks | CrackedStoneBricks | InfestedStoneBricks | InfestedMossyStoneBricks | InfestedCrackedStoneBricks), Goal::Debris => false, Goal::Loot => ruined(k) }
    }
    fn place(self) -> &'static str { match self { Goal::Rods | Goal::Gate => "要塞", Goal::Pearls => "扭曲森林", Goal::Debris => "地底", Goal::Loot => "堡壘遺跡" } }
    /// 在哪個高度裡找、走路最低到哪裡
    fn deep(self) -> std::ops::Range<i32> { if self == Goal::Gate { -60..64 } else { 20..120 } }
    /// 走路時挖得動的
    fn soft(self) -> fn(BlockState) -> bool { match self { Goal::Gate => trek::brick, Goal::Loot => rubble, _ => trek::soft } }
    pub fn low(self) -> i32 { if self == Goal::Gate { -58 } else { 6 } }
}
/// 橋和圍牆要用，剩這麼少就回家
const BLOCKS: usize = 40;
/// 出事了，馬上回家
const HOME: &str = "太危險，先回家";
/// 看到怪物，停下來躲
pub const SPOTTED: &str = "看到怪物";
/// 看得到幾塊地獄磚才算是要塞
const BRICKS: usize = 8;
/// 看多遠的東西，單位是格
const SIGHT: i32 = 80;

/// 堡壘遺跡才有的方塊
fn ruined(k: BlockKind) -> bool { k.to_str().contains("polished_blackstone") || matches!(k, BlockKind::GoldBlock | BlockKind::GildedBlackstone) }
/// 在堡壘遺跡裡挖隧道可以挖的。金磚、鑲金的黑石和箱子不挖，豬布林會生氣
fn rubble(s: BlockState) -> bool { let k = BlockKind::from(s).to_str(); trek::soft(s) || k.contains("polished_blackstone") && !["button", "pressure_plate"].iter().any(|e| k.ends_with(e)) || k.contains("blackstone_") && !k.contains("gilded") }
/// 是堡壘遺跡自己的箱子：旁邊有很多它的磚，又沒有玩家蓋的東西。別人的箱子不開
fn natural(at: impl Fn(BlockPos) -> Option<BlockState>, c: BlockPos) -> bool {
    let all: Vec<BlockKind> = (-6..=6).flat_map(|x| (-6..=6).flat_map(move |y| (-6..=6).map(move |z| c + BlockPos::new(x, y, z)))).filter_map(|p| at(p)).filter(|s| see::made(*s) || matches!(BlockKind::from(*s), BlockKind::CraftingTable | BlockKind::Furnace | BlockKind::GildedBlackstone)).map(BlockKind::from).collect();
    let own = |k: BlockKind| ["blackstone", "nether_brick", "lantern", "chest", "gold_block"].iter().any(|w| k.to_str().contains(w)) && !["ender_chest", "trapped_chest"].iter().any(|w| k.to_str().contains(w));
    all.iter().filter(|k| ruined(**k)).count() >= BRICKS && all.iter().all(|&k| own(k))
}
/// 開這個箱子可以站哪裡：旁邊低一格，頭跟箱子一樣高。四面都圍起來以後只碰得到箱子，豬布林看不到人，開了也不會生氣
fn burrow(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, c: BlockPos) -> Vec<BlockPos> {
    let open = |p: BlockPos| trek::free(at, p) || at(p).is_some_and(rubble);
    if at(c.up(1)).is_none_or(|s| s.is_collision_shape_full()) { return vec![]; } // 上面壓著東西的箱子打不開
    [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|d| after(c, d).down(1)).into_iter().filter(|&m| trek::firm(at, m.down(1)) && open(m) && open(m.up(1)) && (-1..=3).all(|y| [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)].iter().all(|&d| at(after(m, d).up(y)).is_some_and(|s| !trek::lava(s))))).collect()
}
/// 站在 m 開 c 的箱子，箱子左右兩格
fn beside(m: BlockPos, c: BlockPos) -> [BlockPos; 2] { let d = (c.x - m.x, c.z - m.z); [after(c, (d.1, d.0)), after(c, (-d.1, -d.0))] }
/// 從 a 看不看得到 b，中間隔著 c 的箱子。箱子四邊各少 1/16 格，高 14/16 格
fn peeps(at: impl Fn(BlockPos) -> Option<BlockState>, a: Vec3, b: Vec3, c: BlockPos) -> bool {
    let d = b - a;
    // 一格一格算，才不會從牆角跳過去：線在哪些地方跨過格線
    let mut cuts = vec![0., 1.];
    for (p, v) in [(a.x, d.x), (a.y, d.y), (a.z, d.z)] { if v != 0. { for k in p.min(p + v).ceil() as i32..=p.max(p + v).floor() as i32 { cuts.push((k as f64 - p) / v); } } }
    cuts.sort_by(f64::total_cmp);
    // 穿過箱子那個小一點的方塊
    let (mut into, mut out) = (0f64, 1f64);
    for (p, v, low, high) in [(a.x, d.x, c.x as f64 + 0.0625, c.x as f64 + 0.9375), (a.y, d.y, c.y as f64, c.y as f64 + 0.875), (a.z, d.z, c.z as f64 + 0.0625, c.z as f64 + 0.9375)] {
        if v == 0. { if p < low || p > high { out = -1.; } continue; }
        let (s, t) = ((low - p) / v, (high - p) / v);
        (into, out) = (into.max(s.min(t)), out.min(s.max(t)));
    }
    into > out && cuts.windows(2).filter(|w| w[1] - w[0] > 1e-9).all(|w| { let q = BlockPos::from(a + d * ((w[0] + w[1]) / 2.)); q == c || at(q).is_some_and(|s| s.is_collision_shape_empty()) })
}
/// 箱子裡值得帶走的，要的那個排第一
pub fn worthy(k: ItemKind) -> Option<usize> { let s = k.to_str(); ["netherite", "ancient_debris", "diamond", "golden_apple", "gold_ingot", "gold_block", "golden_carrot", "iron_ingot"].iter().position(|w| s.contains(w)) }

fn after(p: BlockPos, d: (i32, i32)) -> BlockPos { p + BlockPos::new(d.0, 0, d.1) }
fn apart(a: BlockPos, b: BlockPos) -> i32 { (a.x - b.x).abs().max((a.z - b.z).abs()) }
fn here(bot: &Client) -> azalea::Result<BlockPos> { Ok(see::block_at(bot.position()?)) }
/// 現在的方塊。只是記下指到哪裡，不會一直佔著鎖
fn chunks(bot: &Client) -> azalea::Result<ChunkStorage> { Ok(bot.world()?.read().chunks.clone()) }
fn most() -> f32 { *crate::MOST.lock().unwrap() }

/// 找到過地獄要塞嗎
pub fn found() -> bool { Notes::load(Goal::Rods).fort.is_some() }

/// 找這個看過幾個區塊了
pub fn looked(goal: Goal) -> usize { Notes::load(goal).seen.len() }
/// 記得的事：看過的區塊、要塞上看過的落腳處、走過的地方
#[derive(Default)]
struct Notes { /** 開過的箱子 */ opened: Vec<BlockPos>, /** 不用再找的那幾塊：放的是別的東西，或已經找完了 */ ruins: HashSet<(i32, i32)>, seen: HashSet<(i32, i32)>, fort: Option<BlockPos>, tops: Vec<BlockPos>, been: Vec<BlockPos> }
/// 找要塞時看過哪些區塊，和找到的要塞在哪裡，給重播頁看
pub fn known() -> (Vec<(i32, i32)>, Option<[i32; 3]>) { let n = Notes::load(Goal::Rods); let mut all: Vec<_> = n.seen.into_iter().collect(); all.sort(); (all, n.fort.map(|f| [f.x, f.y, f.z])) }
fn zone(p: BlockPos) -> (i32, i32) { ((p.x >> 4).div_euclid(27), (p.z >> 4).div_euclid(27)) }
/// 找這個的路上看到另一個，也記給它，下次直接去
fn share(goal: Goal, p: BlockPos) { let mut n = Notes::load(goal); if n.fort.is_none() && !n.ruins.contains(&zone(p)) { println!("        順便看到{}，記下來", goal.place()); n.fort = Some(p); n.save(goal); } }
impl Notes {
    fn load(goal: Goal) -> Self {
        let mut n = Notes::default();
        if crate::trial::on() { return n; } // 真伺服器的位置，在測試伺服器沒有用
        for l in std::fs::read_to_string(goal.file()).unwrap_or_default().lines() {
            let w: Vec<&str> = l.split_whitespace().collect();
            let v: Vec<i32> = w.iter().skip(1).filter_map(|v| v.parse().ok()).collect();
            match (w.first(), &v[..]) { (Some(&"fort"), &[x, y, z]) => n.fort = Some(BlockPos::new(x, y, z)), (Some(&"seen"), &[x, z]) => { n.seen.insert((x, z)); } (Some(&"ruin"), &[x, z]) => { n.ruins.insert((x, z)); } (Some(&"open"), &[x, y, z]) => n.opened.push(BlockPos::new(x, y, z)), _ => {} }
        }
        n
    }
    fn save(&self, goal: Goal) {
        let mut all: Vec<_> = self.seen.iter().collect();
        all.sort();
        let fort = self.fort.map_or(String::new(), |f| format!("fort {} {} {}\n", f.x, f.y, f.z));
        if let Err(e) = crate::trial::save(goal.file(), fort + &self.opened.iter().map(|p| format!("open {} {} {}\n", p.x, p.y, p.z)).collect::<String>() + &self.ruins.iter().map(|(x, z)| format!("ruin {x} {z}\n")).chain(all.iter().map(|(x, z)| format!("seen {x} {z}\n"))).collect::<String>()) { println!("        記不下來：{e}"); }
    }
    /// 這裡有堡壘遺跡，同一塊就不會有要塞
    fn ruin(&mut self, p: BlockPos) { self.ruins.insert(zone(p)); }
    /// 附近 wide 個區塊算看過了
    fn mark(&mut self, me: BlockPos, wide: i32) { for a in -wide..=wide { for b in -wide..=wide { self.seen.insert(((me.x >> 4) + a, (me.z >> 4) + b)); } } }
    /// 原版每 27×27 個區塊放一個東西，要塞四成、堡壘遺跡六成，只會在每塊的前 23 個。這是遊戲的規則，不是偷看地圖。
    /// 看過堡壘遺跡的那塊就不會有要塞。這個區塊沒看過的話，值得去看幾分
    fn worth(&self, (x, z): (i32, i32), grid: bool) -> f64 {
        if self.seen.contains(&(x, z)) { return 0.; }
        if !grid { return 1.; }
        let zone = (x.div_euclid(27), z.div_euclid(27));
        if self.ruins.contains(&zone) { 0.05 } else if x.rem_euclid(27) < 23 && z.rem_euclid(27) < 23 { 1. } else { 0.3 }
    }
    /// 往 16 個方向各看 512 格，哪邊沒看過的最值得去；遠的打折，原本的方向多算一點，走不通的方向不要。
    /// 以前只看 96 格，每趟都從傳送門出發，門旁邊看完以後每個方向都一樣，就不知道該往哪裡
    fn way(&self, me: BlockPos, old: f64, shut: &[(BlockPos, f64)], grid: bool) -> Option<f64> {
        let turn = |a: f64, b: f64| ((a - b + 540.).rem_euclid(360.) - 180.).abs();
        (0..16).map(|k| (old + k as f64 * 22.5) % 360.).filter(|&w| !shut.iter().any(|&(p, s)| apart(p, me) < 24 && turn(w, s) < 20.)).map(|w| {
            let (mut new, mut sum) = (HashSet::new(), 0.);
            for n in 1..=32 {
                let p = leg(me, w, n as f64 * 16.);
                for a in -3..=3 { for b in -3..=3 { let k = ((p.x >> 4) + a, (p.z >> 4) + b); if new.insert(k) { sum += self.worth(k, grid) * 0.95f64.powi(n); } } }
            }
            (sum * if w == old { 1.1 } else { 1. } + 0.01, w)
        }).max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.total_cmp(&a.1))).map(|a| a.1)
    }
    /// 要塞上看過、還沒走過的落腳處，最近的那個
    fn next(&self, me: BlockPos) -> Option<BlockPos> { self.tops.iter().copied().filter(|&t| !self.been.iter().any(|b| b.distance_squared_to(t) < 64)).min_by_key(|t| t.distance_squared_to(me)) }
    fn add(&mut self, tops: &[BlockPos]) { for &t in tops { if !self.tops.iter().any(|o| o.distance_squared_to(t) < 16) { self.tops.push(t); } } }
}
fn leg(me: BlockPos, way: f64, far: f64) -> BlockPos { me + BlockPos::new((way.to_radians().cos() * far).round() as i32, 0, (way.to_radians().sin() * far).round() as i32) }

/// 從 eye 親眼看得到的這種方塊：有一面朝著空的地方，中間又沒東西擋住
pub fn spy(chunks: &ChunkStorage, eye: Vec3, deep: std::ops::Range<i32>, what: impl Fn(BlockKind) -> bool) -> Vec<BlockPos> {
    let at = |p| chunks.get_block_state(p);
    let me = see::block_at(eye);
    let mut all = vec![];
    for cx in (me.x - SIGHT) >> 4..=(me.x + SIGHT) >> 4 { for cz in (me.z - SIGHT) >> 4..=(me.z + SIGHT) >> 4 {
        let Some(chunk) = chunks.get(&ChunkPos::new(cx, cz)) else { continue };
        let (chunk, low) = (chunk.read(), chunks.min_y());
        for x in 0..16u8 { for z in 0..16u8 { for y in deep.clone() {
            if chunk.get_block_state(&ChunkBlockPos::new(x, y, z), low).is_some_and(|s| what(s.into())) { all.push(BlockPos::new(cx * 16 + x as i32, y, cz * 16 + z as i32)); }
        } } }
    } }
    all.retain(|p| p.distance_squared_to(me) <= SIGHT * SIGHT);
    all.sort_by_key(|p| p.distance_squared_to(me));
    all.truncate(4000);
    all.retain(|&p| [(0, 1, 0), (0, -1, 0), (1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1)].iter().any(|&(x, y, z)| {
        let face = p.center() + Vec3::new(x as f64 * 0.55, y as f64 * 0.55, z as f64 * 0.55);
        at(p + BlockPos::new(x, y, z)).is_some_and(|s| s.is_collision_shape_empty()) && magic::clear(at, eye, face)
    }));
    all
}

/// 四周的生物：是什麼、站在哪、身體中間在哪、看不看得到
struct Mob { who: EntityRef, kind: EntityKind, at: BlockPos, body: Vec3, far: f64, clear: bool }
fn mobs(bot: &Client, reach: f64) -> azalea::Result<Vec<Mob>> {
    let (eye, chunks) = (bot.eye_position()?, chunks(bot)?);
    Ok(see::near::<Without<LocalEntity>>(bot)?.into_iter().filter_map(|who| {
        let (kind, feet, size) = (who.kind().ok()?, who.position().ok()?, who.dimensions().ok()?);
        let body = feet.up(size.height as f64 / 2.);
        let far = body.distance_to(eye);
        (far <= reach).then(|| Mob { kind, at: see::block_at(feet), body, far, clear: magic::clear(|p| chunks.get_block_state(p), eye, body), who })
    }).collect())
}
/// 看得到我們就會來打的，多近要躲。烈焰人另外處理。終界要塞在主世界，普通怪打得贏，只躲苦力怕
fn wary(k: EntityKind, goal: Goal, gilt: bool) -> f64 {
    use EntityKind::*;
    if gilt && k == Piglin { return 0.; } // 穿著金的，牠們不會打人
    if goal == Goal::Gate { return if k == Creeper { 7. } else { 0. }; }
    match k { Ghast => 48., PiglinBrute | Hoglin | Zoglin | Piglin | WitherSkeleton | Skeleton => 14., MagmaCube => 8., _ => 0. }
}
/// 看得到、會打人的普通怪，近的在前
fn visible(bot: &Client, goal: Goal) -> azalea::Result<Vec<Mob>> {
    let gilt = act::gilded(bot)?;
    Ok(mobs(bot, 48.)?.into_iter().filter(|m| m.clear && m.far < if m.kind == EntityKind::ZombifiedPiglin && see::angry(&m.who) { 14. } else { wary(m.kind, goal, gilt) }).collect())
}
/// 一秒大約被打掉幾滴，穿著全套算的。飛在天上的惡魂、很痛的蠻兵不打，是 None
fn bite(k: EntityKind) -> Option<f64> {
    use EntityKind::*;
    match k { Hoglin | Zoglin => Some(2.), Skeleton => Some(1.5), Piglin | ZombifiedPiglin | MagmaCube => Some(4.), WitherSkeleton => Some(6.), _ => None }
}
/// 這些普通怪一起上打不打得贏：一隻一隻打倒，還站著的一直打人，打完要剩一半的血。all 是哪一種、幾滴血，dps 是一秒打多少。
/// 真的發生過：看到一隻就圍起來，圍好還是被打了一下，血 66／69.5 就回家，在地獄只待了 24 秒
fn beats(all: &[(EntityKind, f64)], dps: f64, hp: f64, most: f64) -> bool {
    let (mut secs, mut lost) = (0., 0.);
    for &(k, life) in all {
        let Some(b) = bite(k) else { return false };
        secs += life / (dps * 0.6).max(1.); // 冷卻和走位，大約六成的時間打得到
        lost += b * secs;
    }
    !all.is_empty() && hp - lost >= most * 0.5
}
/// 少了這些算不算裝備沒齊。水桶不算；穿一件金的是故意的，所以那時候少鐵靴子或鐵頭盔也不算
fn geared(lacks: &[(ItemKind, u32)], gilt: bool) -> bool { lacks.iter().all(|l| l.0 == ItemKind::Bucket || gilt && matches!(l.0, ItemKind::IronBoots | ItemKind::IronHelmet)) }
fn winnable(bot: &Client, all: &[Mob]) -> azalea::Result<bool> {
    let list: Vec<(EntityKind, f64)> = all.iter().map(|m| (m.kind, m.who.health().unwrap_or(40.) as f64)).collect();
    Ok(bot.hunger()?.food >= 8 && geared(&act::lacks(bot)?, act::gilded(bot)?) && act::strong(bot)? && beats(&list, act::might(bot)?, bot.health()? as f64, most() as f64))
}
/// 被撞到 3 格內的話，會掉進岩漿或掉很深。豬布獸會把人撞飛，在這種地方不近身打
fn risky(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos) -> bool {
    (-3..=3).any(|x| (-3..=3).any(|z| {
        let land = (-DEEP..=1).rev().map(|y| at(me + BlockPos::new(x, y, z))).find(|s| s.is_none_or(|s| trek::lava(s) || !s.is_collision_shape_empty()));
        land.flatten().is_none_or(trek::lava)
    }))
}
/// 掉這麼多格算很深
const DEEP: i32 = 16;
/// 旁邊有沒生氣的殭屍豬布林。劍會掃到牠們，整群就會一起來打人
fn crowded(bot: &Client, m: &Mob) -> azalea::Result<bool> { Ok(mobs(bot, 24.)?.iter().any(|z| z.kind == EntityKind::ZombifiedPiglin && !see::angry(&z.who) && z.body.distance_to(m.body) < 4.)) }
/// 打得贏的近戰怪物走到這麼近才理牠，離得更遠就繼續趕路
const DUEL: f64 = 5.;
/// 精英怪和頭目要離多遠、看過以後記多久
const WIDE: i32 = 32;
const KEEP: Duration = Duration::from_secs(180);
/// 走到 p 會不會太靠近記得的精英怪。已經在 32 格內的話，只能往外走。
/// 真的發生過：繞開頭目五次，因為沒記住牠在哪，又走回牠旁邊，只好回家
fn shy(lords: &[BlockPos], me: BlockPos, p: BlockPos) -> bool { lords.iter().any(|l| l.distance_squared_to(p) < l.distance_squared_to(me).min(WIDE * WIDE)) }
/// 從 me 出發，哪幾個方向一百格內會靠近記得的精英怪。old 是現在的方向，跟 way 看的是同樣 16 個
fn shady(lords: &[BlockPos], me: BlockPos, old: f64) -> Vec<(BlockPos, f64)> {
    (0..16).map(|k| (old + k as f64 * 22.5) % 360.).filter(|&w| (1..=20).any(|n| shy(lords, me, leg(me, w, n as f64 * 5.)))).map(|w| (me, w)).collect()
}
/// 看得到的精英怪，編號和站在哪裡。很近又過得來的，看不到也算
fn lords(bot: &Client) -> azalea::Result<Vec<(i32, BlockPos)>> {
    let all: Vec<EntityRef> = see::foes(bot)?.into_iter().map(|f| f.0).filter(see::named).collect();
    if all.is_empty() { return Ok(vec![]); }
    let (me, eye, near, world) = (bot.position()?, bot.eye_position()?, act::menace(bot, act::WARY)?, chunks(bot)?);
    Ok(all.into_iter().filter_map(|e| {
        let (feet, size, id) = (e.position().ok()?, e.dimensions().ok()?, e.minecraft_id().ok()?);
        let at = see::block_at(feet);
        (near.contains(&at) || feet.distance_to(me) < 48. && magic::clear(|p| world.get_block_state(p), eye, feet.up(size.height as f64 / 2.))).then_some((id.0, at))
    }).collect())
}
/// 手打得到多遠，從眼睛到身體中間
const HAND: f64 = 3.2;
/// 先不理的怪物：編號、不理到什麼時候、那時候的血
type Calm = (i32, Instant, f32);
/// 這隻現在可以不理嗎。走到手邊了、時間到了、不理牠以後掉了血，都不行
fn idle(calm: &[Calm], id: i32, far: f64, hp: f32) -> bool { far > HAND && calm.iter().any(|c| c.0 == id && c.1 > Instant::now() && hp > c.2 - 2.5) }
fn skips(calm: &[Calm], m: &Mob, hp: f32) -> bool { m.who.minecraft_id().is_ok_and(|id| idle(calm, id.0, m.far, hp)) }
/// 對一隻打得贏的怪物，接下來做什麼：打、走過去、放火球、不理牠
#[derive(Clone, Copy, PartialEq, Debug)]
enum Answer { Hit, Near, Burn, Leave }
/// far 是離多遠，reach 是多近就開打，path 是走幾步才打得到牠（走不到是 None），spell 是火球能不能用，
/// waste 是在牠身上白花了多少力氣：走一段算 1，沒打到算 3，打到就從頭算。
/// 真的發生過：豬布林在 4 格外搆不到，原地揮了三次，之後整趟都不打，躲了 20 次就回家
fn answer(far: f64, reach: f64, path: Option<usize>, spell: bool, waste: u32) -> Answer {
    let hand = waste < 6 && path.is_some();
    if hand && (far <= reach || path == Some(0)) { Answer::Hit } else if hand { Answer::Near } else if spell && waste < 12 && far <= magic::FAR { Answer::Burn } else { Answer::Leave }
}
/// 走到哪裡手才打得到身體在 body 的怪物，一路只走現成的，不挖也不搭橋，旁邊有岩漿和懸崖的地方不停。已經打得到就是空的
fn post(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, me: BlockPos, body: Vec3, goal: Goal) -> Option<Vec<trek::Step>> {
    let swing = |p: BlockPos| { let eye = p.center_bottom().up(1.62); eye.distance_to(body) < HAND - 0.2 && magic::clear(at, eye, body) && !risky(at, p) };
    trek::plan(at, me, see::block_at(body), swing, &Rules { blocks: 0, keep: &|_| true, shun: &|_| false, low: goal.low(), high: trek::HIGH, soft: goal.soft() }).filter(|p| p.len() <= 24)
}
/// 在 spot 躲，是不是這附近的第二次了。是的話重新算
fn again(stops: &mut Vec<BlockPos>, spot: BlockPos) -> bool {
    let n = stops.len();
    stops.retain(|s| apart(*s, spot) > 6);
    if stops.len() < n { return true; }
    stops.push(spot);
    false
}
/// 要躲或要打的怪物，近的精英怪也算，calm 裡不理的不算。精英怪的技能會穿牆，圍起來沒用：14 格內是 Err(回家)，還遠就繞開，跟在主世界一樣
fn foes(bot: &Client, goal: Goal, calm: &[Calm]) -> Try<Vec<BlockPos>> {
    if bot.health()? <= 0. { return Err("死了".into()); }
    if !act::menace(bot, act::CLOSE)?.is_empty() { println!("        精英怪太近"); return Err(HOME.into()); }
    let all = visible(bot, goal)?;
    let bold = winnable(bot, &all)?;
    let hp = bot.health()?;
    Ok(act::menace(bot, act::WARY)?.into_iter().chain(all.into_iter().filter(|m| !bold || (m.far < DUEL || shoots(m.kind)) && !skips(calm, m, hp)).map(|m| m.at)).collect())
}
/// 會站得遠遠的射人，不會自己走過來
fn shoots(k: EntityKind) -> bool { matches!(k, EntityKind::Piglin | EntityKind::Skeleton) }
/// 印出來看的名字
fn kind(k: EntityKind) -> String { k.to_str().trim_start_matches("minecraft:").to_string() }
/// 靠過來、手打得到的普通怪站在哪裡
pub fn biter(bot: &Client) -> azalea::Result<Option<BlockPos>> {
    let me = bot.position()?;
    Ok(see::foes(bot)?.iter().filter(|(e, _)| !see::named(e)).filter_map(|(e, _)| e.position().ok()).filter(|p| p.distance_to(me) < 3.5).map(see::block_at).next())
}
fn blazes(bot: &Client, reach: f64) -> azalea::Result<Vec<Mob>> { let mut all = mobs(bot, reach)?; all.retain(|m| m.kind == EntityKind::Blaze && !see::named(&m.who)); all.sort_by(|a, b| a.far.total_cmp(&b.far)); Ok(all) }

/// 去地獄一趟，最多 minutes 分鐘。已經走出傳送門了才叫。不管怎樣結束，外面都會傳送回家
pub async fn hunt(bot: &Client, goal: Goal, minutes: u64) -> Try {
    let (what, want) = goal.prize().ok_or("不是在地獄拿的")?;
    let mut q = Quest::new(bot, goal);
    let begin = Instant::now();
    q.notes.mark(here(bot)?, 3);
    if let Some(f) = q.notes.fort { println!("        上次看到{}在 {} {} {}", goal.place(), f.x, f.y, f.z); }
    let did = loop {
        if act::count(bot, &what.into())? >= want { break Ok(()); }
        if begin.elapsed() > Duration::from_secs(minutes * 60) { break Err("時間到了".to_string()); }
        if trek::blocks(bot)? < BLOCKS { break Err("方塊快用完了".into()); }
        if !act::has_food(bot) { break Err("沒東西吃了".into()); }
        // 真的發生過：3 把石鎬 10 分鐘就挖斷了，後面都用手挖，一格要 5 秒
        // 現在帶材料，快用完就當場做
        if let Err(e) = trek::picks(bot, here(bot)?).await { break Err(e.to_string()); }
        if q.fails >= 12 { break Err("一直走不動".into()); }
        match tokio::time::timeout(Duration::from_secs(400), q.turn()).await {
            Ok(Ok(())) => q.fails = 0,
            Ok(Err(e)) => { let e = e.to_string(); println!("        {e}"); if e == HOME || bot.health()? <= 0. { break Err(e); } if e != SPOTTED { q.fails += 1; } }
            Err(_) => { println!("        這一段做太久"); q.fails += 1; }
        }
        still(bot);
    };
    still(bot);
    // 在技能模式裡什麼都不能做，一定要先離開
    let _ = magic::switch(bot, false).await;
    q.notes.save(goal);
    let got = act::count(bot, &what.into())?;
    // 馬上傳送。剛被打過傳不了的話，先圍起來再等，不要站在外面等
    if bot.health()? > 0. && hell::call(bot, 1).await.is_err() && hell::inside(bot)? { let me = here(bot)?; if let Err(e) = act::shell(bot, me, 0).await { println!("        {e}"); } }
    println!("        在地獄待了 {} 秒，拿到 {got} 個{}，血 {:.1}", begin.elapsed().as_secs(), goal.name(), bot.health()?);
    crate::trace::mark(&format!("地獄：{} 秒，{got} 個{}{}", begin.elapsed().as_secs(), goal.name(), did.as_ref().err().map_or(String::new(), |e| format!("，{e}"))));
    match did { Err(e) if got == 0 => Err(e.into()), _ => Ok(()) }
}
pub fn still(bot: &Client) { bot.walk(WalkDirection::None); bot.set_jumping(false); bot.set_crouching(false); }

/// 只開這一個箱子，測試用
pub async fn try_chest(bot: &Client, c: BlockPos) -> Try { Quest::new(bot, Goal::Loot).crack(c).await }
struct Quest<'a> {
    bot: &'a Client, goal: Goal, notes: Notes, way: f64,
    /// 在哪裡往幾度走不通
    shut: Vec<(BlockPos, f64)>,
    /// 躲了幾次、連續幾次沒做成
    hides: u32, fails: u32,
    /// 先不理的怪物、在哪隻身上白花了多少力氣、火球打到幾次和沒打到幾次、在哪裡躲過
    calm: Vec<Calm>, waste: Vec<(i32, u32)>, cast: (u32, u32), stops: Vec<BlockPos>,
    /// 看過的精英怪：編號、最後在哪裡、記到什麼時候
    lords: Vec<(i32, BlockPos, Instant)>,
    /// 繞開了幾次，和從哪裡開始算
    slips: u32, base: BlockPos,
    /// 堡壘遺跡，有一堆豬布林，不靠近
    bad: Vec<BlockPos>,
    /// 撿不到的東西
    skip: Vec<BlockPos>,
    /// 終界使者叫不過來，先不理，到什麼時候
    rest: Instant,
    /// 要塞裡看過、還沒打開的門
    doors: Vec<BlockPos>,
}
impl<'a> Quest<'a> {
    fn new(bot: &'a Client, goal: Goal) -> Self { Quest { bot, goal, notes: Notes::load(goal), way: 0., shut: vec![], hides: 0, fails: 0, calm: vec![], waste: vec![], cast: (0, 0), stops: vec![], lords: vec![], slips: 0, base: BlockPos::new(0, 0, 0), bad: vec![], skip: vec![], rest: Instant::now(), doors: vec![] } }
    /// 記住看到的精英怪在哪裡，太久沒看到的忘掉
    fn watch(&mut self) -> Try {
        let now = Instant::now();
        self.lords.retain(|l| l.2 > now);
        for (id, at) in lords(self.bot)? {
            if !self.lords.iter().any(|l| l.0 == id) { println!("        {} {} {} 有精英怪，記下來，離牠 {WIDE} 格", at.x, at.y, at.z); }
            self.lords.retain(|l| l.0 != id);
            self.lords.push((id, at, now + KEEP));
        }
        Ok(())
    }
    /// 記得的精英怪在哪裡
    fn haunts(&self) -> Vec<BlockPos> { self.lords.iter().map(|l| l.1).collect() }
    /// 32 格內有精英怪，而且不在記得的地方：要重新找路
    fn surprised(&self) -> azalea::Result<bool> {
        if self.goal == Goal::Gate { return Ok(false); }
        let me = here(self.bot)?;
        Ok(lords(self.bot)?.iter().any(|(id, at)| at.distance_squared_to(me) < WIDE * WIDE && !self.lords.iter().any(|l| l.0 == *id && l.1.distance_squared_to(*at) < 64)))
    }
    /// 做一件事：先保命，再撿棒子、打烈焰人、逛要塞、找要塞
    async fn turn(&mut self) -> Try {
        let bot = self.bot;
        // 掉進岩漿或著火，有抗火藥水就先喝
        if (bot.physics()?.is_in_lava() || crate::nether::burning(bot)) && let Err(e) = potion::sip(bot, Plight { hot: true, ..Default::default() }).await { println!("        {e}"); }
        if bot.physics()?.is_in_lava() { return climb(bot).await; }
        if let Err(e) = act::ward(bot).await { println!("        {e}"); }
        self.watch()?;
        let near = foes(bot, self.goal, &self.calm)?;
        if !near.is_empty() && let Some((m, hand, fire)) = self.rival()? { return self.duel(m, hand, fire).await; }
        if !near.is_empty() || bot.health()? < most() * 0.6 { return self.hide(&near).await; }
        if bot.hunger()?.food <= 17 { act::eat(bot).await?; }
        if let Some(at) = self.drop()? {
            println!("        去撿 {} {} {} 的{}", at.x, at.y, at.z, self.goal.name());
            let what = self.goal.prize().ok_or("沒有要撿的")?.0;
            let had = act::count(bot, &what.into())?;
            let went = self.go(at, 1).await;
            for _ in 0..20 { if act::count(bot, &what.into())? > had { break; } bot.wait_ticks(1).await; }
            // 掉進岩漿裡、搆不到的就算了。被怪物打斷的等一下再來
            if act::count(bot, &what.into())? == had && !went.as_ref().is_err_and(|e| e.to_string() == SPOTTED) { self.skip.push(at); }
            return went;
        }
        if self.goal == Goal::Pearls && Instant::now() >= self.rest && let Some(m) = mobs(bot, 32.)?.into_iter().filter(|m| m.kind == EntityKind::Enderman && m.clear && !see::named(&m.who)).min_by(|a, b| a.far.total_cmp(&b.far)) { return self.lure(m).await; }
        if let Some(b) = blazes(bot, 24.)?.into_iter().find(|b| b.clear) { return self.slay(b.at).await; }
        // 16 格內聽得到聲音
        if self.goal == Goal::Rods && let Some(b) = blazes(bot, 16.)?.first() { let at = b.at; println!("        聽到烈焰人在附近"); return self.go(at, 6).await; }
        // 要塞裡的地獄疙瘩，釀藥水要用
        if self.goal == Goal::Rods && act::count(bot, &ItemKind::NetherWart.into())? < 8 && let Some(p) = { let c = chunks(bot)?; spy(&c, bot.eye_position()?, self.goal.deep(), |k| k == BlockKind::NetherWart) }.into_iter().find(|p| apart(*p, here(bot).unwrap_or(*p)) <= 12 && !self.skip.contains(p)) {
            println!("        去摘 {} {} {} 的地獄疙瘩", p.x, p.y, p.z);
            let went = async { self.go(p, 1).await?; act::break_block(bot, p).await?; self.go(p, 0).await }.await;
            if !went.as_ref().is_err_and(|e| e.to_string() == SPOTTED) { self.skip.push(p); }
            return went;
        }
        if self.goal == Goal::Loot && let Some(c) = { let w = chunks(bot)?; let at = |p| w.get_block_state(p); spy(&w, bot.eye_position()?, self.goal.deep(), |k| k == BlockKind::Chest).into_iter().find(|c| !self.notes.opened.contains(c) && !self.skip.contains(c) && natural(at, *c)) } {
            if apart(c, here(bot)?) > 24 { let went = self.go(c, 16).await; if went.as_ref().is_err_and(|e| e.to_string() != SPOTTED && e.to_string() != HOME) { self.skip.push(c); } return went; }
            let did = self.crack(c).await;
            // 被怪物打斷的等一下再來，其他的就算了
            if did.as_ref().is_err_and(|e| e.to_string() != SPOTTED && e.to_string() != HOME) { self.skip.push(c); }
            return did;
        }
        self.look()?;
        if let Some(t) = self.notes.next(here(bot)?) {
            let went = self.go(t, 2).await;
            if !went.as_ref().is_err_and(|e| e.to_string() == SPOTTED) { self.notes.been.push(t); }
            return went;
        }
        // 上次看到的要塞，走過去再看
        if let Some(f) = self.notes.fort {
            if apart(f, here(bot)?) > 12 { return self.toward(f).await; }
            if self.notes.tops.is_empty() { println!("        {}不在這裡，重新找", self.goal.place()); self.notes.fort = None; } else if self.goal == Goal::Loot { println!("        這個堡壘遺跡找完了，去找下一個"); self.notes.ruin(f); (self.notes.fort, self.notes.tops, self.notes.been) = (None, vec![], vec![]); self.notes.save(self.goal); } else { println!("        看得到的地方都走過了，再逛一次"); self.notes.been.clear(); }
        }
        self.search().await
    }
    /// 看四周有沒有要塞和堡壘遺跡
    fn look(&mut self) -> Try {
        let (chunks, eye) = (chunks(self.bot)?, self.bot.eye_position()?);
        let at = |p| chunks.get_block_state(p);
        if self.goal == Goal::Loot { if let Some(&p) = spy(&chunks, eye, self.goal.deep(), |k| k == BlockKind::NetherBricks).get(BRICKS) && !self.notes.ruins.contains(&zone(p)) { self.notes.ruin(p); share(Goal::Rods, p); } }
        else if let Some(&p) = spy(&chunks, eye, self.goal.deep(), ruined).get(4) && !self.bad.iter().any(|&b| apart(b, p) < 24) {
            println!("        {} {} {} 有豬布林的堡壘遺跡，繞開", p.x, p.y, p.z);
            self.bad.push(p);
            if self.goal == Goal::Rods { self.notes.ruin(p); }
            if self.goal != Goal::Gate { share(Goal::Loot, p); }
        }
        let mut bricks = spy(&chunks, eye, self.goal.deep(), |k| self.goal.sign(k));
        if self.goal == Goal::Loot { bricks.retain(|b| !self.notes.ruins.contains(&zone(*b))); }
        // 終界之眼已經指出要塞在這裡，看到一塊石磚就算
        if bricks.len() < if self.goal == Goal::Gate { 1 } else { BRICKS } { return Ok(()); }
        let tops: Vec<BlockPos> = bricks.iter().map(|b| b.up(1)).filter(|&p| trek::stands(at, p)).collect();
        if self.notes.fort.is_none() {
            let f = tops.first().copied().unwrap_or(bricks[0]);
            println!("        看到{}了！在 {} {} {}", self.goal.place(), f.x, f.y, f.z);
            mood::tell(self.bot, match self.goal { Goal::Rods => "我找到地獄要塞了！", Goal::Pearls => "找到扭曲森林了，有終界使者", Goal::Gate => "我找到要塞了！", Goal::Debris => "", Goal::Loot => "找到堡壘遺跡了，去開箱子！" }.into());
            self.notes.fort = Some(f);
            self.notes.save(self.goal);
        }
        self.notes.add(&tops);
        Ok(())
    }
    /// 沒去過的地方走一段
    async fn search(&mut self) -> Try {
        let me = here(self.bot)?;
        // 先挑不會靠近精英怪的方向，都不行才照原本的挑，走路的時候還是會繞開牠
        let shut: Vec<_> = self.shut.iter().copied().chain(shady(&self.haunts(), me, self.way)).collect();
        let grid = matches!(self.goal, Goal::Rods | Goal::Loot);
        let Some(w) = self.notes.way(me, self.way, &shut, grid).or_else(|| self.notes.way(me, self.way, &self.shut, grid)) else { self.shut.clear(); return Err("四面都走不出去".into()) };
        self.way = w;
        // 邊走邊存。真的發生過：走了 414 格後斷線，看過哪裡全沒記到
        self.notes.save(self.goal);
        println!("        找{}：從 {} {} {} 往 {w:.0} 度走，看過 {} 個區塊", self.goal.place(), me.x, me.y, me.z, self.notes.seen.len());
        self.toward(leg(me, w, 100.)).await
    }
    /// 往 to 的方向走一段，三十格左右，停在看得遠的地方
    async fn toward(&mut self, to: BlockPos) -> Try {
        let me = here(self.bot)?;
        let way = ((to.z - me.z) as f64).atan2((to.x - me.x) as f64).to_degrees();
        let far = (apart(to, me) as f64).min(30.);
        let (c, s) = (way.to_radians().cos(), way.to_radians().sin());
        let aim = leg(me, way, far).up(if to.y == me.y { 0 } else { (to.y - me.y).clamp(-12, 12) });
        let world = chunks(self.bot)?;
        let at = |p| world.get_block_state(p);
        let done = |p: BlockPos| {
            let d = p - me;
            let (on, off) = (d.x as f64 * c + d.z as f64 * s, (d.x as f64 * s - d.z as f64 * c).abs());
            on >= far * 0.7 && off <= 12. && (on >= far || airy(at, p))
        };
        let went = self.walk(aim, done).await;
        if went.as_ref().is_err_and(|e| e.to_string() != SPOTTED && e.to_string() != HOME) { self.shut.push((me, way)); if self.shut.len() > 24 { self.shut.remove(0); } }
        // 在自己挖的隧道裡什麼都看不到，只算走過的那一小塊
        let me = here(self.bot)?;
        self.notes.mark(me, if airy(at, me) { 3 } else { 1 });
        went
    }
    /// 走到離 to 這麼多格以內
    async fn go(&mut self, to: BlockPos, by: i32) -> Try {
        if apart(to, here(self.bot)?) > 40 { return self.toward(to).await; }
        self.walk(to, |p| apart(p, to) <= by && (p.y - to.y).abs() <= by.max(1)).await
    }
    async fn walk(&self, aim: BlockPos, done: impl Fn(BlockPos) -> bool) -> Try {
        let bot = self.bot;
        let (me, hp) = (here(bot)?, bot.health()?);
        let path = {
            let world = chunks(bot)?;
            let at = |p| world.get_block_state(p);
            // 別人蓋的東西旁邊不挖。要塞的地獄磚是天然的，不算
            let mut built = if self.goal == Goal::Gate { vec![] } else { see::buildings(at, me, 40, &[]) };
            built.retain(|&p| at(p).is_some_and(|s| { let k = BlockKind::from(s).to_str(); !k.contains("nether_brick") && !(self.goal == Goal::Loot && ["blackstone", "gold_block", "lantern", "chest"].iter().any(|w| k.contains(w))) }));
            let gilt = act::gilded(bot)?;
            let foes: Vec<BlockPos> = mobs(bot, 32.)?.into_iter().filter(|m| wary(m.kind, self.goal, gilt) > 0. && m.kind != EntityKind::Ghast && !skips(&self.calm, m, hp)).map(|m| m.at).collect();
            let lords = self.haunts();
            let shun = |p: BlockPos| p != me && (shy(&lords, me, p) || foes.iter().any(|f| apart(*f, p) <= 4 && (f.y - p.y).abs() <= 3) || self.bad.iter().any(|b| apart(*b, p) < 20));
            trek::plan(at, me, aim, done, &Rules { blocks: trek::blocks(bot)?.saturating_sub(BLOCKS / 2), keep: &|p| see::close(p, &built), shun: &shun, low: self.goal.low(), high: trek::HIGH, soft: self.goal.soft() }).ok_or("這邊沒有路")?
        };
        let watch = || -> Try { if bot.health()? < hp - 2.5 || self.surprised()? || !foes(bot, self.goal, &self.calm)?.is_empty() || bot.health()? > 0. && (blazes(bot, 20.)?.iter().any(|b| b.clear) || self.goal == Goal::Gate && biter(bot)?.is_some()) { Err(SPOTTED.into()) } else { Ok(()) } };
        trek::follow(bot, &path, &watch).await
    }
    /// 掉在附近的烈焰棒
    fn drop(&self) -> azalea::Result<Option<BlockPos>> {
        let me = self.bot.position()?;
        Ok(see::near::<With<Item>>(self.bot)?.into_iter().filter(|e| e.get_component::<ItemItem>().is_some_and(|i| self.goal.prize().is_some_and(|p| p.0 == i.0.kind())))
            .filter_map(|e| e.position().ok()).filter(|p| p.distance_to(me) < 32.).map(see::block_at).find(|p| !self.skip.iter().any(|s| s.distance_squared_to(*p) <= 4)))
    }
    /// 開堡壘遺跡的箱子：盡量從牆和地板裡挖過去，站在箱子旁邊低一格，圍好才開。不拆箱子：拆了附近的豬布林一定會生氣
    async fn crack(&mut self, c: BlockPos) -> Try {
        let bot = self.bot;
        let me = here(bot)?;
        let blocks = trek::blocks(bot)?.saturating_sub(BLOCKS / 2);
        let path = {
            let world = chunks(bot)?;
            let at = |p| world.get_block_state(p);
            let gilt = act::gilded(bot)?;
            let foes: Vec<BlockPos> = mobs(bot, 32.)?.into_iter().filter(|m| wary(m.kind, self.goal, gilt) > 0.).map(|m| m.at).collect();
            tunnel(at, me, c, &foes, blocks).ok_or("到不了箱子旁邊")?
        };
        println!("        去開 {} {} {} 的箱子，{} 步", c.x, c.y, c.z, path.len());
        let hp = bot.health()?;
        trek::follow(bot, &path, &|| if bot.health()? < hp - 2.5 || !foes(bot, self.goal, &self.calm)?.is_empty() { Err(SPOTTED.into()) } else { Ok(()) }).await?;
        let m = here(bot)?;
        act::halt(bot, m).await?;
        let mut shut = false;
        // 箱子左右兩格也擋起來，不然從縫裡看得到人
        still(bot);
        for q in beside(m, c) { if let Err(e) = act::stuff(bot, q).await { println!("        {e}"); } }
        for _ in 0..3 { still(bot); bot.wait_ticks(4).await; shut = act::shell(bot, m, 0).await?.1 && !act::block(bot, m.up(2))?.is_collision_shape_empty(); if shut { break; } }
        // 圍不好的話，看得到豬布林就不開
        if !shut && mobs(bot, 24.)?.iter().any(|m| m.clear && matches!(m.kind, EntityKind::Piglin | EntityKind::PiglinBrute)) { return Err("圍不好，豬布林看得到，先不開".into()); }
        // 箱子比一格小一點，旁邊有縫，緊貼在另一邊的還是看得過來，等牠走開
        for n in 0.. {
            let (world, eye) = (chunks(bot)?, bot.eye_position()?);
            let peek = see::near::<Without<LocalEntity>>(bot)?.into_iter().filter(|e| e.kind().is_ok_and(|k| matches!(k, EntityKind::Piglin | EntityKind::PiglinBrute))).filter_map(|e| Some(e.position().ok()?.up(1.79))).any(|p| p.distance_to(eye) < 17. && peeps(|q| world.get_block_state(q), eye, p, c));
            if !peek { break; }
            if n >= 40 { return Err("豬布林一直看得到，先不開".into()); }
            bot.wait_ticks(10).await;
        }
        let open = act::unbox(bot, c).await?;
        let got = async {
            let menu = open.menu()?;
            let size = menu.slots().len().saturating_sub(36);
            let mut all: Vec<(usize, usize, ItemKind, i32)> = menu.slots()[..size].iter().enumerate().filter(|(_, s)| s.is_present()).filter_map(|(i, s)| Some((worthy(s.kind())?, i, s.kind(), s.count()))).collect();
            all.sort_by_key(|a| (a.2 != ItemKind::NetheriteUpgradeSmithingTemplate, a.0));
            for a in &all { open.shift_click(a.1); bot.wait_ticks(3).await; }
            bot.wait_ticks(5).await;
            Try::Ok(all.iter().map(|a| format!("{} 個 {}", a.3, a.2.to_str().trim_start_matches("minecraft:"))).collect::<Vec<_>>())
        }.await;
        open.close();
        bot.wait_ticks(5).await;
        let got = got?;
        println!("        箱子裡拿了：{}", if got.is_empty() { "沒有要的".into() } else { got.join("、") });
        self.notes.opened.push(c);
        self.notes.save(self.goal);
        Ok(())
    }
    /// 打得贏的話先打哪一隻，和能不能近身打、能不能放火球。旁邊有要躲的精英怪就不打；岩漿和懸崖旁邊不近身打，
    /// 旁邊有沒生氣的殭屍豬布林就兩種都不用，免得整群一起來。血不到六成，只打已經靠過來的
    fn rival(&self) -> Try<Option<(Mob, bool, bool)>> {
        let bot = self.bot;
        if !act::menace(bot, act::WARY)?.is_empty() { return Ok(None); }
        let (me, hp) = (here(bot)?, bot.health()?);
        let (all, weak) = (visible(bot, self.goal)?, hp < most() * 0.6);
        if !winnable(bot, &all)? { return Ok(None); }
        let Some(m) = all.into_iter().find(|m| !skips(&self.calm, m, hp)).filter(|m| !weak || m.far <= DUEL) else { return Ok(None) };
        let safe = !crowded(bot, &m)?;
        let hand = safe && { let world = chunks(bot)?; !risky(|p| world.get_block_state(p), me) };
        // 一次都沒打中過就不要再試。技能模式裡放不了方塊也吃不了東西，血要夠
        let fire = safe && !weak && magic::learned() && (self.cast.0 > 0 || self.cast.1 < 3);
        Ok(Some((m, hand, fire)))
    }
    /// 打得贏的普通怪：打得到就打，打不到就走過去，走不到就放火球，都不行就不理牠。不理牠以後還掉血才躲
    async fn duel(&mut self, m: Mob, hand: bool, fire: bool) -> Try {
        let bot = self.bot;
        let (id, was, hp) = (m.who.minecraft_id()?.0, m.who.health().unwrap_or(0.), bot.health()?);
        let waste = self.waste.iter().find(|w| w.0 == id).map_or(0, |w| w.1);
        let mut path = if hand && waste < 6 { let world = chunks(bot)?; post(|p| world.get_block_state(p), here(bot)?, m.body, self.goal) } else { None };
        // 會自己走過來的，先站著等牠
        let reach = if waste == 0 && !shoots(m.kind) { DUEL } else { HAND };
        if hand && m.far <= reach { path = Some(vec![]); }
        let does = answer(m.far, reach, path.as_ref().map(|p| p.len()), fire, waste);
        println!("        {} {:.0} 格外的 {}，牠的血 {was:.0}，我 {hp:.1}", match does { Answer::Hit => "去打", Answer::Near => "走過去打", Answer::Burn => "用火球打", Answer::Leave => "打不到，先不理" }, m.far, kind(m.kind));
        still(bot);
        let did = match does {
            Answer::Hit => { let at = m.who.position().map_or(m.at, see::block_at); act::fight(bot, at).await }
            Answer::Near => self.close(&path.unwrap_or_default()).await,
            Answer::Burn => self.burn(&m).await,
            Answer::Leave => {
                let sore = self.calm.iter().any(|c| c.0 == id && c.1 > Instant::now());
                self.calm.retain(|c| c.0 != id && c.1 > Instant::now());
                self.waste.retain(|w| w.0 != id);
                if sore { println!("        不理牠以後掉了血，先躲"); return self.hide(&[m.at]).await; }
                self.calm.push((id, Instant::now() + Duration::from_secs(120), hp));
                return Ok(());
            }
        };
        still(bot);
        self.waste.retain(|w| w.0 != id);
        if !m.who.is_alive() { println!("        打倒 {} 了，血 {:.1}", kind(m.kind), bot.health()?); }
        else if m.who.health().unwrap_or(was) >= was { self.waste.push((id, waste + if does == Answer::Near { 1 } else { 3 })); }
        match did {
            Err(e) if e.to_string() == HOME || bot.health()? <= 0. => Err(e),
            Err(e) => { if e.to_string() != SPOTTED { println!("        {e}"); } Ok(()) }
            Ok(()) => Ok(()),
        }
    }
    /// 往牠那邊走，一次最多 6 步。打得到別隻或血少了就停
    async fn close(&self, path: &[trek::Step]) -> Try {
        let bot = self.bot;
        let watch = || -> Try { if bot.health()? < most() * 0.6 || visible(bot, self.goal)?.iter().any(|m| m.far < HAND) { Err(SPOTTED.into()) } else { Ok(()) } };
        trek::follow(bot, &path[..path.len().min(6)], &watch).await
    }
    /// 搆不到的用火球打，最多三次，打完離開技能模式
    async fn burn(&mut self, m: &Mob) -> Try {
        let bot = self.bot;
        let me = here(bot)?;
        act::halt(bot, me).await?;
        *magic::BAR.lock().unwrap() = String::new();
        if !magic::switch(bot, true).await? { return Err("進不了技能模式".into()); }
        let (begin, mut lost, mut shots) = (Instant::now(), 0, 0);
        // 20 tick 是一秒
        while shots < 3 && lost < 60 && begin.elapsed() < Duration::from_secs(20) && m.who.is_alive() {
            if bot.health()? < most() * 0.5 || !act::menace(bot, act::WARY)?.is_empty() { break; }
            let (world, eye) = (chunks(bot)?, bot.eye_position()?);
            let body = m.who.position().ok().and_then(|p| Some(p.up(m.who.dimensions().ok()?.height as f64 / 2.)));
            let Some(body) = body.filter(|b| magic::clear(|p| world.get_block_state(p), eye, *b)) else { lost += 1; bot.wait_ticks(1).await; continue };
            lost = 0;
            if !magic::charged() { bot.wait_ticks(2).await; continue; }
            let was = m.who.health().unwrap_or(0.);
            magic::shoot(bot, body).await;
            bot.wait_ticks(8).await;
            shots += 1;
            let now = if m.who.is_alive() { m.who.health().unwrap_or(was) } else { 0. };
            if now < was { self.cast.0 += 1; } else { self.cast.1 += 1; }
            println!("        對 {} 放火球，{was:.1} → {now:.1}，自己血 {:.1}", kind(m.kind), bot.health()?);
        }
        // 離開才能拿武器、放方塊。剛打完要等一下才給離開，這時候有怪物貼過來就再放
        let begin = Instant::now();
        while !magic::switch(bot, false).await? {
            if begin.elapsed() > Duration::from_secs(60) || bot.health()? <= most() * 0.35 { println!("        離不開技能模式"); return Err(HOME.into()); }
            if magic::charged() && let Some(f) = visible(bot, self.goal)?.into_iter().find(|f| f.far < 6.) && !crowded(bot, &f)? { magic::shoot(bot, f.body).await; }
        }
        println!("        {} 秒後離開技能模式，血 {:.1}", begin.elapsed().as_secs(), bot.health()?);
        Ok(())
    }
    /// 四面圍起來，吃東西、等血回滿，再從別邊挖出去
    async fn hide(&mut self, near: &[BlockPos]) -> Try {
        let bot = self.bot;
        // 同一個地方躲太多次才算
        let spot = here(bot)?;
        if apart(spot, self.base) > 40 { (self.hides, self.slips, self.base) = (0, 0, spot); }
        self.hides += 1;
        // 真的發生過：躲完一直往同一邊走，又看到同一隻，20 次以後就回家
        if again(&mut self.stops, spot) { println!("        在這裡躲第二次了，等一下換個方向"); self.shut.push((spot, self.way)); if self.shut.len() > 24 { self.shut.remove(0); } }
        if !act::menace(bot, act::WARY)?.is_empty() { return self.slip(near).await; }
        if self.hides > 20 { println!("        躲太多次了"); return Err(HOME.into()); }
        // 懸崖邊和傳送門旁邊放不了牆，先退到圍得起來的地方，或挖進岩壁裡
        let back = { let world = chunks(bot)?; ledge(|p| world.get_block_state(p), here(bot)?, near) };
        if let Some((path, hole)) = back.filter(|b| !b.0.is_empty() || b.1.is_some()) {
            println!("        這裡圍不起來，先退 {} 步{}", path.len(), if hole.is_some() { "，再挖進岩壁裡" } else { "" });
            let mut path = path;
            if let Some(c) = hole { path.push(c); }
            for p in path {
                if hole == Some(p) { for q in [p.up(1), p] { if let Err(e) = act::break_block(bot, q).await { println!("        挖不進去：{e}"); } } }
                if let Err(e) = act::walk(bot, p).await { println!("        退不過去：{e}"); break; } }
            let me = here(bot)?;
            act::halt(bot, me).await?;
        }
        let me = here(bot)?;
        let first = near.first().map_or(0, |f| { let d = *f - me; if d.x.abs() > d.z.abs() { if d.x > 0 { 3 } else { 2 } } else if d.z > 0 { 1 } else { 0 } });
        let who: Vec<String> = visible(bot, self.goal)?.iter().take(4).map(|m| format!("{} {:.0} 格", kind(m.kind), m.far)).collect();
        println!("        圍起來躲一下，血 {:.1}，看得到：{}", bot.health()?, if who.is_empty() { "沒有".into() } else { who.join("、") });
        let mut shut = false;
        // 剛停下來的時候眼睛的位置可能還沒跟上，等一下再放
        for _ in 0..4 { still(bot); bot.wait_ticks(4).await; shut = act::shell(bot, me, first).await?.1; if shut { break; } }
        // 真的發生過：六趟有四趟圍牆差一格就回家，血都還是滿的
        if !shut { println!("        圍不起來，先繞開"); return self.slip(near).await; }
        // 圍起來還是被打：血還夠就換個地方，不到六成才回家
        if act::mend(bot).await.is_err() {
            println!("        圍起來還是被打，血 {:.1}", bot.health()?);
            if bot.health()? < most() * 0.6 { return Err(HOME.into()); }
            let near = foes(bot, self.goal, &self.calm)?;
            return if near.is_empty() { Ok(()) } else { self.slip(&near).await };
        }
        foes(bot, self.goal, &self.calm).map(|_| ())
    }
    /// 圍不起來，或是還有一段距離的精英怪：走到牠們看不到的地方，之後換個方向找。血不到六成、連躲五次都沒離開這附近，就回家
    async fn slip(&mut self, near: &[BlockPos]) -> Try {
        let bot = self.bot;
        self.slips += 1;
        if near.is_empty() || self.slips > 5 || bot.health()? < most() * 0.6 { return Err(HOME.into()); }
        let (me, elites) = (here(bot)?, act::menace(bot, act::WARY)?);
        for f in near { self.shut.push((me, ((f.z - me.z) as f64).atan2((f.x - me.x) as f64).to_degrees().rem_euclid(360.))); }
        let path = { let world = chunks(bot)?; dodge(|p| world.get_block_state(p), me, near, &elites, trek::blocks(bot)?.saturating_sub(BLOCKS / 2), self.goal) };
        let Some(path) = path else { println!("        繞不開"); return Err(HOME.into()) };
        println!("        走 {} 步繞開，血 {:.1}", path.len(), bot.health()?);
        let hp = bot.health()?;
        // 牠們看得到人也照走，被打得痛了才停
        trek::follow(bot, &path, &|| if !act::menace(bot, act::CLOSE)?.is_empty() { Err(HOME.into()) } else if bot.health()? < hp - 6. { Err(SPOTTED.into()) } else { Ok(()) }).await
    }
    /// 看一眼終界使者的眼睛，牠就會過來。丟過去的東西牠會躲，所以用劍打；打到會瞬間移動，轉過去再打
    async fn lure(&mut self, m: Mob) -> Try {
        let bot = self.bot;
        if bot.health()? < most() * 0.8 { return self.hide(&[]).await; }
        println!("        看到終界使者在 {} {} {}，叫牠過來", m.at.x, m.at.y, m.at.z);
        act::wield(bot)?;
        let mut last = Instant::now();
        while last.elapsed() < Duration::from_secs(20) {
            if !foes(bot, self.goal, &self.calm)?.is_empty() { return Err(SPOTTED.into()); }
            if bot.health()? < most() * 0.5 { return self.hide(&[]).await; }
            if !m.who.is_alive() { println!("        打倒終界使者，血 {:.1}", bot.health()?); return Ok(()); }
            let eye = bot.eye_position()?;
            let close = mobs(bot, 4.)?.into_iter().filter(|m| m.kind == EntityKind::Enderman && m.clear && !see::named(&m.who)).min_by(|a, b| a.far.total_cmp(&b.far));
            // 沒靠近就一直看著牠的眼睛
            let at = match &close { Some(c) => c.body, None => m.who.position()?.up(2.55) };
            let d = azalea::bot::direction_looking_at(eye, at);
            bot.set_direction(d.y_rot(), d.x_rot());
            if let Some(c) = close && bot.attack_cooldown_remaining_ticks() == 0 { c.who.attack(); last = Instant::now(); }
            bot.wait_ticks(1).await;
        }
        self.rest = Instant::now() + Duration::from_secs(60);
        Err("終界使者不過來".into())
    }
    /// 在終界要塞裡做一件事：先保命，再打靠過來的、看還沒去過的地方、打開門。看到傳送門就回傳框在哪裡
    async fn vault(&mut self) -> Try<Vec<BlockPos>> {
        let bot = self.bot;
        if bot.physics()?.is_in_lava() { climb(bot).await?; }
        let near = foes(bot, self.goal, &self.calm)?;
        if !near.is_empty() || bot.health()? < most() * 0.6 { self.hide(&near).await?; return Ok(vec![]); }
        if let Some(at) = biter(bot)? { act::fight(bot, at).await?; return Ok(vec![]); }
        if bot.hunger()?.food <= 17 { act::eat(bot).await?; }
        let (chunks, eye) = (chunks(bot)?, bot.eye_position()?);
        let frames = spy(&chunks, eye, self.goal.deep(), |k| k == BlockKind::EndPortalFrame);
        if !frames.is_empty() { return Ok(frames); }
        self.look()?;
        for d in spy(&chunks, eye, self.goal.deep(), |k| matches!(k, BlockKind::OakDoor | BlockKind::IronDoor)) {
            let d = if BlockKind::from(chunks.get_block_state(d.down(1)).unwrap_or_default()) == BlockKind::from(chunks.get_block_state(d).unwrap_or_default()) { d.down(1) } else { d };
            if !self.doors.contains(&d) && !self.skip.contains(&d) { self.doors.push(d); }
        }
        let me = here(bot)?;
        let top = self.notes.next(me);
        let door = self.doors.iter().copied().min_by_key(|d| d.distance_squared_to(me));
        let went = match (top, door) {
            (t, Some(d)) if t.is_none_or(|t| d.distance_squared_to(me) < t.distance_squared_to(me)) => { let w = self.go(d, 0).await; if !w.as_ref().is_err_and(|e| e.to_string() == SPOTTED) { self.doors.retain(|p| *p != d); self.skip.push(d); } w }
            (Some(t), _) => { let w = self.go(t, 2).await; if !w.as_ref().is_err_and(|e| e.to_string() == SPOTTED) { self.notes.been.push(t); } w }
            // 看得到的都走過了，就往旁邊挖過去，要塞的房間都連在一起。離第一次看到的地方太遠就回頭
            _ => {
                self.way = (self.way + 137.5) % 360.;
                let far = self.notes.fort.filter(|f| apart(*f, me) > 80);
                println!("        看得到的地方都走過了，{}", if far.is_some() { "往回走" } else { "往旁邊挖過去看看" });
                self.toward(far.unwrap_or(leg(me, self.way, 30.))).await
            }
        };
        went.map(|_| vec![])
    }
    /// 蓋好掩體再打烈焰人
    async fn slay(&mut self, foe: BlockPos) -> Try {
        let bot = self.bot;
        let me = here(bot)?;
        println!("        看到烈焰人在 {} {} {}", foe.x, foe.y, foe.z);
        let plan = { let world = chunks(bot)?; nook(|p| world.get_block_state(p), me, foe) };
        let Some(n) = plan else {
            // 這裡蓋不了，走幾步找蓋得了的地方
            let world = chunks(bot)?;
            let path = trek::plan(|p| world.get_block_state(p), me, me, |p| p != me && nook(|p| world.get_block_state(p), p, foe).is_some(), &Rules { blocks: 20, keep: &|_| false, shun: &|_| false, low: 6, high: trek::HIGH, soft: trek::soft }).ok_or("附近沒有地方可以蓋掩體")?;
            if path.len() > 16 { return self.hide(&[foe]).await; }
            return trek::follow(bot, &path, &|| if bot.health()? < most() * 0.6 { Err(SPOTTED.into()) } else { Ok(()) }).await;
        };
        if let Err(e) = raise(bot, &n).await { println!("        掩體沒蓋好：{e}"); self.fails += 1; return self.hide(&[foe]).await; }
        println!("        掩體蓋好了，血 {:.1}", bot.health()?);
        let camp = { let world = chunks(bot)?; !spy(&world, bot.eye_position()?, 20..120, |k| k == BlockKind::Spawner).is_empty() };
        let did = battle(bot, &n, camp).await;
        // 離開技能模式才能吃東西、放方塊。打完一陣子伺服器才給離開
        still(bot);
        let _ = act::walk(bot, n.c).await;
        let begin = Instant::now();
        while !magic::switch(bot, false).await? { if begin.elapsed() > Duration::from_secs(90) || bot.health()? <= most() * 0.25 { println!("        離不開技能模式"); return Err(HOME.into()); } }
        did
    }
}
/// 在終界要塞裡找傳送門，找到 until 為止。回傳看得到的框在哪裡
pub async fn gate(bot: &Client, until: Instant) -> Try<Vec<BlockPos>> {
    let mut q = Quest::new(bot, Goal::Gate);
    let did = loop {
        if Instant::now() > until { break Err("時間到了，還沒找到傳送門".into()); }
        if q.fails >= 12 { break Err("在要塞裡一直走不動".into()); }
        match tokio::time::timeout(Duration::from_secs(200), q.vault()).await {
            Ok(Ok(all)) if !all.is_empty() => break Ok(all),
            Ok(Ok(_)) => q.fails = 0,
            Ok(Err(e)) => { println!("        {e}"); if e.to_string() == HOME || bot.health()? <= 0. { break Err(e); } if e.to_string() != SPOTTED { q.fails += 1; } }
            Err(_) => { println!("        這一段做太久"); q.fails += 1; }
        }
        still(bot);
    };
    still(bot);
    q.notes.save(Goal::Gate);
    did
}
/// 在終界要塞裡走到 done 說可以的地方
pub async fn stroll(bot: &Client, aim: BlockPos, done: impl Fn(BlockPos) -> bool) -> Try { let q = Quest::new(bot, Goal::Gate); let did = q.walk(aim, done).await; still(bot); did }
/// 看到要塞的石磚了嗎，看到就記住在哪裡
pub fn seen(bot: &Client) -> Try<bool> { let mut q = Quest::new(bot, Goal::Gate); q.look()?; Ok(q.notes.fort.is_some()) }

/// 八個方向有一邊看得到 14 格外
fn airy(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, p: BlockPos) -> bool {
    let eye = p.center_bottom().up(1.62);
    (0..8).any(|k| { let a = k as f64 * 45f64.to_radians(); magic::clear(at, eye, eye + Vec3::new(a.cos() * 14., 0., a.sin() * 14.)) })
}
/// 掉進岩漿：往最近站得住的地方游，一直跳
async fn climb(bot: &Client) -> Try {
    println!("        掉進岩漿了，血 {:.1}", bot.health()?);
    for _ in 0..200 {
        if bot.health()? <= 0. { return Err("死在岩漿裡了".into()); }
        if !bot.physics()?.is_in_lava() { still(bot); return Err(HOME.into()); }
        let (me, world) = (here(bot)?, chunks(bot)?);
        let at = |p| world.get_block_state(p);
        let to = (-4..=4).flat_map(|x| (-1..=3).flat_map(move |y| (-4..=4).map(move |z| me + BlockPos::new(x, y, z)))).filter(|&p| trek::firm(at, p.down(1)) && trek::free(at, p) && trek::free(at, p.up(1))).min_by_key(|p| p.distance_squared_to(me));
        let yaw = to.map(|t| azalea::bot::direction_looking_at(me.center_bottom(), t.center_bottom()).y_rot());
        act::press(bot, (yaw, true));
        bot.wait_ticks(1).await;
    }
    Err(HOME.into())
}

/// 去一趟要帶幾把石鎬
pub const PICKS: i32 = 3;
/// 掩體：f 是開火的位置，前面 d 那邊頭的高度開一個窗；c 在旁邊，從窗外看不到。
/// 兩格都圍起來加屋頂，烈焰人的火球幾乎打不進 c，只有斜斜對著窗口的一小塊地方可以
#[derive(Debug, Clone)]
struct Nook { f: BlockPos, c: BlockPos, d: (i32, i32), walls: Vec<BlockPos> }
impl Nook { fn roofs(&self) -> [BlockPos; 2] { [self.f.up(2), self.c.up(2)] } }
fn nook(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, f: BlockPos, foe: BlockPos) -> Option<Nook> {
    let v = foe - f;
    let (a, b) = ((v.x.signum(), 0), (0, v.z.signum()));
    let ways = if v.x.abs() >= v.z.abs() { [a, b] } else { [b, a] };
    if !trek::stands(at, f) { return None; }
    ways.into_iter().filter(|&w| w != (0, 0)).find_map(|d| {
        let win = after(f, d).up(1);
        if !trek::free(at, win) || !magic::clear(at, f.center_bottom().up(1.62), foe.center_bottom().up(1.)) { return None; }
        [(d.1, d.0), (-d.1, -d.0)].into_iter().find_map(|s| {
            let c = after(f, s);
            // 只用本來就空的格子，不用挖
            if !trek::stands(at, c) { return None; }
            let around = |p: BlockPos| [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|w| after(p, w));
            // 前面的先圍
            let mut walls: Vec<BlockPos> = around(c).into_iter().filter(|&p| p != f).flat_map(|p| [p, p.up(1)]).chain(around(f).into_iter().filter(|&p| p != c).flat_map(|p| [p, p.up(1)])).filter(|&p| p != win).collect();
            walls.sort_by_key(|p| { let q = *p - f; (-(q.x * d.0 + q.z * d.1), p.y) });
            // 每一格牆都要有東西可以貼：底下是實的，或本來就是牆
            let hard = |p: BlockPos| at(p).is_some_and(|s| !s.is_collision_shape_empty());
            // 圍好以後從窗口還看得到牠，不要剛好被自己的牆擋住
            let sees = magic::clear(|p| if walls.contains(&p) || p == f.up(2) { Some(BlockKind::Cobblestone.into()) } else { at(p) }, f.center_bottom().up(1.62), foe.center_bottom().up(1.));
            (sees && walls.iter().filter(|p| p.y == f.y).all(|&p| hard(p) || hard(p.down(1)))).then(|| Nook { f, c, d, walls })
        })
    })
}
/// 要圍起來躲，退到哪裡：四面不是牆，就是底下有東西可以貼。路是空的就是現在站的就可以，6 步內都沒有是 None。不往怪物那邊退。
/// 第二個是走到以後再挖進去的那格岩壁，挖進去只有來的那面要堵。
/// 真的發生過：剛走出傳送門就看到怪物，傳送門那面不能放方塊，2 秒就回家了
/// 真的發生過：在懸崖邊看到怪物，東邊底下是空的，方塊放不上去，在地獄才 136 秒就回家了
fn ledge(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, me: BlockPos, near: &[BlockPos]) -> Option<(Vec<BlockPos>, Option<BlockPos>)> {
    let hard = |p: BlockPos| at(p).is_some_and(|s| !s.is_collision_shape_empty());
    let around = |p: BlockPos| [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|d| after(p, d));
    let gate = |p: BlockPos| at(p).is_some_and(|s| BlockKind::from(s) == BlockKind::NetherPortal);
    let fits = |p: BlockPos| around(p).into_iter().all(|q| !gate(q) && !gate(q.up(1)) && (hard(q) || hard(q.down(1))));
    // 只挖天然的岩石，挖開後其他三面、頭頂和腳下都要是實的
    let rock = |p: BlockPos| at(p).is_some_and(|s| matches!(BlockKind::from(s), BlockKind::Netherrack | BlockKind::CrimsonNylium | BlockKind::WarpedNylium | BlockKind::Blackstone | BlockKind::Basalt));
    let hole = |p: BlockPos| around(p).into_iter().find(|&c| rock(c) && rock(c.up(1)) && hard(c.down(1)) && hard(c.up(2)) && around(c).into_iter().all(|q| q == p || hard(q) && hard(q.up(1))));
    let mut from: HashMap<BlockPos, BlockPos> = HashMap::from([(me, me)]);
    let mut all = vec![(me, 0)];
    let mut n = 0;
    while n < all.len() {
        let (p, steps) = all[n];
        n += 1;
        let dig = if fits(p) { None } else { hole(p) };
        if dig.is_some() || fits(p) {
            let (mut path, mut q) = (vec![], p);
            while q != me { path.push(q); q = from[&q]; }
            path.reverse();
            return Some((path, dig));
        }
        if steps == 6 { continue; }
        for side in around(p) { for y in [0, 1, -1] {
            let q = side.up(y);
            // 往上跳頭上要空，往下走前面要空
            if !trek::stands(at, q) || y == 1 && hard(p.up(2)) || y == -1 && hard(side.up(1)) { continue; }
            if near.iter().any(|f| f.distance_squared_to(q) < f.distance_squared_to(me).min(16)) || from.contains_key(&q) { continue; }
            from.insert(q, p);
            all.push((q, steps + 1));
        } }
    }
    None
}
/// 去開箱子的路：先找整條都在牆和地板裡的，沒有才走空的地方。終點見 burrow
fn tunnel(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, me: BlockPos, c: BlockPos, foes: &[BlockPos], blocks: usize) -> Option<Vec<trek::Step>> {
    let ends = burrow(at, c);
    if ends.contains(&me) { return Some(vec![]); }
    let near = |p: BlockPos| p != me && foes.iter().any(|f| apart(*f, p) <= 4 && (f.y - p.y).abs() <= 3);
    let bare = |p: BlockPos| p != me && !ends.contains(&p) && [p, p.up(1), p.up(2)].iter().all(|&q| trek::free(at, q)) && apart(p, me) > 3;
    [true, false].into_iter().find_map(|hid| trek::plan(at, me, c.down(1), |p| ends.contains(&p), &Rules { blocks, keep: &|p| p == c, shun: &|p| near(p) || hid && bare(p), low: 6, high: trek::HIGH, soft: rubble }))
}
/// 繞開的路：走到怪物都看不到的地方，精英怪要離 24 格以上。不往牠們那邊走
fn dodge(at: impl Fn(BlockPos) -> Option<BlockState> + Copy, me: BlockPos, near: &[BlockPos], elites: &[BlockPos], blocks: usize, goal: Goal) -> Option<Vec<trek::Step>> {
    let eye = |p: BlockPos| p.center_bottom().up(1.62);
    let sum = near.iter().fold((0., 0.), |a, f| { let (x, z) = ((me.x - f.x) as f64, (me.z - f.z) as f64); let d = x.hypot(z).max(1.); (a.0 + x / d, a.1 + z / d) });
    let aim = leg(me, sum.1.atan2(sum.0).to_degrees(), 24.);
    let safe = |p: BlockPos| p != me && elites.iter().all(|e| e.distance_squared_to(p) >= 24 * 24) && near.iter().all(|&f| elites.contains(&f) || !magic::clear(at, eye(f), eye(p)) && !magic::clear(at, eye(f), p.center()));
    let shun = |p: BlockPos| p != me && near.iter().any(|f| f.distance_squared_to(p) < f.distance_squared_to(me).min(if elites.contains(f) { 14 * 14 } else { 36 }));
    trek::plan(at, me, aim, safe, &Rules { blocks, keep: &|_| false, shun: &shun, low: goal.low(), high: trek::HIGH, soft: goal.soft() })
}
/// 蓋掩體：先在 c 圍 c 的牆，再到 f 圍 f 的，最後蓋屋頂
async fn raise(bot: &Client, n: &Nook) -> Try {
    let hard = |p| -> azalea::Result<bool> { Ok(!act::block(bot, p)?.is_collision_shape_empty()) };
    for spot in [n.c, n.f, n.c, n.f] {
        if here(bot)? != spot { act::walk(bot, spot).await?; }
        act::halt(bot, spot).await?;
        for &p in &n.walls { if !hard(p)? && (p.x - spot.x).abs() + (p.z - spot.z).abs() == 1 { act::stuff(bot, p).await?; } }
        if bot.health()? < most() * 0.4 { return Err("一直被打".into()); }
        let mut left = false;
        for &p in &n.walls { left |= !hard(p)?; }
        if !left { break; }
    }
    for &p in &n.walls { if !hard(p)? { return Err("牆圍不起來".into()); } }
    if here(bot)? != n.f { act::walk(bot, n.f).await?; }
    act::halt(bot, n.f).await?;
    let [top, side] = n.roofs();
    if !hard(top)? && !act::stuff(bot, top).await? {
        // 屋頂要有東西貼：站高一格，在牆上面多放一塊，再挖下來
        act::up(bot).await?;
        let back = after(n.f, (-n.d.0, -n.d.1)).up(2);
        act::stuff(bot, back).await?;
        act::sink(bot).await?;
        if !act::stuff(bot, top).await? { return Err("屋頂蓋不起來".into()); }
    }
    if !hard(side)? {
        act::walk(bot, n.c).await?;
        act::halt(bot, n.c).await?;
        if !act::stuff(bot, side).await? { return Err("屋頂蓋不起來".into()); }
    }
    Ok(())
}
/// 該做什麼：血少就躲著補，貼近的用劍，遠的用火球，火球還沒好就躲到旁邊等
#[derive(Debug, PartialEq, Clone, Copy)]
enum Turn { Heal, Slash, Cast, Cover }
fn choose(hp: f32, most: f32, healing: bool, close: bool, seen: bool, spell: bool) -> Turn {
    if hp < most * if healing { 0.85 } else { 0.55 } { Turn::Heal } else if close { Turn::Slash } else if seen && spell { Turn::Cast } else { Turn::Cover }
}
/// 在掩體裡打，最多 5 分鐘。旁邊有生怪磚就多等一下，會一直生
async fn battle(bot: &Client, n: &Nook, camp: bool) -> Try {
    // 烈焰人的火球會點火，有抗火藥水就先喝；有力量藥水也喝
    if let Err(e) = potion::sip(bot, Plight { hot: true, tough: true, ..Default::default() }).await { println!("        {e}"); }
    let begin = Instant::now();
    let (mut last, mut healing, mut peek) = (Instant::now(), false, Instant::now());
    // 火球打不打得動烈焰人還不知道：3 次都沒掉血就改用劍
    let (mut hits, mut duds, mut kills) = (0, 0, 0);
    while begin.elapsed() < Duration::from_secs(300) {
        if bot.health()? <= 0. { return Err("死在地獄裡了".into()); }
        if !act::menace(bot, act::WARY)?.is_empty() { println!("        精英怪來了"); return Err(HOME.into()); }
        if bot.health()? <= most() * 0.25 { return Err(HOME.into()); }
        let me = here(bot)?;
        if me != n.f && me != n.c { return Err("被打出掩體了".into()); }
        let all = blazes(bot, 24.)?;
        if !all.is_empty() { last = Instant::now(); }
        if last.elapsed() > Duration::from_secs(if camp { 60 } else { 8 }) { break; }
        // 打掉幾隻、掉在地上的夠了就出去撿
        if kills >= 3 && all.is_empty() { break; }
        // 從 f 的窗口看得到誰
        let eye = n.f.center_bottom().up(1.62);
        let world = chunks(bot)?;
        let mark = all.iter().filter(|b| magic::clear(|p| world.get_block_state(p), eye, b.body)).min_by(|a, b| a.body.distance_to(eye).total_cmp(&b.body.distance_to(eye)));
        let close = mark.is_some_and(|b| b.body.distance_to(eye) < 3.2);
        let spell = magic::learned() && (hits > 0 || duds < 3);
        let does = choose(bot.health()?, most(), healing, close, mark.is_some_and(|b| b.body.distance_to(eye) < magic::FAR), spell);
        healing = does == Turn::Heal;
        match does {
            Turn::Heal => {
                if me != n.c { act::walk(bot, n.c).await?; }
                still(bot);
                if magic::switch(bot, false).await? { if bot.hunger()?.food <= 17 { act::eat(bot).await?; } act::drink(bot).await?; }
                bot.wait_ticks(10).await;
            }
            Turn::Slash => {
                if me != n.f { act::walk(bot, n.f).await?; }
                still(bot);
                let b = mark.ok_or("不見了")?;
                // 技能模式裡拿不到劍，離不開就用火球
                if magic::switch(bot, false).await? { let _ = act::fight(bot, b.at).await; }
                else if magic::charged() { magic::shoot(bot, b.body).await; }
                if !b.who.is_alive() { kills += 1; println!("        砍倒一隻，血 {:.1}", bot.health()?); }
            }
            Turn::Cast => {
                if !magic::switch(bot, true).await? { duds += 1; continue; }
                if !magic::charged() {
                    if me != n.c { act::walk(bot, n.c).await?; }
                    still(bot);
                    bot.wait_ticks(5).await;
                    continue;
                }
                if me != n.f { act::walk(bot, n.f).await?; still(bot); }
                let b = mark.ok_or("不見了")?;
                let was = b.who.health().unwrap_or(0.);
                // 走過來的時候牠會動，用現在的位置瞄
                let body = b.who.position().map_or(b.body, |p| p.up(0.9));
                magic::shoot(bot, body).await;
                bot.wait_ticks(8).await;
                let now = b.who.health().unwrap_or(0.);
                if !b.who.is_alive() { hits += 1; kills += 1; } else if now < was { hits += 1; } else { duds += 1; }
                println!("        對烈焰人放火球，{was:.1} → {now:.1}，自己血 {:.1}", bot.health()?);
                if hits == 0 && duds == 3 { println!("        火球沒有用，改用劍"); }
            }
            Turn::Cover => {
                // 躲起來牠們看不到人就會靠過來。太久沒來就露個臉
                let show = peek.elapsed() > Duration::from_secs(12);
                let to = if show { n.f } else { n.c };
                if me != to { act::walk(bot, to).await?; }
                still(bot);
                bot.wait_ticks(if show { 20 } else { 5 }).await;
                if show { peek = Instant::now(); }
            }
        }
    }
    println!("        打完了，打倒 {kills} 隻，血 {:.1}", bot.health()?);
    Ok(())
}
/// 出遠門要帶的，其他的都先放家裡
pub fn kit(k: ItemKind, goal: Goal) -> bool {
    use ItemKind::*;
    if matches!(k, EnderEye | Bow | Crossbow | Arrow | SpectralArrow) { return goal == Goal::Gate; }
    if matches!(k, GoldenBoots | GoldenHelmet) { return goal != Goal::Gate; }
    if matches!(k, DiamondPickaxe | NetheritePickaxe) { return goal == Goal::Debris; }
    matches!(k, TotemOfUndying | GoldenApple | Stick | OakPlanks | CraftingTable | Dirt | CoarseDirt | Cobblestone | CobbledDeepslate | StonePickaxe | IronPickaxe | IronSword | IronAxe | StoneAxe | FlintAndSteel | Shield | Potion | SplashPotion | PumpkinPie | Bread | BakedPotato | CookedBeef | CookedPorkchop | CookedMutton | CookedChicken)
}
/// 帶的東西夠不夠
pub fn ready(bot: &Client) -> Try {
    let picks = act::count(bot, &vec![ItemKind::StonePickaxe, ItemKind::IronPickaxe].into())?;
    if !act::strong(bot)? { return Err("沒有好的劍，不去".into()); }
    let n = trek::blocks(bot)?;
    if n < BLOCKS * 3 { return Err(format!("只有 {n} 塊土和石頭，搭橋和圍牆要 {} 塊", BLOCKS * 3).into()); }
    let food = act::count(bot, &act::food())?;
    if food < 16 { return Err(format!("只有 {food} 份食物，要 16 份").into()); }
    if picks < PICKS { return Err(format!("只有 {picks} 把石鎬，要 {PICKS} 把").into()); }
    let kit = trek::spare(bot)?;
    if kit < 12 { return Err(format!("材料只夠路上再做 {kit} 把石鎬，要 12 把").into()); }
    if !hell::shielded(bot)? { return Err("沒有盾牌".into()); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use BlockKind::*;

    /// 一隻豬布獸打得贏，一群的話要好武器才打；惡魂和蠻兵不打，血少也不打
    #[test]
    fn fights_only_what_it_can_beat() {
        let (hog, ghast, brute) = ((EntityKind::Hoglin, 40.), (EntityKind::Ghast, 10.), (EntityKind::PiglinBrute, 50.));
        let (iron, best, full) = (9.6, 44., 69.5);
        assert!(beats(&[hog], iron, full, full) && beats(&[(EntityKind::Piglin, 16.)], iron, full, full));
        assert!(!beats(&[hog; 3], iron, full, full), "三隻一起上，拿鐵劍就先躲");
        assert!(beats(&[hog; 3], best, full, full), "拿最好的武器就打");
        assert!(!beats(&[hog], iron, 40., full), "血少");
        assert!(!beats(&[hog, ghast], best, full, full) && !beats(&[brute], best, full, full) && !beats(&[], best, full, full));
        assert!(!beats(&[hog], iron, 20., 20.), "原本 20 滴血的時候不打");
        // 穿著金靴子也算裝備齊了，少盾牌就不算
        let lack = |k: &[ItemKind]| k.iter().map(|&k| (k, 4)).collect::<Vec<_>>();
        assert!(geared(&lack(&[ItemKind::IronBoots, ItemKind::Bucket]), true) && !geared(&lack(&[ItemKind::IronBoots]), false) && !geared(&lack(&[ItemKind::Shield]), true));
    }
    /// 真的發生過：豬布林在 4 格外搆不到，原地揮了三次以後整趟都不打。現在走過去，走不到就放火球，都不行就不理
    #[test]
    fn deals_with_what_it_cannot_reach() {
        use Answer::*;
        assert_eq!(answer(3., HAND, Some(0), true, 0), Hit);
        assert_eq!(answer(4., HAND, Some(2), true, 0), Near, "4 格外要走過去，不是原地揮");
        assert_eq!(answer(4., DUEL, Some(0), true, 0), Hit, "會自己走過來的就等牠");
        assert_eq!((answer(4., HAND, None, true, 0), answer(13., HAND, None, false, 0)), (Burn, Leave));
        // 從頭到尾都白費力氣：不會一直重複，最後一定是不理
        for spell in [true, false] { for path in [None, Some(0), Some(3)] {
            let (mut waste, mut did) = (0, vec![]);
            while did.last() != Some(&Leave) { let a = answer(4., HAND, path, spell, waste); waste += if a == Near { 1 } else { 3 }; did.push(a); assert!(did.len() < 12, "{did:?}"); }
            assert_eq!(did.contains(&Burn), spell, "{did:?}");
        } }
        // 不理的：走到手邊、時間到、不理以後掉了血，都要再理
        let calm = [(7, Instant::now() + Duration::from_secs(60), 85f32)];
        assert!(idle(&calm, 7, 4., 84.2) && !idle(&calm, 8, 4., 85.) && !idle(&calm, 7, 2., 85.) && !idle(&calm, 7, 4., 82.));
        assert!(!idle(&[(7, Instant::now() - Duration::from_secs(1), 85.)], 7, 4., 85.));
    }
    /// 豬布林站在高一點的地方：走上去打；站在爬不上去的柱子上、岩漿旁邊就走不到
    #[test]
    fn walks_up_to_a_monster() {
        let (me, body) = (BlockPos::new(0, 60, 0), |x: f64, y: f64| Vec3::new(x + 0.5, y + 0.97, 0.5));
        let flat = |p: BlockPos| Some(if p.y < 60 { Netherrack } else { Air }.into());
        assert_eq!(post(flat, me, body(2., 60.), Goal::Rods).unwrap().len(), 0, "已經打得到");
        let path = post(flat, me, body(6., 60.), Goal::Rods).unwrap();
        assert!((3..=5).contains(&path.len()), "{}", path.len());
        // x 2 開始高一格，x 3 開始高兩格，豬布林站在 x 5
        let steps = |p: BlockPos| Some(if p.y < 60 + (p.x - 1).clamp(0, 2) { Netherrack } else { Air }.into());
        let last = post(steps, me, body(5., 62.), Goal::Rods).unwrap().last().unwrap().to;
        assert!(last.x >= 2 && last.center_bottom().up(1.62).distance_to(body(5., 62.)) < HAND, "{last:?}");
        let pole = |p: BlockPos| Some(if p.y < 60 || p.x == 4 && p.z == 0 && p.y < 65 { Netherrack } else { Air }.into());
        assert!(post(pole, me, body(4., 65.), Goal::Rods).is_none());
        let lake = |p: BlockPos| Some(if p.y >= 60 { Air } else if p.y == 59 && p.x >= 5 { Lava } else { Netherrack }.into());
        assert!(post(lake, me, body(5., 60.), Goal::Rods).is_none_or(|p| p.last().is_none_or(|s| s.to.x < 2)), "不停在岩漿旁邊");
    }
    /// 真的發生過：19:32 在 -235 57 23 碰到頭目，繞開五次又走回去。記住牠在哪，就繞一大圈過去，不會再靠近
    #[test]
    fn walks_around_a_boss() {
        let (boss, flat) = (BlockPos::new(0, 60, 0), |p: BlockPos| Some(if p.y < 60 { Netherrack } else { Air }.into()));
        let far = |p: BlockPos| (p.distance_squared_to(boss) as f64).sqrt();
        let (from, to) = (BlockPos::new(-40, 60, 3), BlockPos::new(40, 60, 0));
        let go = |lords: &[BlockPos]| trek::plan(flat, from, to, |p| apart(p, to) <= 2, &Rules { blocks: 0, keep: &|_| true, shun: &|p| p != from && shy(lords, from, p), low: 6, high: trek::HIGH, soft: trek::soft }).unwrap();
        assert!(go(&[]).iter().any(|s| far(s.to) < 5.), "不記得就直直走過去");
        assert!(go(&[boss]).iter().all(|s| far(s.to) >= WIDE as f64));
        // 從牠旁邊 15 格開始找要塞：每一段都離牠更遠或在 32 格外，走得出去
        let (mut n, mut me, mut way) = (Notes::default(), BlockPos::new(-15, 60, 0), 0.);
        for _ in 0..8 {
            let shut = shady(&[boss], me, way);
            assert!(!shut.is_empty() && shut.len() < 16 || far(me) > 100., "{} 個方向不能走", shut.len());
            way = n.way(me, way, &shut, true).unwrap();
            let was = far(me).min(WIDE as f64);
            for k in 1..=6 { assert!(far(leg(me, way, k as f64 * 5.)) >= was - 0.5, "往 {way} 度走近了"); }
            me = leg(me, way, 30.);
            n.mark(me, 3);
        }
        assert!(far(me) > 60., "還在附近：{me:?}");
        // 四面都是精英怪，shady 全部關起來也還能照原本的挑
        let ring = [(-10, 0), (10, 0), (0, -10), (0, 10)].map(|(x, z)| BlockPos::new(x, 60, z));
        assert_eq!(shady(&ring, boss, 0.).len(), 16);
    }
    /// 同一個地方躲兩次就換方向，不會一直往同一邊走
    #[test]
    fn turns_away_after_hiding_twice() {
        let (mut stops, mut shut, n) = (vec![], vec![], Notes::default());
        let (me, mut way, mut ways) = (BlockPos::new(-50, 52, -18), 0., vec![]);
        for k in 0..12 {
            way = n.way(me, way, &shut, true).unwrap();
            ways.push(way as i32);
            if again(&mut stops, me.east(k % 3)) { shut.push((me, way)); }
        }
        let all: HashSet<i32> = ways.iter().copied().collect();
        assert!(all.len() == 6 && ways.windows(3).all(|w| w[0] != w[2]), "{ways:?}");
        assert!(!again(&mut stops, me.east(30)), "別的地方重新算");
    }
    /// 旁邊有岩漿湖或懸崖就不近身打；藏在石頭裡的岩漿和矮矮的坡不算
    #[test]
    fn keeps_off_lava_when_fighting() {
        let me = BlockPos::new(0, 60, 0);
        let land = |lake: bool, x: i32| move |p: BlockPos| Some(if p.y < 60 && !(p.x == x && p.y == if lake { 59 } else { 57 }) { Netherrack } else if p.y < 60 { Lava } else { Air }.into());
        assert!(risky(land(true, 3), me) && !risky(land(true, 5), me), "3 格內才算");
        assert!(!risky(land(false, 1), me), "藏在底下的不算");
        // 東邊 2 格外是懸崖，底下 deep 格是地
        let cliff = |deep: i32, floor: BlockKind| move |p: BlockPos| Some(if p.y < if p.x >= 2 { 60 - deep } else { 60 } { if p.x >= 2 { floor } else { Netherrack } } else { Air }.into());
        assert!(!risky(cliff(5, Netherrack), me) && risky(cliff(5, Lava), me) && risky(cliff(20, Netherrack), me));
        let wall = |p: BlockPos| Some(if p.y < 60 || p.x == 1 { Netherrack } else { Air }.into());
        assert!(!risky(wall, me), "牆不算");
    }
    /// 站在懸崖邊要退到裡面才圍得起來，不往怪物那邊退
    #[test]
    fn steps_back_from_the_edge() {
        let floor = |p: BlockPos| Some(if p.y < 60 && p.x <= 0 { Netherrack } else { Air }.into());
        let me = BlockPos::new(0, 60, 0);
        assert_eq!(ledge(floor, me.west(1), &[]), Some((vec![], None)), "圍得起來就不用動");
        assert_eq!(ledge(floor, me, &[]), Some((vec![me.west(1)], None)));
        assert!(ledge(floor, me, &[me.west(3)]).is_none_or(|p| !p.0.contains(&me.west(1))), "怪物在那邊");
        // 一格寬的橋上，要退回 2 步外的地面
        let bridge = |p: BlockPos| Some(if p.y == 59 && (p.z == 0 || p.x <= -2) { Netherrack } else { Air }.into());
        assert_eq!(ledge(bridge, me, &[]), Some((vec![me.west(1), me.west(2)], None)));
        let pole = |p: BlockPos| Some(if p == me.down(1) { Netherrack } else { Air }.into());
        assert_eq!(ledge(pole, me, &[]), None);
        // 真的發生過的：南邊是傳送門，東邊是岩壁，就挖進去；沒有岩壁就走遠一步
        let gate = |wall: bool| move |p: BlockPos| Some(if p.z == 1 && p.x.abs() <= 1 && p.y >= 60 && p.y < 63 { NetherPortal } else if p.y < 60 || wall && p.x >= 1 { Netherrack } else { Air }.into());
        let (path, hole) = ledge(gate(true), me, &[me.north(12)]).unwrap();
        assert!(!path.is_empty() || hole.is_some(), "傳送門旁邊圍不起來");
        let (path, _) = ledge(gate(false), me, &[me.north(12)]).unwrap();
        assert!(!path.is_empty(), "平地上要離開傳送門旁邊");
        // 岩壁裡的小房間，一面是傳送門，三面是石頭：只能挖進去
        let room = |p: BlockPos| Some(if p == me || p == me.up(1) { Air } else if p == me.south(1) || p == me.south(1).up(1) { NetherPortal } else { Netherrack }.into());
        let (path, hole) = ledge(room, me, &[]).unwrap();
        assert!(path.is_empty() && hole.is_some_and(|c| c.y == me.y && c != me.south(1)));
    }
    /// 平台上的掩體：圍好以後 c 完全看不到外面，f 只看得到前面；怪物走不進來
    #[test]
    fn the_nook_hides_and_shoots() {
        let floor = |p: BlockPos| Some(if p.y < 60 { NetherBricks } else { Air }.into());
        let f = BlockPos::new(0, 60, 0);
        for foe in [(10, 62, 3), (-9, 61, 0), (2, 63, 12), (-3, 60, -8)].map(|(x, y, z)| BlockPos::new(x, y, z)) {
            let n = nook(floor, f, foe).unwrap();
            assert_eq!(n.walls.len(), 11);
            let put: HashSet<BlockPos> = n.walls.iter().copied().chain(n.roofs()).collect();
            let at = |p: BlockPos| if put.contains(&p) { Some(Cobblestone.into()) } else { floor(p) };
            let eye = |p: BlockPos| p.center_bottom().up(1.62);
            let mark = foe.center_bottom().up(1.);
            assert!(magic::clear(at, eye(n.f), mark), "{foe:?} 從窗口看不到");
            // 從外面幾乎都打不到 c 裡的人，只有斜斜對著窗口的幾格
            let mut leaks = vec![];
            for x in -12..=12 { for y in 58..=70 { for z in -12..=12 {
                let p = BlockPos::new(x, y, z);
                if at(p) == Some(Air.into()) && apart(p, n.f) > 3 && p != n.c { for h in [0.3, 0.9, 1.6] {
                    // 火球有 0.3 格寬，兩邊都過得去才打得到。只看一條線的話，45 度會從兩塊牆的角縫穿過去
                    let hit = [(0.15, 0.15), (0.15, -0.15), (-0.15, 0.15), (-0.15, -0.15)].iter().all(|&(a, b)| { let o = Vec3::new(a, 0., b); magic::clear(at, p.center() + o, n.c.center_bottom().up(h) + o) });
                    if hit { leaks.push((p, h)); }
                } }
            } } }
            assert!(leaks.len() < 200, "{} 格打得到 c", leaks.len());
            // 兩格高的走不進來
            let mut todo = vec![n.f];
            let mut seen = HashSet::from([n.f]);
            while let Some(p) = todo.pop() { for w in [(1, 0), (-1, 0), (0, 1), (0, -1)] { let q = after(p, w); if trek::free(at, q) && trek::free(at, q.up(1)) && seen.insert(q) { todo.push(q); } } }
            assert_eq!(seen, HashSet::from([n.f, n.c]));
        }
    }
    /// 照 raise 的順序，每一塊都要從站的地方點得到
    #[test]
    fn every_block_of_the_nook_can_be_placed() {
        for d in [(6, 0), (-6, 0), (0, 6), (0, -6)] {
            let (_keep, chunks) = act::tests::flat(&[]);
            let f = BlockPos::new(8, 70, 8);
            let n = nook(|p| chunks.get_block_state(p), f, after(f, d)).unwrap();
            let put = |spot: BlockPos, up: f64, p: BlockPos| {
                let got = act::grip(&chunks, spot.center_bottom().up(up + 1.62), 4.5, p).is_some();
                if got { chunks.set_block_state(p, Cobblestone.into()); }
                got
            };
            for spot in [n.c, n.f] { for &p in &n.walls { if (p.x - spot.x).abs() + (p.z - spot.z).abs() == 1 { assert!(put(spot, 0., p), "從 {spot:?} 放不到 {p:?}"); } } }
            let [top, side] = n.roofs();
            assert!(!put(n.f, 0., top), "沒東西貼，要先站高");
            assert!(put(n.f, 1., after(n.f, (-n.d.0, -n.d.1)).up(2)));
            assert!(put(n.f, 0., top) && put(n.c, 0., side));
        }
    }
    /// 旁邊是懸崖、頭上有岩漿、看不到怪物，都不蓋
    #[test]
    fn picks_a_good_spot_for_the_nook() {
        let foe = BlockPos::new(10, 61, 0);
        let f = BlockPos::new(0, 60, 0);
        let on = |put: HashMap<BlockPos, BlockKind>, wide: i32| move |p: BlockPos| Some(put.get(&p).copied().unwrap_or(if p.y < 60 && p.z.abs() <= wide { NetherBricks } else { Air }).into());
        let empty = on(HashMap::new(), 5);
        assert!(nook(&empty, f, foe).is_some());
        let thin = on(HashMap::new(), 0);
        assert!(nook(&thin, f, foe).is_none(), "一格寬的橋上圍不了");
        let hot = on(HashMap::from([(f.up(3), Lava)]), 5);
        assert!(nook(&hot, f, foe).is_none());
        let wall: HashMap<_, _> = (-9..=9).flat_map(|z| (60..70).map(move |y| (BlockPos::new(5, y, z), Netherrack))).collect();
        assert!(nook(&on(wall, 5), f, foe).is_none());
    }
    /// 真的發生過：懸崖邊圍不起來就回家。現在有路就走到看不到牠們的地方；沒有路才回家
    #[test]
    fn slips_away_when_it_cannot_wall_in() {
        let me = BlockPos::new(0, 60, 0);
        let foe = BlockPos::new(10, 60, 0);
        // 平台，西邊 8 格有一道牆，南北都是懸崖
        let open = |p: BlockPos| Some(if p.y < 60 && p.x >= -16 && p.z.abs() <= 6 || p.x == -8 && p.z.abs() <= 3 && (60..64).contains(&p.y) { Netherrack } else { Air }.into());
        let path = dodge(open, me, &[foe], &[], 0, Goal::Rods).unwrap();
        let last = path.last().unwrap().to;
        assert!(!magic::clear(open, foe.center_bottom().up(1.62), last.center_bottom().up(1.62)) && path.iter().all(|s| s.to.x < 6), "{last:?}");
        // 精英怪隔著牆也要離 24 格
        let wide = |p: BlockPos| Some(if p.y < 60 { Netherrack } else { Air }.into());
        let elite = BlockPos::new(16, 60, 0);
        let path = dodge(wide, me, &[elite], &[elite], 0, Goal::Rods).unwrap();
        assert!(path.last().unwrap().to.distance_squared_to(elite) >= 24 * 24 && path.iter().all(|s| s.to.distance_squared_to(elite) >= 14 * 14));
        // 站在小平台上沒有方塊，就沒有路
        let islet = |p: BlockPos| Some(if p.y == 59 && p.x.abs() <= 1 && p.z.abs() <= 1 { NetherBricks } else { Air }.into());
        assert!(dodge(islet, me, &[foe], &[], 0, Goal::Rods).is_none());
    }
    /// 血少先補，補到夠才出來；貼近的用劍；火球沒用就躲著等牠靠過來
    #[test]
    fn heals_before_fighting() {
        assert_eq!(choose(14., 31., false, true, true, true), Turn::Heal);
        assert_eq!(choose(22., 31., true, true, true, true), Turn::Heal);
        assert_eq!(choose(22., 31., false, true, true, true), Turn::Slash);
        assert_eq!(choose(30., 31., true, false, true, true), Turn::Cast);
        assert_eq!(choose(30., 31., false, false, true, false), Turn::Cover);
        assert_eq!(choose(30., 31., false, false, false, true), Turn::Cover);
    }
    /// 沒看過的方向優先，不通的不去；走很多段不會一直繞同一圈
    #[test]
    fn searches_new_places() {
        let mut n = Notes::default();
        let (mut me, mut way) = (BlockPos::new(0, 60, 0), 0.);
        n.mark(me, 3);
        for _ in 0..40 { way = n.way(me, way, &[], false).unwrap(); me = leg(me, way, 30.); n.mark(me, 3); }
        assert!(n.seen.len() > 400, "40 段只看了 {} 個區塊", n.seen.len());
        let all: Vec<_> = (0..16).map(|k| (me, k as f64 * 22.5)).collect();
        assert!(n.way(me, 0., &all, false).is_none());
        assert!(n.way(me, 0., &all[1..], false).is_some_and(|w| w == 0.));
        n.add(&[BlockPos::new(0, 70, 0), BlockPos::new(1, 70, 0), BlockPos::new(20, 70, 0)]);
        assert_eq!(n.tops.len(), 2);
        n.been.push(BlockPos::new(2, 70, 0));
        assert_eq!(n.next(BlockPos::new(0, 70, 0)), Some(BlockPos::new(20, 70, 0)));
    }
    /// 照原版的間隔排要塞和堡壘遺跡（每 27×27 個區塊一個，四成是要塞），從傳送門出發找。
    /// 走多快是 2026-12-28 伺服器上那趟量的，一秒 0.96 格；沒有怪物、也沒有地形會擋住視線，所以真的會比較低
    #[test]
    fn finds_a_fortress_in_an_hour() {
        struct R(u64); impl R { fn f(&mut self) -> f64 { self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15); let mut z = self.0; z = (z ^ z >> 30).wrapping_mul(0xBF58476D1CE4E5B9); z = (z ^ z >> 27).wrapping_mul(0x94D049BB133111EB); z ^= z >> 31; (z >> 11) as f64 / (1u64 << 53) as f64 } }
        // 要塞是四條 30 到 100 格的手臂
        let land = |seed: u64| { let (mut r, mut forts, mut ruins) = (R(seed * 7919 + 13), vec![], vec![]); for zx in -8..=8 { for zz in -8..=8 {
            let c = BlockPos::new((zx * 27 + (r.f() * 23.) as i32) * 16 + 8, 60, (zz * 27 + (r.f() * 23.) as i32) * 16 + 8);
            if r.f() < 0.4 { for d in [(1, 0), (-1, 0), (0, 1), (0, -1)] { let long = 30 + (r.f() * 70.) as i32; for n in (0..=long).step_by(10) { forts.push(c + BlockPos::new(d.0 * n, 0, d.1 * n)); } } } else { ruins.push(c); }
        } } (forts, ruins) };
        let gate = BlockPos::new(-49, 52, -13);
        let flat = |a: BlockPos, b: BlockPos| ((a.x - b.x) as f64).hypot((a.z - b.z) as f64);
        // 回傳每趟結束時一共有幾成找到了。risk 是平均幾秒會碰到一次非回家不可的
        let run = |mins: f64, risk: f64, loot: bool| -> Vec<usize> {
            let all = act::tests::share(240, |i| {
                let (forts, ruins) = land(i as u64);
                let (forts, ruins) = if loot { (ruins, forts) } else { (forts, ruins) };
                let (mut r, mut n) = (R(i as u64 * 31 + 5), Notes::default());
                for t in 0..4 {
                    let (mut me, mut way, mut shut, mut clock) = (gate, 0., vec![], 0.);
                    let end = (mins * 60.).min(-risk * r.f().max(1e-9).ln());
                    while clock < end {
                        let Some(w) = n.way(me, way, &shut, true) else { shut.clear(); clock += 5.; continue };
                        way = w;
                        if r.f() < 0.15 { shut.push((me, w)); clock += 20.; continue; }
                        for _ in 0..3 {
                            (me, clock) = (leg(me, w, 10.), clock + 10. / 0.96);
                            if forts.iter().any(|&f| flat(f, me) < 48.) { return Some(t); }
                            for &b in ruins.iter().filter(|&&b| flat(b, me) < 48.) { n.ruin(b); }
                        }
                        n.mark(me, 3);
                    }
                }
                None
            });
            (0..4).map(|t| all.iter().filter(|a| a.is_some_and(|x| x <= t)).count() * 100 / all.len()).collect()
        };
        for (mins, risk) in [(15., f64::INFINITY), (60., f64::INFINITY), (15., 198.), (60., 198.), (15., 990.), (60., 990.)] { let got = run(mins, risk, false); println!("找要塞 {mins} 分鐘、平均 {risk} 秒要回家一次：第 1 到 4 趟一共 {got:?}%"); if mins == 60. && risk.is_infinite() { assert!(got[0] >= 65 && got[1] >= 85, "{got:?}"); } }
        for risk in [f64::INFINITY, 990.] { println!("找堡壘遺跡 60 分鐘、平均 {risk} 秒要回家一次：第 1 到 4 趟一共 {:?}%", run(60., risk, true)); }
    }
    /// 箱子旁邊低一格挖得過去；圍好以後房間裡哪裡都看不到她，箱子還是開得了、點得到。只開堡壘遺跡自己的箱子
    #[test]
    fn opens_chests_out_of_sight() {
        let brick = PolishedBlackstoneBricks;
        for c in [BlockPos::new(3, 60, 0), BlockPos::new(-4, 60, 4), BlockPos::new(0, 60, -3), BlockPos::new(4, 60, 4)] {
            // 9×9 的房間，地板兩層磚，外面都是地獄岩，她從外面 20 格來
            let room = move |put: HashMap<BlockPos, BlockKind>| move |p: BlockPos| Some(BlockState::from(put.get(&p).copied().unwrap_or(if p == c { Chest } else if p.x.abs() <= 4 && p.z.abs() <= 4 && (60..64).contains(&p.y) || p == BlockPos::new(20, 60, 0) || p == BlockPos::new(20, 61, 0) { Air } else if p.x.abs() <= 5 && p.z.abs() <= 5 && (58..65).contains(&p.y) { brick } else { Netherrack })));
            let at = room(HashMap::new());
            assert!(natural(&at, c));
            assert!(!natural(room(HashMap::from([(BlockPos::new(1, 60, 1), OakPlanks)])), c), "旁邊有人蓋的東西就是別人的");
            assert!(burrow(&room(HashMap::from([(c.up(1), Netherrack)])), c).is_empty(), "上面壓著的打不開");
            let path = tunnel(&at, BlockPos::new(20, 60, 0), c, &[], 64).unwrap();
            let m = path.last().unwrap().to;
            assert!(burrow(&at, c).contains(&m) && m.y == 59 && path.iter().all(|s| !s.dig.contains(&c)), "{m:?}");
            assert!(path[..path.len() - 1].iter().all(|s| !(s.to.x.abs() <= 4 && s.to.z.abs() <= 4 && s.to.y >= 60)), "整條都在牆和地板裡");
            // 照 shell 圍好：四面的腳和頭，還有頭頂
            let mut put: HashMap<BlockPos, BlockKind> = path.iter().flat_map(|s| s.dig.clone()).map(|p| (p, Air)).collect();
            for d in [(1, 0), (-1, 0), (0, 1), (0, -1)] { for y in 0..2 { let q = after(m, d).up(y); if q != c { put.insert(q, Cobblestone); } } }
            put.insert(m.up(2), Cobblestone);
            for q in beside(m, c) { if trek::free(&at, q) { put.insert(q, Cobblestone); } }
            let done = room(put);
            let eye = m.center_bottom().up(1.62);
            for x in -4..=4 { for z in -4..=4 { for h in [0.9, 1.62, 1.79] {
                let q = BlockPos::new(x, 60, z);
                if q == m.up(1) || !trek::free(&done, q) || !trek::free(&done, q.up(1)) { continue; }
                let to = q.center_bottom() + Vec3::new(0.11, h, 0.04); // 不要剛好從牆角的線上穿過去
                let sees = peeps(&done, eye, to, c);
                assert!(!sees || apart(q, c) <= 2, "箱子 {c:?} 人 {m:?} 站在 {q:?} 高 {h} 看得到她");
            } } }
            assert!((c.center() - eye).length() < 3. && done(c.up(1)).unwrap().is_air());
        }
    }
    /// 要塞被牆擋住就不知道，拆掉牆才看得到
    #[test]
    fn sees_only_what_is_in_sight() {
        use azalea::world::{Chunk, PartialChunkStorage};
        let (mut near, mut chunks) = (PartialChunkStorage::default(), ChunkStorage::default());
        near.set(&ChunkPos::new(0, 0), Some(Chunk::default()), &mut chunks);
        for y in 60..64 { for z in 0..16 { chunks.set_block_state(BlockPos::new(14, y, z), NetherBricks.into()); chunks.set_block_state(BlockPos::new(8, y, z), Netherrack.into()); } }
        for x in 0..16 { for z in 0..16 { for y in [59, 64] { chunks.set_block_state(BlockPos::new(x, y, z), Netherrack.into()); } } }
        let eye = Vec3::new(2.5, 61.62, 8.5);
        assert!(spy(&chunks, eye, 20..120, |k| k == NetherBricks).is_empty());
        for y in 60..64 { chunks.set_block_state(BlockPos::new(8, y, 8), Air.into()); }
        assert!(!spy(&chunks, eye, 20..120, |k| k == NetherBricks).is_empty());
    }
}
