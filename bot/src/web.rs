//! 用瀏覽器看 bot 的畫面。只有這台電腦連得到，而且只能看，不能操作。
use crate::{State, online, see};
use azalea::ecs::query::{With, Without};
use azalea::entity::{EntityKindComponent, LocalEntity, LookDirection, Position, dimensions::EntityDimensions};
use azalea::entity::metadata::{ArmorStandMarker, Invisible, AbstractAgeableBaby, AbstractCubeMobSize, CustomName, ItemDisplay, ItemDisplayItemDisplay, ItemDisplayItemStack, ItemItem, LeftRotation, RightRotation, Scale, Translation, ZombieBaby};
use azalea::entity::inventory::Inventory;
use azalea::inventory::Player;
use azalea::player::GameProfileComponent;
use azalea::registry::item::{ItemComponentsExt, ItemStack, components::{CustomModelData, Damage, DyedColor, Equippable, ItemModel, MaxDamage}};
use azalea::{BlockPos, block::BlockState, prelude::*};
use mc_self_learn::{task::TASK_NAMES, world::{GOAL_NAMES, World}};
use serde_json::{Value, json};
use std::{io, path::PathBuf, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const ADDR: &str = "127.0.0.1:8264";
/// 往四周、往上下至少送幾格
const WIDE: i32 = 40;
const TALL: i32 = 24;

pub async fn serve(bot: Client, log: State) {
    let server = match TcpListener::bind(ADDR).await {
        Ok(server) => server,
        Err(e) => return println!("畫面開不了（{ADDR}）：{e}"),
    };
    println!("看畫面：用瀏覽器開 http://{ADDR}");
    while let Ok((tab, _)) = server.accept().await {
        tokio::spawn(answer(tab, bot.clone(), log.clone()));
    }
}

async fn answer(mut tab: TcpStream, bot: Client, log: State) -> io::Result<()> {
    let mut ask = [0; 8192];
    let n = tab.read(&mut ask).await?;
    let path = String::from_utf8_lossy(&ask[..n]).split(' ').nth(1).unwrap_or_default().to_string();
    let (kind, body) = match path.as_str() {
        // 先讀檔案，改了網頁重新整理就看得到，不用重新建置。檔案不見了才用包在程式裡的
        "/" => ("text/html; charset=utf-8", std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/src/view.html")).unwrap_or_else(|_| include_bytes!("view.html").to_vec())),
        "/live" => return live(tab, bot, log).await,
        "/blocks" => ("application/octet-stream", blocks(&bot).unwrap_or_default()),
        "/game.jar" => ("application/octet-stream", game().unwrap_or_default()),
        p if p.starts_with("/pack/") => ("application/octet-stream", p[6..].parse().ok().and_then(crate::pack::layer).unwrap_or_default()),
        "/lang" => ("application/json", lang().unwrap_or(b"{}".to_vec())),
        _ => ("text/plain", vec![]),
    };
    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len());
    tab.write_all(head.as_bytes()).await?;
    tab.write_all(&body).await
}

/// 每 0.1 秒送一次現在的狀態，直到網頁關掉
async fn live(mut tab: TcpStream, bot: Client, log: State) -> io::Result<()> {
    tab.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n\r\n").await?;
    for n in 0.. {
        // 剛重生的瞬間會讀不到，下一次再送。四周的格子比較多，半秒送一次就好
        let now = now(&bot, &log, n % 5 == 0).map_or(String::new(), |s| format!("data: {s}\n\n"));
        tab.write_all(now.as_bytes()).await?;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

fn now(bot: &Client, log: &State, map: bool) -> azalea::Result<String> {
    let (p, look) = (bot.position()?, bot.direction()?);
    let (time, doing, steps, goals, fence, chose) = {
        let log = log.0.lock().unwrap();
        (online(&log), crate::mood::current(&log.doing), log.steps, log.goals, log.fence.clone(), log.chose)
    };
    // 拆任務的程式也是看這個，每格一個十六進位數字
    let view: Option<String> = if map {
        let mut w = World::sized(see::AREA);
        w.eyes = see::EYES;
        see::update(bot, &fence, &mut w)?;
        Some(w.view().iter().map(|k| format!("{k:x}")).collect())
    } else { None };
    // 養了什麼、進地獄還差什麼，變得慢，跟四周的格子一起送
    let plans = if map { Some(json!({ "chose": TASK_NAMES.iter().zip(chose).filter(|c| c.1 > 0).collect::<Vec<_>>(), "land": crate::deed::count(), "coins": crate::coin::goal(), "lack": *crate::manor::LACK.lock().unwrap(), "asked": crate::ticket::sent(), "pens": crate::ranch::kept(bot)?, "hell": crate::nether::progress(bot)?, "left": crate::reclaim::left(), "level": *crate::build::LEVEL.lock().unwrap(), "check": *crate::build::CHECK.lock().unwrap(), "building": crate::build::newest(), "boxes": if crate::build::door().is_some() { crate::boxes::shelf() } else { vec![] }, "kills": crate::hunt::KILLED.load(std::sync::atomic::Ordering::Relaxed), "fort": crate::blaze::found(),
        "rods": crate::act::count(bot, &azalea::registry::builtin::ItemKind::BlazeRod.into())? + crate::boxes::holds("blaze_rod") })) } else { None };
    let mut mobs = vec![];
    for e in see::near::<Without<LocalEntity>>(bot)?.iter().take(40) {
        // 一次全部拿，不要一樣一樣拿：手上同時有兩個讀取鎖就可能卡死
        let mob = e.query_self::<(&EntityKindComponent, &Position, &LookDirection, &EntityDimensions, Option<&GameProfileComponent>, Option<&ItemItem>, Option<&AbstractCubeMobSize>, Option<&AbstractAgeableBaby>, Option<&ZombieBaby>, Option<&Invisible>, Option<&ArmorStandMarker>, Option<&CustomName>), _>(
            // 外掛會在工作台和熔爐旁邊放隱形的盔甲架，遊戲裡看不到，這裡也不畫
            |(kind, p, look, size, who, item, cube, young, zombie, unseen, marker, named)| (size.width > 0. && !unseen.is_some_and(|i| i.0) && !marker.is_some_and(|m| m.0)).then(|| json!({ // 外掛的浮動文字之類沒有大小，不用畫
                "kind": short(kind.to_str()), "at": [p.x, p.y, p.z], "look": [look.y_rot(), look.x_rot()], "tall": size.height * cube.map_or(1, |c| c.0) as f32,
                "name": who.map(|w| w.name.clone()).or(named.and_then(|n| n.0.as_ref()).map(|n| n.to_string())), "skin": who.and_then(skin), "item": item.map(|i| short(i.kind().to_str())), "look_of": item.map(|i| looks(i)),
                "size": cube.map(|c| c.0), "baby": young.is_some_and(|b| b.0) || zombie.is_some_and(|b| b.0),
            })));
        mobs.extend(mob.ok().flatten());
    }
    // 外掛用漂浮的物品拼怪物和擺設，沒有大小，所以分開送
    let mut props = vec![];
    for e in see::near::<With<ItemDisplay>>(bot)?.iter().take(80) {
        let prop = e.query_self::<(&Position, &LookDirection, &ItemDisplayItemStack, &ItemDisplayItemDisplay, &Translation, &Scale, &LeftRotation, &RightRotation), _>(
            |(p, look, item, mode, at, size, left, right)| (!item.0.is_empty()).then(|| json!({
                "at": [p.x, p.y, p.z], "look": [look.y_rot(), look.x_rot()], "item": looks(&item.0), "mode": mode.0, "move": [at.0.x, at.0.y, at.0.z], "size": [size.0.x, size.0.y, size.0.z],
                "left": [left.0.x, left.0.y, left.0.z, left.0.w], "right": [right.0.x, right.0.y, right.0.z, right.0.w],
            })));
        props.extend(prop.ok().flatten());
    }
    let skin = bot.query_self::<Option<&GameProfileComponent>, _>(|who| who.and_then(skin).cloned())?;
    // 開著箱子的時候 bot.menu() 是箱子，所以直接拿自己的背包
    let menu = bot.query_self::<&Inventory, _>(|i| i.inventory_menu.clone())?;
    let slot = |i: usize| menu.slot(i).map_or(Value::Null, stack);
    let worn: Vec<Value> = Player::ARMOR_SLOTS.chain([Player::OFFHAND_SLOT]).map(slot).collect();
    let rpg = crate::menu::RPG.lock().unwrap().clone();
    // 在技能模式裡伺服器才會寫法力
    let mana = crate::magic::mana(&crate::magic::BAR.lock().unwrap()).map(|m| [m.0, m.1]);
    let home = crate::build::door().or(crate::home::load().map(|h| h.0)).map(|p| [p.x, p.y, p.z]);
    let busy = if bot.is_mining() { "dig" } else if bot.has_attack_cooldown() { "hit" } else { "" };
    Ok(json!({
        "at": [p.x, p.y, p.z], "look": [look.y_rot(), look.x_rot()], "hp": bot.health()?, "most": *crate::MOST.lock().unwrap(), "mana": mana, "home": home, "food": bot.hunger()?.food, "skin": skin,
        "bag": Player::INVENTORY_SLOTS.map(slot).collect::<Vec<_>>(), "worn": worn, "held": bot.selected_hotbar_slot()?, "busy": busy, "low": bot.crouching(), "view": view, "mobs": mobs, "props": props, "plans": plans, "burning": crate::nether::burning(bot), "hell": crate::hell::inside(bot)?, "rpg": { "lines": rpg.lines, "skills": rpg.skills }, "time": time, "doing": doing, "mind": *crate::mood::MIND.lock().unwrap(), "steps": steps,
        "goals": GOAL_NAMES.iter().zip(goals).filter(|g| g.1).map(|g| g.0).collect::<Vec<_>>(),
        "todo": GOAL_NAMES.iter().zip(goals).filter(|g| !g.1).map(|g| g.0).collect::<Vec<_>>(),
    }).to_string())
}

/// 背包的一格：是什麼、幾個、還能用幾次、新的能用幾次、附魔、加成、伺服器寫的說明
pub fn stack(i: &ItemStack) -> Value {
    if i.is_empty() { return Value::Null; }
    let most = i.get_component::<MaxDamage>().map_or(0, |d| d.amount);
    let mut all = looks(i);
    all["name"] = json!(crate::menu::title(i));
    all["n"] = json!(i.count());
    all["left"] = json!(most - i.get_component::<Damage>().map_or(0, |d| d.amount));
    all["most"] = json!(most);
    // 沒有的不寫，每 0.1 秒送一次才不會太大
    for (k, v) in [("ench", json!(crate::act::enchants(i))), ("plus", json!(crate::act::pluses(i))), ("lore", json!(crate::menu::lore(i)))] { if v.as_array().is_some_and(|a| !a.is_empty()) { all[k] = v; } }
    all
}
/// 長什麼樣子：伺服器材質包靠這些挑外形。跟平常一樣的不寫
fn looks(i: &ItemStack) -> Value {
    let id = short(i.kind().to_str());
    let model = i.get_component::<ItemModel>().map(|m| m.resource_location.to_string()).filter(|m| short(m) != id);
    let data = i.get_component::<CustomModelData>().map(|d| json!({ "floats": d.floats, "flags": d.flags, "strings": d.strings, "colors": d.colors }));
    let wear = i.get_component::<Equippable>().and_then(|e| e.asset_id.as_ref().map(|a| short(&a.to_string()).to_string()));
    json!({ "id": id, "model": model, "data": data, "dye": i.get_component::<DyedColor>().map(|d| d.rgb), "wear": wear })
}

fn short(id: &str) -> &str { id.trim_start_matches("minecraft:") }

/// 伺服器給的皮膚資料，網頁會從裡面拿網址
fn skin(who: &GameProfileComponent) -> Option<&String> { who.properties.map.get("textures").map(|t| &t.value) }

/// bot 四周的方塊。第一行是 JSON：從哪一格開始、寬和高、有哪幾種；後面每格 2 個位元組，是第幾種
fn blocks(bot: &Client) -> azalea::Result<Vec<u8>> {
    let me = see::block_at(bot.position()?);
    // 起點對齊 8 格，走一步不用整個重畫
    let from = BlockPos::new((me.x & !7) - WIDE, (me.y & !7) - TALL, (me.z & !7) - WIDE);
    let (w, h) = (WIDE * 2 + 8, TALL * 2 + 8);
    let world = bot.world()?;
    let mut nth = vec![0; BlockState::MAX_ID as usize + 2]; // 每種狀態是第幾種，0 是還沒遇到
    let (mut names, mut body) = (vec![], vec![]);
    for y in 0..h {
        let world = world.read(); // 一層鎖一次，bot 才不會卡住
        for z in 0..w { for x in 0..w {
            let s = world.get_block_state(from + BlockPos::new(x, y, z));
            let i = &mut nth[s.map_or(BlockState::MAX_ID + 1, |s| s.id()) as usize];
            if *i == 0 {
                names.push(s.map_or("?".into(), name)); // 還沒載入
                *i = names.len() as u16;
            }
            body.extend((*i - 1).to_le_bytes());
        } }
    }
    let mut out = json!({ "at": [from.x, from.y, from.z], "w": w, "h": h, "names": names }).to_string().into_bytes();
    out.push(b'\n');
    out.extend(body);
    Ok(out)
}

/// 例如「oak_log axis=y」
fn name(s: BlockState) -> String {
    let mut p: Vec<String> = s.to_trait().property_map().iter().map(|(k, v)| format!("{k}={v}")).collect();
    p.sort();
    format!("{} {}", s.to_trait().id(), p.join(","))
}

/// 你裝的 Minecraft。方塊的外形和材質從裡面拿，不用放一份在專案裡
fn game() -> Option<Vec<u8>> {
    let versions = PathBuf::from(std::env::var_os("APPDATA")?).join(".minecraft/versions");
    let jars = std::fs::read_dir(versions).ok()?.flatten().filter_map(|v| {
        let jar = v.path().join(format!("{}.jar", v.file_name().to_str()?));
        let m = jar.metadata().ok()?;
        (m.len() > 10_000_000).then_some((m.modified().ok()?, jar)) // 模組載入器的版本只有空殼
    });
    std::fs::read(jars.max()?.1).ok()
}

/// 你裝的 Minecraft 的中文名稱表。檔名是雜湊，要先查目錄
fn lang() -> Option<Vec<u8>> {
    let assets = PathBuf::from(std::env::var_os("APPDATA")?).join(".minecraft/assets");
    let mut lists: Vec<_> = std::fs::read_dir(assets.join("indexes")).ok()?.flatten().filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path()))).collect();
    lists.sort();
    lists.iter().rev().find_map(|(_, list)| {
        let list: Value = serde_json::from_slice(&std::fs::read(list).ok()?).ok()?;
        let hash = list["objects"]["minecraft/lang/zh_tw.json"]["hash"].as_str()?;
        std::fs::read(assets.join("objects").join(hash.get(..2)?).join(hash)).ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 網頁靠這個寫法去遊戲檔裡找外形，要跟遊戲的名稱一樣
    #[test]
    fn names_match_the_game() {
        assert_eq!(name(BlockKind::Stone.into()), "stone ");
        assert_eq!(name(BlockKind::Water.into()), "water level=0");
        assert_eq!(name(BlockKind::Chest.into()), "chest facing=north,type=single,waterlogged=false");
    }
}
