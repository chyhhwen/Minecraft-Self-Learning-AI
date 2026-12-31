//! 在本機測試伺服器上把難得遇到的事各試一次：打架、裝備、藥水、附魔，再到地獄和終界真的打一次。
//! 用指令給自己東西和叫怪物出來，所以只准連本機。結果印出來，也寫在 runs/trial.txt。
//! runs/ 裡其他的都是真伺服器的紀錄，測試的時候一個也不寫
use crate::act::{self, Try};
use crate::blaze::{self, Goal};
use crate::{anvil, beacon, bed, bloom, bow, brawl, dig, dragon, enchant, end, farm, hell, magic, nether, potion, ranch, see, smith, stock, trek, villager, wings};
use azalea::ecs::query::With;
use azalea::entity::metadata::{Cow, Villager};
use azalea::prelude::*;
use azalea::registry::builtin::{BlockKind, ItemKind, Potion};
use azalea::{BlockPos, inventory::Player};
use std::path::Path;
use std::time::{Duration, Instant};

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/trial.txt");
/// 測試場的中間，在半空中，不會碰到別的東西
const ARENA: BlockPos = BlockPos::new(1000, 100, 1000);
/// 地獄裡的測試場。那邊很擠，要先挖空
const HELL: BlockPos = BlockPos::new(200, 70, 200);
/// 終界傳送門的房間，要在 y 64 以下才會去找
const VAULT: BlockPos = BlockPos::new(1000, 30, 1100);
/// 每一項的名字和最多做幾秒
const ALL: [(&str, u64); 30] = [
    ("穿裝備、拿盾牌", 240), ("死巷裡打殭屍", 240), ("打一隻 84 滴血的精英怪", 240), ("吃金蘋果", 240), ("複製升級模板", 240), ("鍛造台升級獄髓胸甲", 240), ("釀力量藥水", 240), ("開豬布林旁邊的箱子", 240),
    ("用弓射殭屍", 120), ("用弩射殭屍", 120), ("血少換不死圖騰", 120), ("喝回魔藥水", 120), ("附魔鑽石劍", 120), ("著火自己倒水", 120), ("餵兩隻牛生小的", 120),
    ("地獄：打烈焰人拿烈焰棒", 420), ("地獄：打終界使者拿珍珠", 420), ("終界：補滿傳送門跳進去", 420),
    ("收成，再種胡蘿蔔和馬鈴薯", 120), ("種子做骨粉，灑出花草", 180), ("鐵砧補鎬、合附魔書", 120), ("跟村民交易", 120), ("天黑睡覺", 120), ("用鞘翅飛 300 格", 180), ("放烽火台", 120),
    ("地獄：挖遠古遺骸", 1500), ("地獄：自己找要塞", 2100), ("地獄：自己找堡壘遺跡開箱子", 2100), ("終界：打終界龍", 2700), ("終界：去外島拿鞘翅", 2700),
];
/// 從第幾項開始是很久的，要另外叫
const LONG: usize = 25;

/// 存 runs/ 裡的紀錄。測試的時候不存，免得弄髒真伺服器的。
/// 真的會發生：在測試伺服器放工作台、打倒龍，都會記進去，回到真伺服器就以為是真的
pub fn save(file: impl AsRef<Path>, text: impl AsRef<[u8]>) -> std::io::Result<()> { if on() { Ok(()) } else { std::fs::write(file, text) } }
pub fn remove(file: impl AsRef<Path>) -> std::io::Result<()> { if on() { Ok(()) } else { std::fs::remove_file(file) } }
/// 傳送回家的指令。測試伺服器沒有 /home，回到測試場
pub fn back() -> String { if on() { go("overworld", ARENA) } else { "/home estate".into() } }
fn go(world: &str, p: BlockPos) -> String { format!("/execute in minecraft:{world} run tp @s {}.5 {} {}.5", p.x, p.y, p.z) }

/// 正在試
pub fn on() -> bool { std::env::args().skip(1).any(|a| a == "trial" || a.starts_with("trial:")) }
/// 這個位址是不是這台電腦
fn local(server: Option<&str>) -> bool { server.is_none_or(|s| ["127.0.0.1", "localhost", "[::1]", "::1"].iter().any(|h| s == *h || s.strip_prefix(h).is_some_and(|p| p.starts_with(':') && p[1..].parse::<u16>().is_ok()))) }

async fn cmd(bot: &Client, what: impl Into<String>) { bot.chat(what.into()); bot.wait_ticks(4).await; }
async fn give(bot: &Client, all: &[&str]) { for a in all { cmd(bot, format!("/give @s {a}")).await; } bot.wait_ticks(10).await; }
fn count(bot: &Client, k: ItemKind) -> azalea::Result<i32> { act::count(bot, &vec![k].into()) }
fn at(p: BlockPos) -> String { format!("{} {} {}", p.x, p.y, p.z) }

