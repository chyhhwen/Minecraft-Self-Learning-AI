//! 身上有抽獎鑰匙，就到自己領地裡的抽獎箱前面用掉。
//! 鑰匙和箱子看伺服器材質包的外型認：foilarpg:crate/king_key 開的是 foilarpg:crate/king。
//! 拿著鑰匙對箱子點右鍵才是抽，左鍵只是看有什麼獎品。不花金幣，別人領地裡的箱子不碰
use crate::{act::{self, Try}, claim, menu, see::{self, Fence}};
use azalea::ecs::query::With;
use azalea::entity::{Position, metadata::{ItemDisplay, ItemDisplayItemStack}};
use azalea::physics::collision::BlockWithShape;
use azalea::registry::{builtin::BlockKind, item::{ItemComponentsExt, ItemStack, components::{ItemModel, ItemName}}};
use azalea::{BlockPos, Vec3, WalkDirection, prelude::*, world::ChunkStorage};
use std::{collections::BTreeMap, sync::{Mutex, atomic::Ordering::Relaxed}};

/// 背包至少空幾格才抽。滿的時候外掛不給抽，獎品也沒地方放
const SPACE: usize = 4;
/// 抽一次最多等幾 tick，轉盤要轉好幾秒
const SPIN: usize = 600;
/// 這麼多 tick 畫面和背包都沒變，就是轉完了，或根本沒反應
const REST: usize = 60;
/// 一趟最多抽幾次
const PULLS: usize = 20;
/// 人跟箱子的高低最多差幾格才走過去
const DEEP: i32 = 12;
/// 沒抽成的那一種，過幾 tick 再試
const AGAIN: u32 = 6000;
/// 沒抽成的：哪一種、第幾 tick 以後再試
static BAD: Mutex<Vec<(String, u32)>> = Mutex::new(vec![]);

/// 這個外型是鑰匙的話，開哪一種箱子
fn opens(model: &str) -> Option<&str> { model.split_once(":crate/")?.1.strip_suffix("_key") }
/// 這個外型是抽獎箱的話，是哪一種
fn kind(model: &str) -> Option<&str> { Some(model.split_once(":crate/")?.1).filter(|k| !k.ends_with("_key")) }
fn model(i: &ItemStack) -> Option<String> { i.get_component::<ItemModel>().map(|m| m.resource_location.to_string()) }
/// 這個東西是抽獎鑰匙的話，開哪一種箱子
fn key(i: &ItemStack) -> Option<String> { if i.is_present() { model(i).and_then(|m| opens(&m).map(String::from)) } else { None } }
/// 東西叫什麼
fn called(i: &ItemStack) -> String { menu::title(i).or_else(|| i.get_component::<ItemName>().map(|n| n.name.to_string())).unwrap_or(i.kind().to_str().trim_start_matches("minecraft:").into()) }

/// 背包裡的鑰匙：在哪一格、開哪一種、幾把
fn keys(bot: &Client) -> azalea::Result<Vec<(usize, String, i32)>> {
    let menu = bot.menu()?;
    Ok(menu.player_slots_range().filter_map(|n| { let i = menu.slot(n)?; Some((n, key(i)?, i.count())) }).collect())
}
fn left(bot: &Client, what: &str) -> azalea::Result<i32> { Ok(keys(bot)?.iter().filter(|k| k.1 == what).map(|k| k.2).sum()) }

