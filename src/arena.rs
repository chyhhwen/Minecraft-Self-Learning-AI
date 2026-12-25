//! 把迷你世界搬進本機測試伺服器：每個世界變成一個擺方塊的指令檔，給 bot 測試用。
//! 地形直接用 `World::new`，所以跟 `eval` 是同一批模型沒看過的世界。
use crate::world::*;
use std::{fs, io, path::Path};

/// 一輪幾場
const GAMES: u64 = 20;
/// 平坦世界的草地在 -61，腳站在 -60
const FLOOR: i32 = -61;
/// 測試伺服器裡 bot 的名字，只動它，不動旁邊看的人
const BOT: &str = "@a[name=bot]";

/// 寫出整包指令檔。dir 是伺服器的世界資料夾
pub fn write(dir: &Path) -> io::Result<()> {
    let pack = dir.join("datapacks/arena");
    let (own, tags) = (pack.join("data/arena/function"), pack.join("data/minecraft/tags/function"));
    fs::create_dir_all(&own)?;
    fs::create_dir_all(&tags)?;
    fs::write(pack.join("pack.mcmeta"), r#"{"pack":{"description":"bot arena","min_format":129,"max_format":129}}"#)?;
    for t in ["load", "tick"] { fs::write(tags.join(format!("{t}.json")), format!(r#"{{"values":["arena:{t}"]}}"#))?; }
    let save = |name: &str, text: String| fs::write(own.join(format!("{name}.mcfunction")), text);
    let (a, b) = (-RADIUS, SIZE as i32 + RADIUS - 1);
    save("load", format!("scoreboard objectives add arena dummy\nforceload add {a} {a} {b} {b}\nfunction arena:rules\n"))?;
    // 迷你世界沒有怪物和日夜。跟上面分開，遊戲改了規則名稱時才不會連場地都載不進來
    save("rules", "gamerule spawn_mobs false\ngamerule advance_time false\ntime set 6000\n".into())?;
    // 打過 start 之後，bot 每次進來就換下一場
    save("start", "scoreboard players set n arena -1\nscoreboard players set on arena 1\nscoreboard players set here arena 0\nsay ready\n".into())?;
    save("tick", format!(
        "execute unless entity {BOT} run scoreboard players set here arena 0\n\
         execute if score on arena matches 1 if score here arena matches 0 if entity {BOT} run function arena:next\n"))?;
    let mut next = String::from("scoreboard players set here arena 1\nscoreboard players add n arena 1\n");
    for g in 0..GAMES { next += &format!("execute if score n arena matches {g} run function arena:{g}\n"); }
    next += &format!("execute if score n arena matches {}.. run scoreboard players set on arena 0\n", GAMES - 1);
    save("next", next)?;
    for g in 0..GAMES { save(&g.to_string(), field(&World::new(g), g))?; }
    Ok(())
}

/// 擺出一個世界，再讓 bot 從頭開始。外圍一圈水，寬度剛好是視野，AI 看到的跟迷你世界的邊界一樣
fn field(w: &World, id: u64) -> String {
    let (n, r, foot) = (SIZE as i32, RADIUS, FLOOR + 1);
    let mut s = format!(
        "fill {0} {foot} {0} {1} {2} {1} air\nfill {0} {FLOOR} {0} {1} {FLOOR} {1} water\nfill 0 {FLOOR} 0 {3} {FLOOR} {3} grass_block\n\
         kill @e[type=cow]\nkill @e[type=item]\n", -r, n + r - 1, foot + 2, n - 1);
    for z in 0..n { for x in 0..n {
        let (floor, top) = match w.at(x, z) {
            Block::Tree => ("", "oak_log"),
            Block::Water => ("water", ""),
            Block::Stone => ("stone", "stone"),
            Block::Coal => ("stone", "coal_ore"),
            Block::Iron => ("stone", "iron_ore"),
            Block::Diamond => ("stone", "diamond_ore"),
            _ => continue,
        };
        for (y, b) in [(FLOOR, floor), (foot, top)] { if !b.is_empty() { s += &format!("setblock {x} {y} {z} {b}\n"); } }
    } }
    for (x, z) in &w.cows { s += &format!("summon cow {x}.5 {foot} {z}.5\n"); }
    let (x, z) = start(w);
    s + &format!(
        "gamemode survival {BOT}\nclear {BOT}\ntp {BOT} {x}.5 {foot} {z}.5 0 0\n\
         effect give {BOT} instant_health 1 10\neffect give {BOT} saturation 1 20\nsay arena {id}\n")
}

/// 離正中央最近的草地。bot 只在起點四周 48×48 格活動，從中間開始才走得到整塊場地
fn start(w: &World) -> (i32, i32) {
    let (n, c) = (SIZE as i32, SIZE as i32 / 2);
    (0..n * n).map(|i| (i % n, i / n)).filter(|&(x, y)| w.free(x, y))
        .min_by_key(|&(x, y)| (x - c).pow(2) + (y - c).pow(2)).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// 照指令一條一條擺，擺完要跟原本的世界每格都一樣
    #[test]
    fn commands_rebuild_the_world() {
        for id in 0..GAMES {
            let w = World::new(id);
            let (mut at, mut cows, mut spawn) = (HashMap::new(), vec![], None);
            for line in field(&w, id).lines() {
                let p: Vec<&str> = line.split(' ').collect();
                let i = |k: usize| p[k].parse::<i32>().unwrap();
                match p[0] {
                    "fill" => {
                        assert!((i(4) - i(1) + 1) * (i(5) - i(2) + 1) * (i(6) - i(3) + 1) <= 32768, "一次最多填 32768 格");
                        for x in i(1)..=i(4) { for y in i(2)..=i(5) { for z in i(3)..=i(6) { at.insert((x, y, z), p[7].to_string()); } } }
                    }
                    "setblock" => { at.insert((i(1), i(2), i(3)), p[4].to_string()); }
                    "summon" => cows.push((p[2].parse::<f32>().unwrap().floor() as i32, p[4].parse::<f32>().unwrap().floor() as i32)),
                    "tp" => spawn = Some((p[2].parse::<f32>().unwrap().floor() as i32, p[4].parse::<f32>().unwrap().floor() as i32)),
                    _ => {}
                }
            }
            let (n, r) = (SIZE as i32, RADIUS);
            for z in -r..n + r { for x in -r..n + r {
                let b = match (at[&(x, FLOOR + 1, z)].as_str(), at[&(x, FLOOR, z)].as_str()) {
                    ("oak_log", "grass_block") => Block::Tree,
                    ("stone", "stone") => Block::Stone,
                    ("coal_ore", "stone") => Block::Coal,
                    ("iron_ore", "stone") => Block::Iron,
                    ("diamond_ore", "stone") => Block::Diamond,
                    ("air", "water") => Block::Water,
                    ("air", "grass_block") => Block::Grass,
                    other => panic!("世界 {id} 的 {x} {z}：{other:?}"),
                };
                assert_eq!(b, w.at(x, z), "世界 {id} 的 {x} {z}");
            } }
            assert_eq!(cows, w.cows);
            let (x, z) = spawn.unwrap();
            let c = n / 2;
            assert!(w.free(x, z) && (x - c).abs() <= 6 && (z - c).abs() <= 6, "世界 {id} 從 {x} {z} 開始");
        }
    }
}