/// 傳送到 world 的 to，四周 wide 格都載入了，用 build 把場地蓋好，再站上去。
/// 蓋好以前是旁觀模式，不會摔死；沒載入的地方指令蓋不了，所以要先等
async fn stage(bot: &Client, world: &str, to: BlockPos, wide: i32, build: Vec<String>) -> Try {
    cmd(bot, "/gamemode spectator @s").await;
    let there = || bot.world_name().is_ok_and(|w| w.to_string().ends_with(world)) && bot.position().is_ok_and(|p| p.distance_to(to.center()) < 3.);
    for _ in 0..5 { if there() { break; } cmd(bot, go(world, to)).await; for _ in 0..40 { bot.wait_ticks(1).await; if there() { break; } } }
    if !there() { return Err("傳送不過去。在伺服器視窗打 op bot，再試一次".into()); }
    let corners = [(wide, wide), (wide, -wide), (-wide, wide), (-wide, -wide)].map(|(x, z)| to + BlockPos::new(x, 0, z));
    let ready = || bot.world().is_ok_and(|w| { let w = w.read(); corners.iter().all(|&p| w.get_block_state(p).is_some()) });
    for t in 0..240 { if ready() { break; } if t % 8 == 0 { bot.chat(go(world, to)); } bot.wait_ticks(5).await; }
    if !ready() { return Err("四周 60 秒都沒載入".into()); }
    bot.wait_ticks(20).await;
    for c in build { cmd(bot, c).await; }
    cmd(bot, go(world, to)).await;
    for _ in 0..40 { bot.wait_ticks(1).await; if there() && !act::block(bot, to.down(1))?.is_air() { break; } }
    if !there() || act::block(bot, to.down(1))?.is_air() { return Err("場地沒蓋好".into()); }
    cmd(bot, "/gamemode survival @s").await;
    bot.wait_ticks(10).await;
    Ok(())
}
fn fill(a: BlockPos, b: BlockPos, k: &str) -> String { format!("/fill {} {} minecraft:{k}", at(a), at(b)) }
/// 每一項都從乾淨的場地、滿血、空的背包開始
async fn reset(bot: &Client) -> Try {
    for _ in 0..100 { if bot.health()? > 0. { break; } bot.wait_ticks(2).await; } // 上一項死掉的話，等重生
    let (a, b) = (ARENA - BlockPos::new(12, 1, 12), ARENA + BlockPos::new(12, 0, 12));
    // 地板會發光，才不會自己長出怪物。東西要殺兩次，第一次會掉東西
    let kill = "/kill @e[type=!minecraft:player,distance=..64]".to_string();
    stage(bot, "overworld", ARENA, 16, vec![fill(a, BlockPos::new(b.x, a.y, b.z), "sea_lantern"), fill(BlockPos::new(a.x, ARENA.y, a.z), BlockPos::new(b.x, ARENA.y + 9, b.z), "air"), kill.clone(), kill]).await?;
    for c in ["/clear @s", "/effect clear @s", "/time set midnight", "/effect give @s minecraft:instant_health 1 10", "/effect give @s minecraft:saturation 1 20"] { cmd(bot, c).await; }
    bot.wait_ticks(20).await;
    Ok(())
}
/// 在地獄挖一塊 41 格寬的空地，地板是地獄岩
async fn pit(bot: &Client) -> Try {
    let (a, b) = (HELL - BlockPos::new(20, 0, 20), HELL + BlockPos::new(20, 0, 20));
    stage(bot, "the_nether", HELL, 32, vec![fill(a.down(3), b.down(1), "netherrack"), fill(a, b.up(12), "air"), "/kill @e[type=!minecraft:player,distance=..64]".into(), "/kill @e[type=minecraft:item,distance=..64]".into()]).await
}
/// 在地獄叫出一座真的要塞或堡壘遺跡，離起點幾十格。範圍沒有全部載入就叫不出來，換個地方再試
async fn ruin(bot: &Client, what: &str, sign: BlockKind) -> Try {
    let up = HELL + BlockPos::new(400, 0, 0);
    stage(bot, "the_nether", up, 112, vec![fill(up - BlockPos::new(4, 2, 4), up + BlockPos::new(4, -1, 4), "netherrack"), fill(up - BlockPos::new(4, 0, 4), up + BlockPos::new(4, 4, 4), "air")]).await?;
    let near = || Try::Ok({ let w = bot.world()?; let w = w.read(); (-50..=50).flat_map(|x| (-50..=50).flat_map(move |z| (15..50).map(move |y| BlockPos::new(up.x + x * 2, y * 2, up.z + z * 2)))).filter(|&p| w.get_block_state(p).is_some_and(|s| BlockKind::from(s) == sign)).count() });
    for (x, z) in [(56, 0), (0, 56), (-56, 0), (0, -56), (40, 40), (-40, -40), (40, -40), (-40, 40)] {
        let p = up + BlockPos::new(x, 0, z);
        cmd(bot, format!("/place structure minecraft:{what} {}", at(p))).await;
        bot.wait_ticks(60).await;
        let n = near()?;
        if n >= 20 { println!("        {what} 放在 {} 附近", at(p)); return stage(bot, "the_nether", up, 32, vec![fill(up - BlockPos::new(4, 2, 4), up + BlockPos::new(4, -1, 4), "netherrack"), fill(up - BlockPos::new(4, 0, 4), up + BlockPos::new(4, 4, 4), "air")]).await; }
    }
    Err(format!("叫不出 {what}").into())
}
/// 出遠門帶的，跟真的出門一樣
async fn pack(bot: &Client) -> Try {
    arm(bot).await?;
    give(bot, &["minecraft:iron_sword", "minecraft:cobblestone 192", "minecraft:stone_pickaxe 1", "minecraft:stone_pickaxe 1", "minecraft:stone_pickaxe 1", "minecraft:stick 64", "minecraft:crafting_table", "minecraft:bread 32", "minecraft:golden_apple 4"]).await;
    Ok(())
}
/// 去地獄拿 goal，回來以後看多拿到幾個
async fn fetch(bot: &Client, goal: Goal, minutes: u64) -> Try<String> {
    let k = goal.prize().ok_or("沒有要拿的")?.0;
    let had = count(bot, k)?;
    let did = blaze::hunt(bot, goal, minutes).await;
    if bot.health()? <= 0. { return Err("死在地獄了".into()); }
    if hell::inside(bot)? { hell::recall(bot).await?; }
    let got = count(bot, k)? - had;
    if got > 0 { Ok(format!("拿到 {got} 個{}，回來了，血 {:.1}", goal.name(), bot.health()?)) } else { Err(did.err().map_or("沒拿到".into(), |e| format!("沒拿到：{e}")).into()) }
}
/// 射 11 格外不會動的殭屍
async fn range(bot: &Client, gun: &str) -> Try<String> {
    give(bot, &[gun, "minecraft:arrow 32"]).await;
    cmd(bot, format!("/summon minecraft:zombie {} {{NoAI:1b}}", at(ARENA.north(11)))).await;
    bot.wait_ticks(20).await;
    let mut n = 0;
    for _ in 0..2 { if see::foes(bot)?.is_empty() { break; } n += bow::duel(bot, 5.).await?; }
    if n > 0 && see::foes(bot)?.is_empty() { Ok(format!("射 {n} 箭打倒")) } else { Err(format!("射了 {n} 箭，還沒倒").into()) }
}
/// 蓋好傳送門的房間，從門口走進去，補滿 12 顆眼睛跳進終界
async fn portal(bot: &Client) -> Try {
    let mut all = vec![fill(VAULT - BlockPos::new(2, 2, 2), VAULT + BlockPos::new(12, 9, 17), "air")];
    all.extend(end::room().into_iter().map(|(a, b, k)| fill(VAULT + BlockPos::new(a[0], a[1], a[2]), VAULT + BlockPos::new(b[0], b[1], b[2]), k)));
    stage(bot, "overworld", VAULT + BlockPos::new(5, 1, 1), 24, all).await?;
    end::enter(bot, Instant::now() + Duration::from_secs(300)).await?;
    if end::inside(bot)? { Ok(()) } else { Err("沒有到終界".into()) }
}
async fn arm(bot: &Client) -> Try {
    give(bot, &["minecraft:diamond_sword", "minecraft:shield", "minecraft:diamond_helmet", "minecraft:diamond_chestplate", "minecraft:diamond_leggings", "minecraft:diamond_boots"]).await;
    act::wear(bot, see::block_at(bot.position()?)).await?;
    Ok(())
}
/// 一直打到怪物沒了，回傳掉了幾滴血
async fn brawl(bot: &Client, secs: u64) -> Try<f32> {
    let (hp, begin) = (bot.health()?, Instant::now());
    let mut low = hp;
    while let Some((foe, _)) = see::foes(bot)?.into_iter().next() {
        if begin.elapsed().as_secs() > secs { return Err(format!("{secs} 秒沒打完，血 {:.1}", bot.health()?).into()); }
        let _ = tokio::time::timeout(Duration::from_secs(22), act::fight(bot, see::block_at(foe.position()?))).await;
        low = low.min(bot.health()?);
        if bot.health()? <= 0. { return Err("被打倒了".into()); }
        bot.wait_ticks(5).await;
    }
    brawl::rest(bot, true);
    println!("        {} 秒打完，血 {hp:.1}，最低 {low:.1}", begin.elapsed().as_secs());
    Ok(hp - low)
}