/// 自己領地裡看得到的抽獎箱：哪一種、在哪一格。外掛把箱子的樣子浮在方塊上
fn crates(bot: &Client) -> azalea::Result<Vec<(String, BlockPos)>> {
    let land = claim::load();
    let mut all = vec![];
    for e in see::near::<With<ItemDisplay>>(bot)? {
        let Ok((p, Some(m))) = e.query_self::<(&Position, &ItemDisplayItemStack), _>(|(p, item)| (**p, model(&item.0))) else { continue };
        let Some(k) = kind(&m) else { continue };
        let at = BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
        // 樣子可能浮在箱子上面一格
        let at = if act::block(bot, at).is_ok_and(|s| s.is_air()) { at.down(1) } else { at };
        if land.iter().any(|a| claim::has(a, (at.x, at.y, at.z))) { all.push((k.to_string(), at)); }
    }
    Ok(all)
}
/// 這把鑰匙在家裡用得到，不要收進箱子。看不到抽獎箱的時候先當成用得到
pub fn needed(bot: &Client, i: &ItemStack) -> azalea::Result<bool> {
    let Some(k) = key(i) else { return Ok(false) };
    let all = crates(bot)?;
    Ok(all.is_empty() || all.iter().any(|c| c.0 == k))
}
/// 現在抽得了哪一種、箱子在哪：身上有鑰匙，看得到同一種箱子，背包也有空
fn next(bot: &Client) -> azalea::Result<Option<(String, BlockPos)>> {
    let mut have = keys(bot)?;
    let now = crate::TICKS.load(Relaxed);
    { let mut bad = BAD.lock().unwrap(); bad.retain(|b| b.1 > now); have.retain(|k| !bad.iter().any(|b| b.0 == k.1)); }
    if have.is_empty() || act::room(bot)? < SPACE { return Ok(None); }
    // 在地底也看得到地面上的箱子，但是走不過去
    let (all, me) = (crates(bot)?, see::block_at(bot.position()?));
    Ok(have.into_iter().find_map(|(_, k, _)| all.iter().find(|c| c.0 == k && (c.1.y - me.y).abs() <= DEEP).cloned()))
}
pub fn ready(bot: &Client) -> azalea::Result<bool> { Ok(next(bot)?.is_some()) }

/// 站在哪裡點得到 at：站得住、看得到，離 me 近的先。田的泥土不是完整一塊，不會站上去；也不站到箱子上面
fn stands(chunks: &ChunkStorage, at: BlockPos, me: BlockPos, reach: f64) -> Vec<BlockPos> {
    let open = |p: BlockPos| chunks.get_block_state(p).is_some_and(|s| see::solid(s).is_none() && !crate::go::wet(s));
    let mut all: Vec<BlockPos> = (-3..=3).flat_map(|x| (-1..=1).flat_map(move |y| (-3..=3).map(move |z| at + BlockPos::new(x, y, z))))
        .filter(|&p| open(p) && open(p.up(1)) && p.down(1) != at && chunks.get_block_state(p.down(1)).is_some_and(|s| s.is_collision_shape_full() && BlockKind::from(s) != BlockKind::Barrier))
        .filter(|p| act::sight(chunks, p.center_bottom().up(1.62), reach, at, false).is_some()).collect();
    all.sort_by_key(|p| p.distance_squared_to(me));
    all
}
/// 走到點得到 at 的地方，回傳要看哪一點
async fn reach(bot: &Client, fence: &Fence, at: BlockPos) -> Try<Vec3> {
    if act::aim(bot, at, false)?.is_none() {
        let (me, far) = (see::block_at(bot.position()?), bot.attributes()?.block_interaction_range.calculate() - 0.15);
        let spots = { let world = bot.world()?; let world = world.read(); stands(&world.chunks, at, me, far) };
        if spots.is_empty() { return Err("抽獎箱旁邊沒有地方站".into()); }
        for p in spots.into_iter().take(4) { if crate::build::near(bot, fence, p).await.is_ok() { break; } }
    }
    bot.walk(WalkDirection::None);
    Ok(act::aim(bot, at, false)?.ok_or("走不到抽獎箱前面")?)
}

/// 背包裡每種東西有幾個
type Goods = BTreeMap<String, i32>;
fn goods(bot: &Client) -> azalea::Result<Goods> {
    let (menu, mut all) = (bot.menu()?, Goods::new());
    for i in menu.player_slots_range().filter_map(|n| menu.slot(n).filter(|i| i.is_present())) { *all.entry(called(i)).or_default() += i.count(); }
    Ok(all)
}
/// 多了什麼
fn more(before: &Goods, now: &Goods) -> Vec<String> {
    now.iter().filter_map(|(k, n)| { let d = n - before.get(k).copied().unwrap_or(0); (d > 0).then(|| if d > 1 { format!("{k} ×{d}") } else { k.clone() }) }).collect()
}

