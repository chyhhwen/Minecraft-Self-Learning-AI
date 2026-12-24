//! 用瀏覽器看 bot 的畫面。只有這台電腦連得到，而且只能看，不能操作。
use crate::{State, bag, online, see};
use azalea::ecs::query::Without;
use azalea::entity::{EntityKindComponent, LocalEntity, LookDirection, Position, dimensions::EntityDimensions};
use azalea::entity::metadata::{AbstractAgeableBaby, AbstractCubeMobSize, ItemItem, ZombieBaby};
use azalea::player::GameProfileComponent;
use azalea::{BlockPos, block::BlockState, prelude::*};
use mc_self_learn::world::{GOAL_NAMES, KINDS, VIEW};
use serde_json::json;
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
        "/" => ("text/html; charset=utf-8", include_bytes!("view.html").to_vec()),
        "/live" => return live(tab, bot, log).await,
        "/blocks" => ("application/octet-stream", blocks(&bot).unwrap_or_default()),
        "/game.jar" => ("application/octet-stream", game().unwrap_or_default()),
        _ => ("text/plain", vec![]),
    };
    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len());
    tab.write_all(head.as_bytes()).await?;
    tab.write_all(&body).await
}

/// 每 0.1 秒送一次現在的狀態，直到網頁關掉
async fn live(mut tab: TcpStream, bot: Client, log: State) -> io::Result<()> {
    tab.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n\r\n").await?;
    loop {
        // 剛重生的瞬間會讀不到，下一次再送
        let now = now(&bot, &log).map_or(String::new(), |s| format!("data: {s}\n\n"));
        tab.write_all(now.as_bytes()).await?;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn now(bot: &Client, log: &State) -> azalea::Result<String> {
    let (p, look) = (bot.position()?, bot.direction()?);
    let (time, doing, steps, goals, fence) = {
        let log = log.0.lock().unwrap();
        (online(&log), log.doing.clone(), log.steps, log.goals, log.fence.clone())
    };
    // 直接拿 AI 的輸入來畫，每格一個十六進位數字，所以網頁顯示的就是 AI 看到的
    let mut o = vec![];
    see::look(bot, &fence)?.observe(&mut o);
    let view: String = o[..VIEW * VIEW].iter().map(|&(i, _)| format!("{:x}", i as usize % KINDS)).collect();
    let mut mobs = vec![];
    for e in see::near::<Without<LocalEntity>>(bot)?.iter().take(40) {
        // 一次全部拿，不要一樣一樣拿：手上同時有兩個讀取鎖就可能卡死
        let mob = e.query_self::<(&EntityKindComponent, &Position, &LookDirection, &EntityDimensions, Option<&GameProfileComponent>, Option<&ItemItem>, Option<&AbstractCubeMobSize>, Option<&AbstractAgeableBaby>, Option<&ZombieBaby>), _>(
            |(kind, p, look, size, who, item, cube, young, zombie)| (size.width > 0.).then(|| json!({ // 外掛的浮動文字之類沒有大小，不用畫
                "kind": short(kind.to_str()), "at": [p.x, p.y, p.z], "look": [look.y_rot(), look.x_rot()], "tall": size.height * cube.map_or(1, |c| c.0) as f32,
                "name": who.map(|w| &w.name), "skin": who.and_then(skin), "item": item.map(|i| short(i.kind().to_str())),
                "size": cube.map(|c| c.0), "baby": young.is_some_and(|b| b.0) || zombie.is_some_and(|b| b.0),
            })));
        mobs.extend(mob.ok().flatten());
    }
    let skin = bot.query_self::<Option<&GameProfileComponent>, _>(|who| who.and_then(skin).cloned())?;
    Ok(json!({
        "at": [p.x, p.y, p.z], "look": [look.y_rot(), look.x_rot()], "hp": bot.health()?, "food": bot.hunger()?.food, "skin": skin,
        "bag": bag(bot)?, "view": view, "mobs": mobs, "time": time, "doing": doing, "steps": steps,
        "goals": GOAL_NAMES.iter().zip(goals).filter(|g| g.1).map(|g| g.0).collect::<Vec<_>>(),
    }).to_string())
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