async fn one(bot: &Client, n: usize) -> Try<String> {
    reset(bot).await?;
    let me = ARENA;
    match n {
        0 => {
            arm(bot).await?;
            let menu = bot.menu()?;
            let worn = Player::ARMOR_SLOTS.into_iter().filter(|&i| menu.slot(i).is_some_and(|s| s.kind().to_str().contains("diamond"))).count();
            if worn == 4 && hell::shielded(bot)? { Ok("四件鑽石甲穿好，盾牌在左手".into()) } else { Err(format!("穿了 {worn} 件，盾牌 {}", hell::shielded(bot)?).into()) }
        }
        1 => {
            arm(bot).await?;
            // 背後和兩邊都是牆，退不開才會舉盾牌
            for d in [me.west(1), me.east(1), me.north(1), me.west(1).south(1), me.east(1).south(1)] { cmd(bot, format!("/fill {} {} minecraft:stone", at(d), at(d.up(2)))).await; }
            cmd(bot, format!("/summon minecraft:zombie {}", at(me.south(5)))).await;
            bot.wait_ticks(10).await;
            let lost = brawl(bot, 60).await?;
            if lost <= 8. { Ok(format!("打倒了，掉 {lost:.1} 滴")) } else { Err(format!("打倒了，但是掉了 {lost:.1} 滴，盾牌沒擋住").into()) }
        }
        2 => {
            arm(bot).await?;
            cmd(bot, format!("/summon minecraft:zombie {} {{CustomName:\"boss\",Health:84f,attributes:[{{id:\"minecraft:max_health\",base:84d}}]}}", at(me.south(8)))).await;
            bot.wait_ticks(10).await;
            if !brawl::nerve(bot)? { return Err("裝備齊、滿血，還是不敢打".into()); }
            let lost = brawl(bot, 120).await?;
            Ok(format!("打倒了，最多掉 {lost:.1} 滴"))
        }
        3 => {
            give(bot, &["minecraft:golden_apple 2"]).await;
            cmd(bot, "/damage @s 8").await;
            let hp = bot.health()?;
            if !act::gild(bot).await? { return Err("沒吃下去".into()); }
            bot.wait_ticks(60).await;
            if act::golden(bot)? && bot.health()? > hp { Ok(format!("血 {hp:.1} → {:.1}，有多的黃心", bot.health()?)) } else { Err(format!("吃了沒效果，血 {:.1}", bot.health()?).into()) }
        }
        4 => {
            cmd(bot, format!("/setblock {} minecraft:crafting_table", at(me.south(2)))).await;
            give(bot, &["minecraft:netherite_upgrade_smithing_template", "minecraft:diamond 7", "minecraft:netherrack"]).await;
            stock::make(bot, smith::TEMPLATE, 1).await?;
            let k = count(bot, ItemKind::NetheriteUpgradeSmithingTemplate)?;
            if k == 2 && count(bot, ItemKind::Diamond)? == 0 { Ok("1 個變 2 個，鑽石用掉 7 顆".into()) } else { Err(format!("現在有 {k} 個").into()) }
        }
        5 => {
            arm(bot).await?;
            give(bot, &["minecraft:netherite_upgrade_smithing_template", "minecraft:netherite_ingot", "minecraft:smithing_table"]).await;
            smith::upgrade(bot, "chestplate").await?;
            let worn = Player::ARMOR_SLOTS.into_iter().any(|i| bot.menu().is_ok_and(|m| m.slot(i).is_some_and(|s| s.kind() == ItemKind::NetheriteChestplate)));
            if worn && count(bot, ItemKind::SmithingTable)? == 1 { Ok("獄髓胸甲穿在身上，鍛造台收回來了".into()) } else { Err(format!("穿上了 {worn}，鍛造台 {} 個", count(bot, ItemKind::SmithingTable)?).into()) }
        }
        6 => {
            let stand = me.south(2);
            cmd(bot, format!("/setblock {} minecraft:brewing_stand", at(stand))).await;
            for _ in 0..3 { give(bot, &["minecraft:potion[minecraft:potion_contents={potion:\"minecraft:water\"}]"]).await; }
            give(bot, &["minecraft:nether_wart", "minecraft:blaze_powder 2"]).await;
            potion::brew_at(bot, stand, "blaze_powder", Potion::Strength).await?;
            Ok("釀出力量藥水".into())
        }
        7 => {
            // 一塊地獄岩，裡面有箱子，隔壁房間有三隻豬布林
            let (lo, hi) = (me + BlockPos::new(-6, 0, 3), me + BlockPos::new(6, 6, 12));
            cmd(bot, format!("/fill {} {} minecraft:netherrack", at(lo), at(hi))).await;
            let chest = me + BlockPos::new(-2, 2, 8);
            let room = me + BlockPos::new(1, 2, 6);
            cmd(bot, format!("/fill {} {} minecraft:air", at(room), at(room + BlockPos::new(3, 2, 4)))).await;
            cmd(bot, format!("/fill {} {} minecraft:air", at(chest + BlockPos::new(0, 0, -1)), at(chest + BlockPos::new(2, 1, 0)))).await;
            cmd(bot, format!("/setblock {} minecraft:chest", at(chest))).await;
            cmd(bot, format!("/item replace block {} container.0 with minecraft:netherite_upgrade_smithing_template", at(chest))).await;
            for i in 0..3 { cmd(bot, format!("/summon minecraft:piglin {} {{IsImmuneToZombification:1b,PersistenceRequired:1b}}", at(room + BlockPos::new(1 + i % 2, 0, 1 + i)))).await; }
            arm(bot).await?;
            give(bot, &["minecraft:golden_boots", "minecraft:stone_pickaxe 1", "minecraft:stone_pickaxe 1", "minecraft:cobblestone 64", "minecraft:cobblestone 64"]).await;
            act::don(bot, ItemKind::GoldenBoots).await?;
            if BlockKind::from(act::block(bot, chest)?) != BlockKind::Chest { return Err("箱子沒放好".into()); }
            let (hp, had) = (bot.health()?, trek::blocks(bot)?);
            blaze::try_chest(bot, chest).await?;
            bot.wait_ticks(60).await; // 看牠們有沒有生氣
            let got = count(bot, ItemKind::NetheriteUpgradeSmithingTemplate)?;
            if got == 1 && bot.health()? >= hp - 1. { Ok(format!("拿到模板，沒被打，用了 {} 塊石頭", had.saturating_sub(trek::blocks(bot)?))) } else { Err(format!("模板 {got} 個，血 {hp:.1} → {:.1}", bot.health()?).into()) }
        }
        8 => range(bot, "minecraft:bow").await,
        9 => range(bot, "minecraft:crossbow").await,
        10 => {
            arm(bot).await?;
            give(bot, &["minecraft:totem_of_undying"]).await;
            cmd(bot, "/damage @s 16 minecraft:magic").await;
            bot.wait_ticks(20).await; // 剛被打過半秒內不會再受傷
            if !act::ward(bot).await? { return Err(format!("血 {:.1}，沒有換成圖騰", bot.health()?).into()); }
            cmd(bot, "/damage @s 100 minecraft:magic").await;
            bot.wait_ticks(20).await;
            if bot.health()? <= 0. || count(bot, ItemKind::TotemOfUndying)? > 0 { return Err(format!("沒有救回來，血 {:.1}", bot.health()?).into()); }
            act::wear(bot, me).await?;
            if hell::shielded(bot)? { Ok(format!("會死的那一下救回來，血 {:.1}，左手換回盾牌", bot.health()?)) } else { Err("盾牌沒有換回來".into()) }
        }
        11 => {
            give(bot, &["minecraft:potion[minecraft:custom_name=\"初階瞬回魔力藥水\",minecraft:potion_contents={potion:\"minecraft:water\"}]"]).await;
            if count(bot, ItemKind::Potion)? != 1 { return Err("沒拿到藥水".into()); }
            if magic::refill(bot).await? && count(bot, ItemKind::Potion)? == 0 { Ok("認得名字，喝掉了".into()) } else { Err("沒有喝".into()) }
        }
        12 => {
            let table = me.north(3);
            cmd(bot, format!("/setblock {} minecraft:enchanting_table", at(table))).await;
            for (a, b) in [((-2, -2), (2, -2)), ((-2, -1), (-2, 1)), ((2, -1), (2, 1))] { cmd(bot, fill(table + BlockPos::new(a.0, 0, a.1), table + BlockPos::new(b.0, 1, b.1), "bookshelf")).await; }
            give(bot, &["minecraft:diamond_sword", "minecraft:lapis_lazuli 3"]).await;
            cmd(bot, "/xp add @s 30 levels").await;
            bot.wait_ticks(10).await;
            enchant::work(bot, table).await?;
            let good = bot.menu()?.slots().iter().any(|i| i.kind() == ItemKind::DiamondSword && !enchant::plain(i));
            if good { Ok(format!("附好了，剩 {} 級", bot.experience()?.level)) } else { Err("劍上沒有附魔".into()) }
        }
        13 => {
            give(bot, &["minecraft:water_bucket"]).await;
            cmd(bot, format!("/setblock {} minecraft:fire", at(me))).await;
            bot.wait_ticks(20).await;
            cmd(bot, format!("/setblock {} minecraft:air", at(me))).await;
            if !nether::burning(bot) { return Err("火沒有燒到人，這項試不了".into()); }
            let did = nether::douse(bot).await?;
            if did && !nether::burning(bot) && count(bot, ItemKind::WaterBucket)? == 1 { Ok(format!("火熄了，水撈回來了，血 {:.1}", bot.health()?)) } else { Err(format!("倒水 {did}，還在燒 {}", nether::burning(bot)).into()) }
        }
        14 => {
            for n in [3, 5] { cmd(bot, format!("/summon minecraft:cow {}", at(me.south(n)))).await; }
            give(bot, &["minecraft:wheat 2"]).await;
            let all = see::near::<With<Cow>>(bot)?;
            if all.len() != 2 { return Err(format!("牛有 {} 隻，要 2 隻", all.len()).into()); }
            for a in &all { ranch::give(bot, &see::Fence::default(), a, ItemKind::Wheat).await?; }
            for _ in 0..60 { bot.wait_ticks(10).await; if see::near::<With<Cow>>(bot)?.len() > 2 { return Ok("生了一隻小牛".into()); } }
            Err("餵了 30 秒還沒生".into())
        }
        15 => {
            pit(bot).await?;
            pack(bot).await?;
            give(bot, &["minecraft:blaze_rod 5"]).await; // 再一根就夠，打到就回家
            for (x, z) in [(12, 0), (12, 6), (0, 14), (-13, 4)] { cmd(bot, format!("/summon minecraft:blaze {}", at(HELL + BlockPos::new(x, 1, z)))).await; }
            fetch(bot, Goal::Rods, 6).await
        }
        16 => {
            pit(bot).await?;
            pack(bot).await?;
            give(bot, &["minecraft:ender_pearl 15"]).await;
            for (x, z) in [(12, 0), (0, 12), (-12, 0), (0, -12)] { cmd(bot, format!("/summon minecraft:enderman {}", at(HELL + BlockPos::new(x, 0, z)))).await; }
            fetch(bot, Goal::Pearls, 6).await
        }
        17 => {
            pack(bot).await?;
            give(bot, &["minecraft:ender_eye 12"]).await;
            portal(bot).await?;
            hell::recall(bot).await?;
            Ok(format!("12 顆都放好，進了終界又回來，血 {:.1}", bot.health()?))
        }
        18 => {
            // x 999 是胡蘿蔔那排，1000 是馬鈴薯，1001 是小麥
            let f = farm::Farm { spot: me.south(3), east: true, rows: farm::Rows::Lane };
            let (a, b) = (f.spot - BlockPos::new(1, 0, 1), f.spot + BlockPos::new(1, 0, 1));
            cmd(bot, fill(a.down(1), b.down(1), "farmland[moisture=7]")).await;
            cmd(bot, fill(a, b, "carrots[age=7]")).await;
            give(bot, &["minecraft:stone_hoe", "minecraft:potato 3", "minecraft:wheat_seeds 9"]).await;
            act::walk(bot, me.south(1)).await?;
            act::walk(bot, me.south(2)).await?;
            act::walk(bot, f.spot).await?;
            let got = farm::tidy(bot, f).await?;
            let n = [BlockKind::Carrots, BlockKind::Potatoes, BlockKind::Wheat].map(|k| f.all().into_iter().filter(|&p| act::block(bot, p).is_ok_and(|s| BlockKind::from(s) == k)).count());
            if got == 9 && n == [3, 3, 3] { Ok("收了 9 株，三種各種好 3 株".into()) } else { Err(format!("收了 {got} 株，現在胡蘿蔔、馬鈴薯、小麥 {n:?}").into()) }
        }
        19 => {
            let (a, b) = (me - BlockPos::new(9, 1, 9), me + BlockPos::new(9, -1, 9));
            cmd(bot, fill(a, b, "grass_block")).await;
            give(bot, &["minecraft:composter", "minecraft:wheat_seeds 192"]).await;
            bloom::compost(bot, 128).await?;
            let meal = count(bot, ItemKind::BoneMeal)?;
            if meal == 0 || count(bot, ItemKind::Composter)? != 1 { return Err(format!("骨粉 {meal} 個，堆肥桶 {} 個", count(bot, ItemKind::Composter)?).into()); }
            bloom::sprinkle(bot, me.south(2), 2).await?;
            let grown = (-9..=9).flat_map(|x| (-9..=9).map(move |z| me + BlockPos::new(x, 0, z))).filter(|&p| act::block(bot, p).is_ok_and(|s| !s.is_air())).count();
            if grown > 0 { Ok(format!("做出 {meal} 個骨粉，長出 {grown} 格花草")) } else { Err("灑了骨粉，什麼都沒長".into()) }
        }
        20 => {
            give(bot, &["minecraft:anvil", "minecraft:stone_pickaxe", "minecraft:diamond_pickaxe[damage=1400]", "minecraft:diamond_sword", "minecraft:diamond 2", "minecraft:enchanted_book[stored_enchantments={\"minecraft:efficiency\":3}]"]).await;
            cmd(bot, "/xp add @s 30 levels").await;
            bot.wait_ticks(10).await;
            // 效率合不上劍，要會換鎬再試
            anvil::mend(bot).await?;
            let left = see::lasts(bot, ItemKind::DiamondPickaxe)?;
            let magic = bot.menu()?.slots().iter().find(|i| i.kind() == ItemKind::DiamondPickaxe).map_or(vec![], act::magic);
            let back = [ItemKind::Anvil, ItemKind::ChippedAnvil].iter().any(|&k| count(bot, k).is_ok_and(|n| n > 0));
            if left > 400 && magic == [("efficiency".to_string(), 3)] && back { Ok(format!("鎬還能用 {left} 次，附魔合上去了，剩 {} 級", bot.experience()?.level)) } else { Err(format!("鎬剩 {left} 次，附魔 {magic:?}，鐵砧收回來 {back}").into()) }
        }
        21 => {
            let offer = |a: &str, n: i32, b: &str| format!("{{buy:{{id:\"minecraft:{a}\",count:{n}}},sell:{{id:\"minecraft:{b}\",count:1}},maxUses:16}}");
            cmd(bot, format!("/summon minecraft:villager {} {{NoAI:1b,VillagerData:{{profession:\"minecraft:farmer\",level:2,type:\"minecraft:plains\"}},Offers:{{Recipes:[{},{}]}}}}", at(me.south(4)), offer("wheat", 20, "emerald"), offer("emerald", 1, "ender_pearl"))).await;
            give(bot, &["minecraft:wheat 164"]).await;
            let e = see::near::<With<Villager>>(bot)?.into_iter().next().ok_or("沒看到村民")?;
            villager::trade(bot, &see::Fence::default(), &e, &Default::default()).await?;
            let (wheat, pearls) = (count(bot, ItemKind::Wheat)?, count(bot, ItemKind::EnderPearl)?);
            if (wheat, pearls) == (64, 5) { Ok("100 個小麥換 5 個綠寶石，再換 5 顆珍珠，留下 64 個小麥".into()) } else { Err(format!("小麥剩 {wheat} 個，珍珠 {pearls} 顆").into()) }
        }
        22 => {
            give(bot, &["minecraft:white_bed"]).await;
            bed::nap(bot).await?;
            if count(bot, ItemKind::WhiteBed)? == 1 { Ok("躺過了，床收回來了".into()) } else { Err("床沒收回來".into()) }
        }
        23 => {
            give(bot, &["minecraft:elytra", "minecraft:firework_rocket 12"]).await;
            let from = bot.position()?;
            if !wings::hop(bot, me.east(300)).await? { return Err("沒有起飛".into()); }
            let far = bot.position()?.distance_to(from);
            if far > 200. && bot.health()? > 14. { Ok(format!("飛了 {far:.0} 格，煙火剩 {} 支，血 {:.1}", count(bot, ItemKind::FireworkRocket)?, bot.health()?)) } else { Err(format!("只飛了 {far:.0} 格，血 {:.1}", bot.health()?).into()) }
        }
        24 => {
            give(bot, &["minecraft:beacon", "minecraft:iron_block 9", "minecraft:iron_ingot"]).await;
            let mid = me.south(4);
            beacon::put(bot, &see::Fence::default(), mid).await?;
            beacon::light(bot, mid.up(1)).await?;
            Ok("亮了，有挖得快的效果".into())
        }
        25 => {
            let deep = HELL + BlockPos::new(200, -55, 0);
            stage(bot, "the_nether", deep, 48, vec![fill(deep - BlockPos::new(3, 2, 3), deep + BlockPos::new(3, 4, 3), "netherrack"), fill(deep - BlockPos::new(1, 0, 1), deep + BlockPos::new(1, 2, 1), "air")]).await?;
            pack(bot).await?;
            give(bot, &["minecraft:diamond_pickaxe"]).await;
            let did = dig::debris(bot, 4, 20).await;
            if bot.health()? <= 0. { return Err("死在地獄了".into()); }
            hell::recall(bot).await?;
            let got = count(bot, ItemKind::AncientDebris)?;
            if got > 0 { Ok(format!("挖到 {got} 塊，回來了")) } else { Err(did.err().map_or("沒挖到".into(), |e| format!("沒挖到：{e}")).into()) }
        }
        26 => {
            ruin(bot, "fortress", BlockKind::NetherBricks).await?;
            pack(bot).await?;
            give(bot, &["minecraft:blaze_rod 5"]).await;
            fetch(bot, Goal::Rods, 30).await
        }
        27 => {
            ruin(bot, "bastion_remnant", BlockKind::PolishedBlackstoneBricks).await?;
            pack(bot).await?;
            give(bot, &["minecraft:golden_boots"]).await;
            act::don(bot, ItemKind::GoldenBoots).await?;
            // 模板不是每個箱子都有，拿到其他好東西也算會開
            let rich = || Try::Ok(bot.menu()?.slots().iter().filter(|i| i.is_present() && blaze::worthy(i.kind()).is_some()).map(|i| i.count()).sum::<i32>());
            let had = rich()?;
            let did = blaze::hunt(bot, Goal::Loot, 30).await;
            if bot.health()? <= 0. { return Err("死在地獄了".into()); }
            if hell::inside(bot)? { hell::recall(bot).await?; }
            let (k, got) = (count(bot, ItemKind::NetheriteUpgradeSmithingTemplate)?, rich()? - had);
            if k > 0 { Ok(format!("拿到 {k} 個模板，回來了")) } else if got > 0 { Ok(format!("開到箱子，拿了 {got} 個好東西，沒有模板")) } else { Err(did.err().map_or("沒開到箱子".into(), |e| format!("沒開到箱子：{e}")).into()) }
        }
        29 => {
            pack(bot).await?;
            give(bot, &["minecraft:ender_eye 12", "minecraft:ender_pearl 4", "minecraft:golden_apple 8"]).await;
            portal(bot).await?;
            // 龍倒了才會出現折躍門
            cmd(bot, "/kill @e[type=minecraft:ender_dragon]").await;
            bot.wait_ticks(400).await;
            wings::fetch(bot, Instant::now() + Duration::from_secs(2400)).await?;
            Ok(format!("拿到鞘翅，血 {:.1}", bot.health()?))
        }
        _ => {
            pack(bot).await?;
            give(bot, &["minecraft:bow", "minecraft:arrow 192", "minecraft:ender_eye 12", "minecraft:golden_apple 8"]).await;
            dragon::ready(bot)?;
            portal(bot).await?;
            dragon::slay(bot, Instant::now() + Duration::from_secs(2100)).await?;
            Ok(format!("打倒終界龍，血 {:.1}", bot.health()?))
        }
    }
}
/// 要試哪幾項：什麼都沒寫是短的全部，long 是很久的那幾項，數字是只試那一項（從 1 開始）
fn chosen(what: &str) -> Vec<usize> {
    match what { "" => (0..LONG).collect(), "long" => (LONG..ALL.len()).collect(), n => n.parse::<usize>().ok().filter(|n| (1..=ALL.len()).contains(n)).map(|n| n - 1).into_iter().collect() }
}
/// 只看位址不夠：真伺服器從通道連的時候，位址也是 localhost。真伺服器一定要登入，測試伺服器不用，所以有帳號就不跑
fn allowed(server: Option<&str>, account: bool) -> bool { !account && local(server) }
pub async fn run(bot: &Client, what: &str) -> Try {
    if !allowed(std::env::var("MC_SERVER").ok().as_deref(), std::env::var_os("MC_ACCOUNT").is_some()) { return Err("這是測試用的，只能連這台電腦的測試伺服器。先把 MC_SERVER 和 MC_ACCOUNT 拿掉".into()); }
    let list = chosen(what);
    if list.is_empty() { return Err(format!("要寫 trial、trial:long 或 trial:1 到 trial:{}", ALL.len()).into()); }
    let mut out: Vec<String> = vec![];
    for n in list {
        let (name, secs) = ALL[n];
        println!("  第 {} 項：{name}", n + 1);
        let did = tokio::time::timeout(Duration::from_secs(secs), one(bot, n)).await.unwrap_or_else(|_| Err(format!("{secs} 秒沒做完").into()));
        blaze::still(bot);
        let line = match did { Ok(s) => format!("過　　{} {name}：{s}", n + 1), Err(e) => format!("沒過　{} {name}：{e}", n + 1) };
        println!("  {line}");
        let stop = line.contains("op bot");
        out.push(line);
        // 做完一項存一次，中途斷掉也看得到
        std::fs::write(FILE, out.join("\n") + "\n")?;
        if stop { break; }
    }
    let good = out.iter().filter(|l| l.starts_with("過")).count();
    println!("== 測試結果：{good}/{} 過", out.len());
    for l in &out { println!("{l}"); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 只准連本機，不會在真伺服器上叫怪物、給自己東西
    #[test]
    fn only_runs_on_this_computer() {
        assert!(local(None) && local(Some("127.0.0.1")) && local(Some("localhost:25565")) && local(Some("[::1]:25565")));
        assert!(!local(Some("play.example.net")) && !local(Some("127.0.0.1.example.net")) && !local(Some("localhost.example.net:25565")) && !local(Some("10.0.0.5")) && !local(Some("")));
        assert!(allowed(None, false) && allowed(Some("localhost"), false) && !allowed(Some("localhost"), true) && !allowed(None, true) && !allowed(Some("play.example.net"), false));
    }
    #[test]
    fn picks_what_to_try() {
        assert_eq!(chosen("").len(), LONG);
        assert_eq!(chosen("long"), [25, 26, 27, 28, 29]);
        assert_eq!((chosen("16"), ALL[15].0), (vec![15], "地獄：打烈焰人拿烈焰棒"));
        assert!(chosen("0").is_empty() && chosen("31").is_empty() && chosen("x").is_empty());
        assert!(ALL[..LONG].iter().all(|a| a.1 <= 420) && ALL[LONG..].iter().all(|a| a.1 >= 1500));
        assert!(!on() && back() == "/home estate", "平常照樣回家、照樣存紀錄");
    }
}