/// 等它轉完。開了什麼畫面會印出來，停在那裡不動的話連裡面的字也印，才知道是不是要自己挑
async fn spin(bot: &Client) -> azalea::Result<()> {
    let (mut last, mut still, mut title) = (vec![], 0, String::new());
    for _ in 0..SPIN {
        bot.wait_ticks(1).await;
        let (open, now) = (bot.get_container()?, bot.menu()?.slots().to_vec());
        (still, last) = if now == last { (still + 1, last) } else { (0, now) };
        let shown = if open.id() == 0 { String::new() } else { open.title().ok().flatten().map_or("沒有標題".into(), |t| t.to_string()) };
        if shown != title && !shown.is_empty() { println!("        開了「{shown}」"); }
        title = shown;
        if still < REST { continue; }
        if !title.is_empty() { for (n, i) in last[..last.len().saturating_sub(36)].iter().enumerate().filter(|i| i.1.is_present()) { println!("          {n}：{}", menu::words(i)); } }
        break;
    }
    if let Ok(open) = bot.get_container() && open.id() != 0 { open.send_close(); bot.wait_ticks(10).await; }
    Ok(())
}
/// 用一把 what 的鑰匙抽 at 的箱子。回傳鑰匙的名字和抽到什麼
async fn pull(bot: &Client, fence: &Fence, what: &str, at: BlockPos) -> Try<(String, Vec<String>)> {
    crate::home::guard(bot).await?;
    let point = reach(bot, fence, at).await?;
    let slot = keys(bot)?.into_iter().find(|k| k.1 == what).ok_or("鑰匙不見了")?.0;
    act::grab(bot, slot, *bot.menu()?.hotbar_slots_range().start())?;
    bot.wait_ticks(5).await;
    let held = bot.get_held_item()?;
    if key(&held).as_deref() != Some(what) { return Err("鑰匙拿不到手上".into()); }
    let (had, before) = (left(bot, what)?, goods(bot)?);
    act::face(bot, point).await?;
    claim::listen();
    bot.block_interact(at);
    let did = spin(bot).await;
    for l in claim::heard() { println!("          伺服器：{l}"); }
    did?;
    if left(bot, what)? >= had { return Err(format!("點了箱子，{}沒有用掉", called(&held)).into()); }
    Ok((called(&held), more(&before, &goods(bot)?)))
}
/// 把身上的鑰匙用掉，回傳抽了幾次
pub async fn draw(bot: &Client, fence: &Fence) -> Try<usize> {
    let mut did = 0;
    while did < PULLS && let Some((what, at)) = next(bot)? {
        crate::mood::topic("抽獎", 0);
        println!("        拿鑰匙去抽 {} {} {} 的 {what} 箱（{}）", at.x, at.y, at.z, BlockKind::from(act::block(bot, at)?).to_str());
        match pull(bot, fence, &what, at).await {
            Ok((name, got)) => {
                did += 1;
                let got = if got.is_empty() { "背包裡沒有多東西".into() } else { got.join("、") };
                println!("        用掉一把{name}：{got}");
                crate::trace::mark(&format!("抽獎：{got}"));
                crate::mood::tell(bot, format!("我用鑰匙抽獎，{}", got.chars().take(40).collect::<String>()));
            }
            Err(e) => { println!("        沒抽成：{e}"); BAD.lock().unwrap().push((what, crate::TICKS.load(Relaxed) + AGAIN)); }
        }
    }
    Ok(did)
}
/// 沒有鑰匙也走到最近的抽獎箱點一下，看走不走得到、伺服器怎麼說。有鑰匙就真的抽
pub async fn probe(bot: &Client, fence: &Fence) -> Try {
    let all = crates(bot)?;
    for (k, p) in &all { println!("  {k} 在 {} {} {}：{}", p.x, p.y, p.z, BlockKind::from(act::block(bot, *p)?).to_str()); }
    println!("  身上的鑰匙：{:?}", keys(bot)?);
    if ready(bot)? { println!("  抽了 {} 次", draw(bot, fence).await?); return Ok(()); }
    let at = all.first().ok_or("領地裡看不到抽獎箱")?.1;
    let point = reach(bot, fence, at).await?;
    act::empty(bot);
    act::face(bot, point).await?;
    claim::listen();
    bot.block_interact(at);
    spin(bot).await?;
    for l in claim::heard() { println!("  伺服器：{l}"); }
    Ok(())
}
/// 伺服器說到鑰匙或抽獎就印出來，才知道鑰匙是怎麼來的。同一句只印一次
pub fn hear(line: &str) {
    static SAID: Mutex<Vec<String>> = Mutex::new(vec![]);
    if !["鑰匙", "抽獎", "寶箱"].iter().any(|w| line.contains(w)) { return; }
    let mut said = SAID.lock().unwrap();
    if said.len() >= 40 || said.iter().any(|s| s == line) { return; }
    println!("        伺服器說：{line}");
    said.push(line.into());
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 真伺服器材質包裡的名字
    #[test]
    fn matches_the_key_to_its_crate() {
        for k in ["traveler", "hunter", "knight", "king", "astral", "doomsday"] {
            let (this, that) = (format!("foilarpg:crate/{k}_key"), format!("foilarpg:crate/{k}"));
            assert_eq!((opens(&this), kind(&this)), (Some(k), None));
            assert_eq!((opens(&that), kind(&that)), (None, Some(k)));
        }
        // 名字很像，但不是抽獎的：飾品的鑰匙、城市的房間鑰匙和補給箱、原版的絆線鉤
        for m in ["foilarpg:accessory/warden_iron_key", "citygen:key_vault", "citygen:supply_crate", "foilarpg:card/crate", "minecraft:tripwire_hook"] { assert_eq!((opens(m), kind(m)), (None, None), "{m}"); }
    }
    /// 站的地方要看得到箱子，不站在田上，也不站在箱子上
    #[test]
    fn stands_where_it_can_see_the_crate() {
        use azalea::{core::position::ChunkPos, world::{Chunk, PartialChunkStorage}};
        let (mut near, mut chunks) = (PartialChunkStorage::new(8), ChunkStorage::default());
        near.set(&ChunkPos::new(0, 0), Some(Chunk::default()), &mut chunks);
        let at = BlockPos::new(8, 70, 8);
        for x in 0..16 { for z in 0..16 { chunks.set_block_state(BlockPos::new(x, 69, z), if z == 6 { BlockKind::Farmland } else { BlockKind::GrassBlock }.into()); } }
        chunks.set_block_state(at, BlockKind::Barrier.into());
        // 南邊隔一格是兩格高的牆，牆後面看不到
        for x in 0..16 { for y in 70..72 { chunks.set_block_state(BlockPos::new(x, y, 10), BlockKind::Stone.into()); } }
        let all = stands(&chunks, at, BlockPos::new(8, 70, 2), 4.35);
        assert_eq!(all[0], BlockPos::new(8, 70, 5), "離人最近的先");
        assert!(all.iter().all(|p| p.y == 70 && p.z != 6 && p.z < 10 && *p != at), "{all:?}");
        assert!(all.contains(&BlockPos::new(8, 70, 9)), "箱子和牆中間那一排也站得了");
    }
    /// 存下來的真地形：從家門口走得到每一個抽獎箱，也點得到。NOW=檔案 cargo test recorded_land
    #[test]
    fn recorded_land_reaches_the_crates() {
        let Some((_near, chunks, by)) = crate::build::recorded() else { return };
        let at = |p: BlockPos| chunks.get_block_state(p);
        let all: Vec<BlockPos> = (0..88).flat_map(|x| (60..72).flat_map(move |y| (0..88).map(move |z| BlockPos::new(x, y, z)))).filter(|&p| at(p).is_some_and(|s| BlockKind::from(s) == BlockKind::Barrier)).collect();
        let (start, doors) = (crate::build::door().unwrap().south(2) - by, crate::build::wickets().into_iter().map(|p| p - by).collect::<Vec<_>>());
        for &c in &all {
            let way = stands(&chunks, c, start, 4.35).into_iter().find_map(|p| Some((p, crate::go::route(at, &Fence::default(), &doors, start, p, 0)?.len())));
            let (p, n) = way.unwrap_or_else(|| panic!("走不到 {:?}", c + by));
            println!("抽獎箱 {:?}：走 {n} 步，站在 {:?}", c + by, p + by);
        }
        println!("這張地圖有 {} 個抽獎箱", all.len());
    }
    #[test]
    fn tells_what_was_won() {
        let of = |all: &[(&str, i32)]| all.iter().map(|a| (a.0.to_string(), a.1)).collect::<Goods>();
        assert_eq!(more(&of(&[("旅人鑰匙", 2), ("bread", 5)]), &of(&[("旅人鑰匙", 1), ("bread", 5), ("diamond", 3), ("聖誕帽", 1)])), ["diamond ×3", "聖誕帽"]);
        assert!(more(&of(&[("旅人鑰匙", 1)]), &of(&[])).is_empty());
    }
}
