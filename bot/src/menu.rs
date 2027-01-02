//! 打開伺服器外掛的選單，把裡面寫的字印出來。只有明講要點哪一格才會點。
//! 用法：menu 後面依序寫要做的事：sf 是蹲下加 F，f 是按 F，/開頭是指令，數字是點那一格，r 加數字是點右鍵，s 加數字是按著 Shift 點（在 /ds shop 是全部賣掉），gear 是看護甲的數值，wear 是穿上最好的護甲，take:東西 是從家裡的箱子拿出來，
//! cast1 是在技能模式裡對最近的怪物放第 1 格 20 秒，fight 是打 30 秒怪物，wait 是等 10 秒，grave 是拿回身邊墓碑裡的東西，
//! build 是蓋家，store 是放東西進箱子，leave 是出門，magic 是用魔法打看到的怪物，visit 是回家修理、放東西再出門，grow 是回家想下一樣要蓋什麼並開始蓋，kindle 是點著傳送門，peek 是進地獄看一眼就回來，rods:分鐘 是進地獄找要塞、拿烈焰棒，最多待這麼久，debris:分鐘 是進地獄挖遠古遺骸，loot:分鐘 是去堡壘遺跡開箱子找升級模板，
//! ? 加指令是問後面可以接什麼，lock 是試物品欄有沒有鎖住，dig 是往下挖一格，手上才有東西，
//! delve:幾 是從家旁邊往地底挖、找岩漿做黑曜石，最多做幾段，grave:幾 是傳送到第幾個墓碑拿回東西。例如 menu sf 11 /rpgshop
use crate::act::Try;
use azalea::{BlockPos, core::direction::Direction, prelude::*, registry::item::{ItemComponentsExt, ItemStack, components::{CustomName, ItemName, Lore}}, protocol::packets::game::{ClientboundGamePacket, ServerboundPlayerAction, ServerboundCommandSuggestion, s_player_action::Action}};

/// 要依序做的事：數字是點那一格，其他是打開選單
pub fn asked() -> Option<Vec<String>> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    (a.first()? == "menu").then(|| a[1..].to_vec())
}

pub async fn show(bot: Client, todo: Vec<String>) {
    if let Err(e) = look(&bot, &todo).await { println!("看不了選單：{e}"); }
    if let Ok(open) = bot.get_container() && open.id() != 0 { open.send_close(); }
    bot.wait_ticks(10).await;
    bot.disconnect();
}

async fn look(bot: &Client, todo: &[String]) -> Try {
    bot.wait_ticks(60).await; // 等外掛載入這個玩家的資料
    for what in todo {
        println!("== {what}");
        if let Some(n) = what.strip_prefix("cast").and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=8).contains(n)) {
            cast(bot, n).await?;
            continue;
        }
        // 按 F 之後切換幾格，看伺服器會不會把手換回來
        if what == "lock" {
            bot.set_selected_hotbar_slot(4);
            bot.wait_ticks(10).await;
            press_f(bot);
            for slot in [8, 5, 0] {
                bot.wait_ticks(15).await;
                bot.set_selected_hotbar_slot(slot);
                bot.wait_ticks(15).await;
                println!("  換到第 {} 格，手上是第 {} 格", slot + 1, bot.selected_hotbar_slot()? + 1);
            }
            press_f(bot);
            bot.wait_ticks(15).await;
            continue;
        }
        // 問伺服器一個指令後面可以接什麼，不會執行
        if let Some(cmd) = what.strip_prefix('?') {
            bot.write_packet(ServerboundCommandSuggestion { id: 1, command: cmd.into() });
            bot.wait_ticks(20).await;
            continue;
        }
        // 在本機測試伺服器把難得遇到的事各試一次
        if what == "trial" || what.starts_with("trial:") { crate::trial::run(bot, what.strip_prefix("trial:").unwrap_or("")).await?; continue; }
        // 蓋家、把東西放進箱子、出門
        if what == "build" { crate::home::build(bot).await?; continue; }
        // 蓋莊園：estate 是選下一樣並列出缺什麼，raise:秒數 是照圖蓋，make:東西=幾個 是合成，
        // log:幾個、sand:幾個 是去砍樹、挖沙，stone:幾個、slate:幾個 是到地底挖石頭和深板岩，glass:幾個 是燒玻璃，to:x,y,z 是走過去，up:幾格 是墊高，down:幾格 是往下挖
        // 莊園以前沒整過地：拆掉、整平，再一樣一樣蓋回來。後面接 visit 就馬上開始
        if what == "raze" { crate::build::raze(bot)?; continue; }
        // 前面的指令被說沒有權限的話，開工單請管理員開放
        if what == "ticket:test" { crate::ticket::test(bot).await?; continue; }
        if what == "ticket" { crate::ticket::file(bot).await; continue; }
        // 走到抽獎箱前面點一下，看伺服器怎麼說。身上有鑰匙就真的抽
        if what == "crate" { crate::lucky::probe(bot, &crate::see::Fence { farms: crate::farm::load(), ..Default::default() }).await?; continue; }
        if what == "estate" { crate::build::choose(bot).await?; continue; }
        if let Some((cmd, arg)) = what.split_once(':') {
            use azalea::registry::builtin::{BlockKind, ItemKind};
            let fence = crate::see::Fence { farms: crate::farm::load(), lit: crate::light::load(), ..Default::default() };
            let n = arg.parse::<i32>().unwrap_or(0);
            let did = match cmd {
                "raise" => crate::build::work(bot, n as u64).await.map(|_| ()),
                "make" => match arg.split_once('=') { Some((k, n)) => { let n: i32 = n.parse()?; let have = crate::stock::bag(bot)?.get(k).copied().unwrap_or(0); if crate::stock::known(k) { crate::stock::make(bot, k, (n - have).max(0)).await } else { crate::build::make(bot, k, n).await } } None => Err("要寫 make:東西=幾個".into()) },
                "log" => crate::home::gather(bot, &fence, BlockKind::OakLog, ItemKind::OakLog, n).await,
                "sand" => crate::home::gather(bot, &fence, BlockKind::Sand, ItemKind::Sand, n).await,
                "to" => match arg.split(',').filter_map(|n| n.parse().ok()).collect::<Vec<i32>>()[..] { [x, y, z] => match async { crate::wings::pack(bot, BlockPos::new(x, y, z)).await?; crate::build::cross(bot, BlockPos::new(x, y, z)).await }.await { Ok(_) => crate::go::travel(bot, BlockPos::new(x, y, z), true).await, Err(e) => Err(e) }, _ => Err("要寫 to:x,y,z".into()) },
                "farm" => field(bot, n as u64).await,
                "ranch" => ranch(bot, n as u32).await,
                // 到看過最近的岩漿池做黑曜石，做到身上有幾個
                "obsidian" => match crate::nether::load().into_iter().min_by_key(|(p, _)| bot.position().map_or(0, |m| p.distance_squared_to(crate::see::block_at(m)))) { Some((p, _)) => crate::nether::obsidian(bot, &fence, p, n).await, None => Err("還不知道哪裡有岩漿".into()) },
                // 從家旁邊往地底挖，找岩漿做黑曜石，最多做幾段。stone 和 slate 是挖蓋東西的石頭和深板岩，要幾個
                "delve" | "stone" | "slate" => async {
                    let mut m = crate::nether::Miner::new(0);
                    if cmd != "delve" && !m.quarry(bot, if cmd == "stone" { ItemKind::Cobblestone } else { ItemKind::CobbledDeepslate }, n, u32::MAX)? { return Err("要 64 個以上、離家 40 格內、石鎬還能挖 200 次".into()); }
                    for _ in 0..if cmd == "delve" { n } else { 400 } {
                        if !crate::see::look(bot, &fence)?.foes.is_empty() || bot.health()? <= crate::act::HURT { crate::go::retreat(bot).await?; return Err("有怪物或受傷，先回家".into()); }
                        if bot.hunger()?.food < 18 && crate::act::has_food(bot) { crate::act::eat(bot).await?; }
                        crate::act::tidy(bot, 0, crate::see::block_at(bot.position()?)).await?;
                        if !m.step(bot, &fence, 0).await? || cmd != "delve" && !m.digs() { break; }
                    }
                    Ok(())
                }.await,
                "glass" => crate::build::glass(bot, n).await,
                "up" => { for _ in 0..n { crate::act::up(bot).await?; } Ok(()) }
                "down" => { for _ in 0..n { crate::act::down(bot).await?; } Ok(()) }
                _ => Err("沒有這個指令".into()),
            };
            if ["farm", "ranch", "obsidian", "delve", "raise", "make", "glass", "to", "log", "sand", "stone", "slate", "up", "down"].contains(&cmd) {
                match did { Ok(()) => println!("  做好了 {what}，血 {:.1}", bot.health()?), Err(e) => return Err(format!("{what} 沒做成：{e}").into()) }
                continue;
            }
        }
        // 看四周地面有沒有岩漿，記進 runs/lava.txt，不動東西
        if what == "lava" {
            let mut s = crate::nether::Scout::load();
            let had = s.count();
            for _ in 0..20 { s.look(bot)?; bot.wait_ticks(1).await; }
            println!("  多看了 {} 個區塊，一共 {} 個，知道的岩漿池：{:?}", s.count() - had, s.count(), crate::nether::load());
            println!("  附近的岩漿有幾格：y 0 以下、0 到 49、50 以上 {:?}", crate::nether::depths(bot)?);
            for (p, n) in crate::nether::buried(bot)?.into_iter().take(12) { println!("  地底的池子 {} {} {}，{n} 格", p.x, p.y, p.z); }
            continue;
        }
        // 用打火石點著傳送門
        if what == "kindle" { crate::nether::kindle(bot).await?; println!("  點著了"); continue; }
        // 把捨不得的放在家裡，走進傳送門看一眼，馬上走回來。先 visit 才會補滿血
        if what == "peek" { crate::hell::trip(bot, None).await?; println!("  看完回來了，血 {:.1}", bot.health()?); continue; }
        // 進地獄找要塞、打烈焰人拿烈焰棒，最多待幾分鐘
        // pearls 是去找終界使者拿珍珠，end 是丟終界之眼找要塞、補滿傳送門、進終界看一眼；dragon 是一樣的路，進去以後打龍
        if let Some((goal, m)) = [("rods:", crate::blaze::Goal::Rods), ("pearls:", crate::blaze::Goal::Pearls), ("debris:", crate::blaze::Goal::Debris), ("loot:", crate::blaze::Goal::Loot), ("end:", crate::blaze::Goal::Gate), ("dragon:", crate::blaze::Goal::Gate), ("wings:", crate::blaze::Goal::Gate)].iter().find_map(|(k, g)| Some((*g, what.strip_prefix(k)?))) {
            crate::end::FIGHT.store(what.starts_with("dragon:"), std::sync::atomic::Ordering::Relaxed);
            crate::end::WINGS.store(what.starts_with("wings:"), std::sync::atomic::Ordering::Relaxed);
            crate::hell::trip(bot, Some((goal, m.parse()?))).await?;
            println!("  回來了，血 {:.1}", bot.health()?);
            continue;
        }
        // aim:小的角落和大的角落，六個數字用逗號隔開。只選領地範圍、看價錢，不買
        if let Some(n) = what.strip_prefix("aim:") {
            let n: Vec<i32> = n.split(',').map(|n| n.trim().parse()).collect::<Result<_, _>>()?;
            crate::claim::aim(bot, &n.try_into().map_err(|_| "要六個數字")?).await?;
            continue;
        }
        // whole:小的角落和大的角落，是把全部的領地併成這一塊，會花金幣，舊的不退錢
        if let Some(n) = what.strip_prefix("whole:") {
            let n: Vec<i32> = n.split(',').map(|n| n.trim().parse()).collect::<Result<_, _>>()?;
            println!("  併領地：{:?}", crate::deed::whole(bot, &n.try_into().map_err(|_| "要六個數字")?).await.map_err(|e| e.to_string()));
            continue;
        }
        // 從家往地底挖狩獵點，躲在石頭裡用火球打普通怪練等級，最多幾分鐘
        if let Some(m) = what.strip_prefix("hunt:") {
            let exp = || crate::menu::RPG.lock().unwrap().lines.join("　");
            read(bot).await?;
            println!("  狩獵前：{}", exp());
            let did = crate::hunt::trip(bot, &crate::see::Fence { farms: crate::farm::load(), ..Default::default() }, m.parse()?).await;
            read(bot).await?;
            println!("  狩獵後：{}，血 {:.1}", exp(), bot.health()?);
            if let Err(e) = did { println!("  狩獵：{e}"); }
            continue;
        }
        // 去湖邊把水桶裝滿
        if what == "fill" { crate::farm::fill(bot, &crate::see::Fence { farms: crate::farm::load(), ..Default::default() }).await?; println!("  水桶滿了"); continue; }
        // 在家做打火石和鑽石鎬
        if what == "tools" { println!("  做了 {:?}", crate::nether::tools(bot).await?); continue; }
        // 有屬性點和技能點就自己點，會真的花掉
        if what == "points" { read(bot).await?; println!("  點了 {:?}", crate::points::spend(bot).await?); continue; }
        // 柵欄門四周現在是什麼方塊，只看不動
        if what == "gates" {
            for g in crate::build::gates(bot)? {
                println!("  門 {} {} {}", g.x, g.y, g.z);
                for y in 0..3 { for z in -2..10 {
                    let row: Vec<String> = (-3..4).map(|x| crate::act::block(bot, g + azalea::BlockPos::new(x, y, z)).map_or("?".into(), |s| BlockKind::from(s).to_str().trim_start_matches("minecraft:").to_string())).collect();
                    println!("  y{} z{} {}", g.y + y, g.z + z, row.join(" "));
                } }
            }
            continue;
        }
        // 附近有哪些動物，在哪裡
        if what == "animals" { for e in crate::see::animals(bot)? { let p = e.position()?; println!("  {} 編號 {:?} 在 {:.1} {:.1} {:.1}", e.kind()?.to_str(), e.minecraft_id(), p.x, p.y, p.z); } continue; }
        if what == "till" { till(bot).await?; continue; }
        // 把已經載入的地方地面多高、是什麼，記進 runs/ground.txt，找蓋東西的平地用
        if what == "land" { println!("  量了 {} 格", crate::build::survey(bot)?); continue; }
        if what == "gear" { for l in crate::act::gear(bot)? { println!("  {l}"); } continue; }
        // 穿上最好的護甲，跟玩的時候一樣
        if what == "wear" { println!("  穿上 {} 件", crate::act::wear(bot, crate::see::block_at(bot.position()?)).await?); continue; }
        // toss:東西 是把背包裡這種東西全部丟進伺服器的垃圾桶，會永遠消失。有名字的不丟
        if let Some(k) = what.strip_prefix("toss:") {
            let menu = bot.menu()?;
            let all: Vec<_> = menu.player_slots_range().enumerate().filter_map(|(n, i)| menu.slot(i).filter(|s| s.is_present() && title(s).is_none() && s.kind().to_str().trim_start_matches("minecraft:") == k).map(|s| (n, s.kind()))).collect();
            println!("  {k} 有 {} 格，丟進垃圾桶：{:?}", all.len(), crate::act::bin(bot, &all).await);
            continue;
        }
        if let Some(what) = what.strip_prefix("take:") { crate::home::take(bot, what).await?; continue; }
        if what == "store" { crate::home::store(bot).await?; continue; }
        // 印出家裡和門口有哪些方塊，座標從屋子中間算
        if what == "house" {
            let h = crate::home::load().ok_or("沒有家")?;
            // 每一層從北到南的圖：石是鵝卵石，其他用第一個字母，．是空氣
            for y in -2..=3 { println!("  第 {y} 層"); for z in -3..=3 { println!("    {}", (-3..=3).map(|x| crate::act::block(bot, h.0 + BlockPos::new(x, y, z)).map_or("？".into(), |s| { let k = azalea::registry::builtin::BlockKind::from(s); if s.is_air() { "．".to_string() } else if k == azalea::registry::builtin::BlockKind::Cobblestone { "石".into() } else { format!("{} ", &k.to_str()[10..11]) } })).collect::<String>()); } }
            for z in -1..=4 { for y in 0..3 { for x in -1..=1 {
                let s = crate::act::block(bot, h.0 + BlockPos::new(x, y, z))?;
                if !s.is_air() && (z != 2 || x == 0) { println!("  {x},{y},{z}：{s:?}"); }
            } } }
            continue;
        }
        // 試清理用：在走道放一塊土，當成別人偷放的
        if what == "junk" { crate::home::junk(bot).await?; continue; }
        // 試修理用：打破自己家的一塊，座標從屋子中間算
        if let Some(at) = what.strip_prefix("break:") {
            let n: Vec<i32> = at.split(',').filter_map(|n| n.parse().ok()).collect();
            let (Some(h), &[x, y, z]) = (crate::home::load(), &n[..]) else { return Err("沒有家，或座標不是三個數字".into()) };
            crate::act::break_block(bot, h.0 + BlockPos::new(x, y, z)).await?;
            println!("  打破了 {at}");
            continue;
        }
        // 前面的場次完成過任務，回家想下一樣要蓋什麼並開始蓋
        if what == "visit" || what == "grow" { println!("  {}", if crate::home::visit(bot).await? { "回過家了" } else { "回不了家" }); continue; }
        if what == "leave" { crate::home::leave(bot).await?; continue; }
        // 照玩的時候那樣用魔法：最多等 40 秒，看到 5 格外的怪物就打
        if what == "magic" {
            let fence = crate::see::Fence { farms: crate::farm::load(), ..Default::default() };
            for t in 0..800 {
                bot.wait_ticks(1).await;
                let Some(f) = crate::magic::marks(bot)?.into_iter().next().filter(|f| f.0 >= 5.) else { continue };
                println!("  等了 {} 秒，看到 {:.1} 格外的怪物，血 {:.1}", t / 20, f.0, bot.health()?);
                println!("  放了 {} 次，血 {:.1}，還在技能模式：{}", crate::magic::duel(bot, &fence).await?, bot.health()?, crate::magic::on(bot)?);
                break;
            }
            continue;
        }
        // grave:幾 是快速拿回第幾個墓碑（從 0 算），旁邊有精英怪就等 15 秒再試，最多 4 次
        if let Some(n) = what.strip_prefix("grave:").and_then(|n| n.parse().ok()) {
            for _ in 0..4 { match loot(bot, n).await { Ok(()) => break, Err(e) => { println!("  {e}"); bot.wait_ticks(300).await; } } }
            continue;
        }
        if what == "grave" { grave(bot).await?; continue; }
        // 等 10 秒，脫離戰鬥才能用指令
        if what == "wait" { bot.wait_ticks(200).await; continue; }
        // 拿最強的武器打 30 秒身邊的怪物，死了就停
        if what == "fight" {
            println!("  {}", hands(bot)?);
            let begin = std::time::Instant::now();
            while begin.elapsed().as_secs() < 30 && bot.health()? > 0. {
                if let Some(at) = crate::act::close(bot)? { println!("  {}，血 {:.1}，{}", crate::act::fight(bot, at).await.map_or_else(|e| e.to_string(), |_| "打到了".into()), bot.health()?, hands(bot)?); }
                bot.wait_ticks(2).await;
            }
            continue;
        }
        if what == "dig" {
            crate::act::down(bot).await?;
            bot.wait_ticks(20).await;
            println!("  {}", hands(bot)?);
            continue;
        }
        if let Ok(n) = what.trim_start_matches(['r', 's']).parse::<usize>() {
            let open = bot.get_container()?;
            if open.id() == 0 { return Err("選單已經關了，不點".into()); }
            if n >= open.menu()?.slots().len() - 36 { return Err("那一格不在選單裡".into()); }
            if what.starts_with('r') { open.right_click(n); } else if what.starts_with('s') { open.shift_click(n); } else { open.left_click(n); }
        } else {
            if let Ok(open) = bot.get_container() && open.id() != 0 { open.send_close(); bot.wait_ticks(10).await; }
            match what.as_str() {
                "f" | "sf" => {
                    bot.set_crouching(what == "sf");
                    bot.wait_ticks(10).await;
                    press_f(bot);
                    bot.wait_ticks(10).await;
                    bot.set_crouching(false);
                }
                _ => crate::ticket::run(bot, what),
            }
        }
        bot.wait_ticks(40).await;
        print(bot)?;
    }
    Ok(())
}

fn press_f(bot: &Client) {
    bot.write_packet(ServerboundPlayerAction { action: Action::SwapItemWithOffhand, pos: BlockPos::new(0, 0, 0), direction: Direction::Down, seq: 0 });
}
/// 等選單打開，最多 2 秒。title 是標題要有的字
async fn opened(bot: &Client, title: &str) -> Try {
    for _ in 0..40 {
        bot.wait_ticks(1).await;
        if let Ok(o) = bot.get_container() && o.id() != 0 && o.title()?.is_some_and(|t| t.to_string().contains(title)) && o.menu()?.slots().iter().any(|i| i.is_present()) { return Ok(()); }
    }
    Err(format!("「{title}」沒有打開").into())
}
/// 墓碑列表是空的
pub const EMPTY: &str = "沒有墓碑";
/// 背包裝不下，還有東西留在墓碑裡
pub const MORE: &str = "墓碑裡還有東西，背包裝不下";
/// 快速拿回第 n 個墓碑的東西：傳過去，旁邊有精英怪或苦力怕就馬上回家，沒有就兩三秒拿完回家。
/// 真的發生過：站著慢慢拿，拿到一半又被打死
pub async fn loot(bot: &Client, n: usize) -> Try {
    crate::ticket::run(bot, "/graves");
    opened(bot, "墓碑列表").await?;
    // 空的格子，或拿來當底的玻璃，就是沒有墓碑
    if bot.get_container()?.menu()?.slot(n).is_none_or(|s| s.is_empty() || s.kind().to_str().contains("glass")) { return Err(EMPTY.into()); }
    bot.get_container()?.left_click(n);
    opened(bot, "Grave").await?;
    let from = bot.position()?;
    bot.get_container()?.left_click(1usize);
    for _ in 0..200 { bot.wait_ticks(1).await; if bot.position()?.distance_to(from) > 3. { break; } }
    if let Ok(o) = bot.get_container() && o.id() != 0 { o.send_close(); }
    let mut head = None;
    for _ in 0..30 {
        bot.wait_ticks(1).await;
        let me = crate::see::block_at(bot.position()?);
        let world = bot.world()?;
        let world = world.read();
        head = (-4..=4).flat_map(|x| (-4..=4).flat_map(move |y| (-4..=4).map(move |z| me + BlockPos::new(x, y, z))))
            .filter(|&p| world.get_block_state(p).is_some_and(|s| s.to_trait().id().contains("player"))).min_by_key(|p| p.distance_squared_to(me));
        if head.is_some() { break; }
    }
    bot.wait_ticks(3).await; // 等旁邊的怪物送來
    let (me, hell) = (bot.position()?, crate::hell::inside(bot)?); // 在地獄的話，什麼怪物都危險
    let near = crate::act::elites(bot, 10.)?.len() + crate::see::foes(bot)?.iter().filter(|(e, k)| (hell || *k == mc_self_learn::world::Kind::Creeper) && e.position().is_ok_and(|p| p.distance_to(me) < 8.)).count();
    if near > 0 { crate::ticket::run(bot, "/home estate"); bot.wait_ticks(60).await; return Err(format!("墓碑旁邊有 {near} 隻危險的怪物，先回家").into()); }
    let head = head.ok_or("身邊沒有墓碑")?;
    let d = azalea::bot::direction_looking_at(bot.eye_position()?, head.center());
    bot.set_direction(d.y_rot(), d.x_rot());
    bot.wait_ticks(1).await;
    bot.block_interact(head);
    opened(bot, "Grave").await?;
    let open = bot.get_container()?;
    let slots = open.menu()?.slots();
    for (i, _) in slots[..slots.len() - 36].iter().enumerate().filter(|(_, s)| s.is_present()) { open.shift_click(i); if i % 4 == 3 { bot.wait_ticks(1).await; } }
    bot.wait_ticks(5).await;
    // 真的發生過：背包 36 格都滿了，鑽石胸甲、頭盔和盾牌還留在墓碑裡，差點當成撿完了
    let more = open.menu().is_ok_and(|m| { let s = m.slots(); s[..s.len() - 36].iter().any(|i| i.is_present()) });
    open.send_close();
    for _ in 0..15 {
        let at = bot.position()?;
        crate::ticket::run(bot, "/home estate");
        for _ in 0..20 { bot.wait_ticks(1).await; if bot.position()?.distance_to(at) > 20. { break; } }
        if bot.position()?.distance_to(at) > 20. { break; }
    }
    bot.wait_ticks(20).await;
    println!("  背包有 {} 格，血 {:.1}", bot.menu()?.slots()[1..].iter().filter(|i| i.is_present()).count(), bot.health()?);
    if more { Err(MORE.into()) } else { Ok(()) }
}
/// 找身邊 4 格內的墓碑（玩家頭顱），點右鍵；沒拿到東西就看打開了什麼
async fn grave(bot: &Client) -> Try {
    bot.wait_ticks(60).await; // 等傳送完、四周載入
    let me = crate::see::block_at(bot.position()?);
    let head = {
        let world = bot.world()?;
        let world = world.read();
        let mut all: Vec<BlockPos> = (-4..=4).flat_map(|x| (-4..=4).flat_map(move |y| (-4..=4).map(move |z| me + BlockPos::new(x, y, z))))
            .filter(|&p| world.get_block_state(p).is_some_and(|s| s.to_trait().id().contains("player"))).collect();
        all.sort_by_key(|p| { let d = *p - me; d.x * d.x + d.y * d.y + d.z * d.z });
        all.first().copied()
    };
    println!("  站在 {} {} {}，血 {:.1}，墓碑在 {head:?}", me.x, me.y, me.z, bot.health()?);
    let Some(head) = head else { return Err("身邊沒有墓碑".into()) };
    let d = azalea::bot::direction_looking_at(bot.eye_position()?, head.center());
    bot.set_direction(d.y_rot(), d.x_rot());
    bot.wait_ticks(3).await;
    bot.block_interact(head);
    bot.wait_ticks(30).await;
    print(bot)?;
    // 打開的是墓碑就全部拿回來
    let open = bot.get_container()?;
    if open.id() == 0 { return Ok(()); }
    if !open.title()?.is_some_and(|t| t.to_string().contains("Grave")) { return Err("打開的不是墓碑".into()); }
    let slots = open.menu()?.slots();
    for n in (0..slots.len() - 36).filter(|&n| slots[n].is_present()) { open.shift_click(n); bot.wait_ticks(4).await; }
    bot.wait_ticks(20).await;
    open.send_close();
    bot.wait_ticks(10).await;
    let menu = bot.menu()?;
    println!("  拿回來以後，背包：{}", menu.slots().iter().filter(|i| i.is_present()).map(|i| title(i).unwrap_or(format!("{}×{}", i.kind().to_str().trim_start_matches("minecraft:"), i.count()))).collect::<Vec<_>>().join("、"));
    Ok(())
}
/// 已經在技能模式裡：20 秒內對看得到的怪物一直放技能列第 n 格
async fn cast(bot: &Client, n: u8) -> Try {
    let (begin, mut last) = (std::time::Instant::now(), None::<std::time::Instant>);
    while begin.elapsed().as_secs() < 20 && bot.health()? > 0. {
        if let Some(who) = aim(bot)? && last.is_none_or(|t| t.elapsed().as_millis() > 3300) {
            bot.wait_ticks(2).await; // 等伺服器收到新的方向
            println!("  放第 {n} 格，對準 {who}，血 {:.1}", bot.health()?);
            bot.set_selected_hotbar_slot(n - 1);
            last = Some(std::time::Instant::now());
        }
        bot.wait_ticks(1).await;
    }
    if last.is_none() { println!("  20 秒都沒看到怪物"); }
    Ok(())
}
/// 看向 25 格內看得到的最近的怪物，回傳是什麼、多遠
fn aim(bot: &Client) -> azalea::Result<Option<String>> {
    let eye = bot.eye_position()?;
    let mut all = vec![];
    for (e, kind) in crate::see::foes(bot)? {
        let (Ok(p), Ok(size)) = (e.position(), e.dimensions()) else { continue };
        let p = p.up(size.height as f64 / 2.);
        let far = p.distance_to(eye);
        let world = bot.world()?;
        let world = world.read();
        if far <= 25. && crate::magic::clear(|p| world.get_block_state(p), eye, p) { all.push((far, format!("{kind:?} {:?}，{far:.1} 格", e.minecraft_id().ok()), p)); }
    }
    let Some((_, name, p)) = all.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)) else { return Ok(None) };
    let d = azalea::bot::direction_looking_at(eye, p);
    bot.set_direction(d.y_rot(), d.x_rot());
    Ok(Some(name))
}
fn hands(bot: &Client) -> azalea::Result<String> {
    Ok(format!("右手「{}」左手「{}」", words(&bot.get_held_item()?), bot.menu()?.slot(45usize).map_or(String::new(), words)))
}

/// 伺服器送來的、可能跟選單有關的東西
pub fn heard(p: &ClientboundGamePacket) {
    use ClientboundGamePacket::*;
    match p {
        SetActionBarText(t) => println!("  畫面下方：{}", t.text),
        SetTitleText(t) => println!("  畫面中間：{}", t.text),
        ShowDialog(d) => println!("  收到表單：{:?}", d.dialog),
        BossEvent(e) => println!("  上方血條：{}", format!("{e:?}").chars().take(200).collect::<String>()),
        SetHeldSlot(s) => println!("  伺服器把手換到第 {} 格", s.slot + 1),
        AddEntity(e) => println!("  出現 {:?}", e.entity_type),
        SystemChat(c) if c.overlay => println!("  畫面下方：{}", c.content),
        TabList(t) => println!("  Tab 畫面：{} ／ {}", t.header.to_string().replace('\n', "｜"), t.footer.to_string().replace('\n', "｜")),
        DamageEvent(e) => println!("  受傷：{:?} 被 {:?} 打", e.entity_id, e.source_cause_id),
        LevelParticles(e) => println!("  粒子：{}", format!("{:?}", e.particle).chars().take(60).collect::<String>()),
        CommandSuggestions(c) => println!("  可以接：{}", c.suggestions.list().iter().map(|s| s.text()).collect::<Vec<_>>().join("、")),
        GameEvent(e) => println!("  遊戲事件：{e:?}"),
        Login(l) => println!("  遊戲模式：{:?}", l.common.game_type),
        SetExperience(e) => println!("  經驗條：{} 級 {:.2}", e.experience_level, e.experience_progress),
        SetObjective(_) | SetDisplayObjective(_) | CustomPayload(_) | ContainerSetSlot(_) | ContainerSetContent(_) | SetPlayerInventory(_) | Cooldown(_) | UpdateAttributes(_) =>
            println!("  收到：{}", format!("{p:?}").chars().take(260).collect::<String>()),
        _ => {}
    }
}

/// 角色的 RPG 狀態，從 /foila 的選單讀來的。lines 是等級、職業、點數，skills 是技能列 1～8
#[derive(Clone, Default, PartialEq)]
pub struct Rpg { pub lines: Vec<String>, pub skills: Vec<String> }
pub static RPG: std::sync::Mutex<Rpg> = std::sync::Mutex::new(Rpg { lines: vec![], skills: vec![] });

/// 選單的一格如果寫著角色狀態就記下來
fn note(rpg: &mut Rpg, lore: &[String]) {
    if let Some(n) = lore.iter().position(|l| l.starts_with("等級 ") && l.contains("經驗")) { rpg.lines = lore[n..].to_vec(); }
    let bar: Vec<String> = lore.iter().filter_map(|l| l.split_once('：')).filter(|(n, _)| n.parse::<u8>().is_ok()).map(|(_, s)| s.to_string()).collect();
    if bar.len() == 8 { rpg.skills = bar; }
}

/// 開 /foila 的選單，讀角色狀態給畫面用。不會點任何東西
pub async fn read(bot: &Client) -> Try {
    for what in ["/foila hub", "/foila menu"] {
        crate::ticket::run(bot, what);
        for _ in 0..40 {
            bot.wait_ticks(1).await;
            if bot.get_container().is_ok_and(|o| o.id() != 0) { break; }
        }
        bot.wait_ticks(5).await; // 等裡面的東西送來
        let open = bot.get_container()?;
        if open.id() == 0 { return Err(format!("{what} 沒有打開").into()); }
        for i in open.menu()?.slots() { note(&mut RPG.lock().unwrap(), &lore(&i)); }
        open.send_close();
        bot.wait_ticks(10).await;
    }
    Ok(())
}

fn print(bot: &Client) -> Try {
    let open = bot.get_container()?;
    if open.id() == 0 { println!("沒有打開選單"); return Ok(()); }
    { println!("選單「{}」", open.title()?.map_or(String::new(), |t| t.to_string())); }
    let slots = open.menu()?.slots();
    let end = slots.len().saturating_sub(36); // 後面 36 格是自己的背包
    for i in &slots[..end] { note(&mut RPG.lock().unwrap(), &lore(i)); }
    for (n, i) in slots[..end].iter().enumerate().filter(|(_, i)| i.is_present()) {
        println!("  {n}：{}", words(i));
    }
    Ok(())
}

/// 外掛給的東西叫什麼，普通的東西沒有
pub fn title(i: &ItemStack) -> Option<String> { i.get_component::<CustomName>().map(|n| n.name.to_string()) }
pub fn lore(i: &ItemStack) -> Vec<String> { i.get_component::<Lore>().map_or(vec![], |l| l.lines.iter().map(|t| t.to_string()).filter(|t| !t.trim().is_empty()).collect()) }
/// 東西的名字和說明
pub fn words(i: &ItemStack) -> String {
    let name = title(i).or_else(|| i.get_component::<ItemName>().map(|n| n.name.to_string()));
    let lore = lore(i);
    format!("{}×{} {}{}", i.kind().to_str().trim_start_matches("minecraft:"), i.count(), name.unwrap_or_default(), if lore.is_empty() { String::new() } else { format!("｜{}", lore.join("｜")) })
}

/// 鋤頭翻不了土的時候用：在旁邊找一塊草地，每種鋤頭站著、蹲著各點一次，看哪一種有用
async fn till(bot: &Client) -> crate::act::Try {
    use azalea::registry::builtin::{BlockKind, ItemKind};
    for hoe in [ItemKind::StoneHoe, ItemKind::IronHoe] {
        if crate::act::count(bot, &hoe.into())? == 0 { println!("  沒有 {}", hoe.to_str()); continue; }
        for low in [false, true] {
            let me = crate::see::block_at(bot.position()?);
            let mut spots = (-2..=2).flat_map(|x| (-2..=2).map(move |z| me + BlockPos::new(x, -1, z)));
            let Some(p) = spots.find(|&p| crate::act::block(bot, p).is_ok_and(|s| BlockKind::from(s) == BlockKind::GrassBlock) && crate::act::block(bot, p.up(1)).is_ok_and(|s| s.is_air()) && crate::act::aim(bot, p, true).is_ok_and(|a| a.is_some())) else { println!("  旁邊沒有空的草地"); return Ok(()) };
            bot.hold(hoe)?;
            bot.set_crouching(low);
            bot.wait_ticks(5).await;
            crate::act::face(bot, crate::act::aim(bot, p, true)?.ok_or("看不到那塊地")?).await?;
            bot.block_interact(p);
            bot.wait_ticks(20).await;
            println!("  {}，{}：{} {} {} 變成 {}", hoe.to_str(), if low { "蹲著" } else { "站著" }, p.x, p.y, p.z, BlockKind::from(crate::act::block(bot, p)?).to_str());
        }
    }
    bot.set_crouching(false);
    Ok(())
}
/// 只養動物，最多幾秒：試引動物進柵欄用的
async fn ranch(bot: &Client, secs: u32) -> crate::act::Try {
    let (mut r, begin) = (crate::ranch::Rancher::default(), std::time::Instant::now());
    // 另外記下柵欄附近的動物每一刻在哪裡，看牠從哪裡跑出去
    let (eye, gates) = (bot.clone(), crate::build::gates(bot)?);
    let watch = tokio::spawn(async move {
        let Some(g) = gates.first().copied() else { return };
        for _ in 0..secs * 10 {
            eye.wait_ticks(2).await;
            for e in crate::see::animals(&eye).unwrap_or_default() {
                let (Ok(p), Ok(id), Ok(me)) = (e.position(), e.minecraft_id(), eye.position()) else { continue };
                if (p.x - g.x as f64).abs() < 7. && (-3. ..13.).contains(&(p.z - g.z as f64)) { println!("  動物 {} 在 {:.2} {:.2} {:.2}，人在 {:.1} {:.1}", id.0, p.x, p.y, p.z, me.x, me.z); }
            }
        }
    });
    let fence = crate::see::Fence { farms: crate::farm::load(), lit: crate::light::load(), ..Default::default() };
    let mut now = 0;
    while begin.elapsed().as_secs() < secs as u64 {
        if !r.step(bot, &fence, now).await? { println!("  沒有可以做的"); break; }
        now += 2400;
    }
    bot.wait_ticks(300).await; // 做完再看 15 秒，牠還在不在
    watch.abort();
    Ok(())
}
/// 只種田，最多幾秒：試開田和用水桶用的
async fn field(bot: &Client, secs: u64) -> crate::act::Try {
    let (mut farmer, begin) = (crate::farm::Farmer::new(), std::time::Instant::now());
    while begin.elapsed().as_secs() < secs {
        let fence = crate::see::Fence { farms: farmer.farms.clone(), lit: crate::light::load(), ..Default::default() };
        let (w, me) = (crate::see::look(bot, &fence)?, crate::see::block_at(bot.position()?));
        match farmer.next(bot, &fence, &w, me, 0).await {
            Ok(crate::farm::Next::Did(what)) => println!("  {what}，在 {} {} {}", me.x, me.y, me.z),
            Ok(crate::farm::Next::Rest) => { println!("  田的事都做完了"); return Ok(()); }
            Ok(crate::farm::Next::Act(a)) => { println!("  接下來要做動作 {a}，這裡不做"); return Ok(()); }
            Err(e) => println!("  {e}"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 真伺服器選單上的字
    #[test]
    fn reads_the_character() {
        let lines = |s: &str| s.split('｜').map(String::from).collect::<Vec<_>>();
        let mut rpg = Rpg::default();
        note(&mut rpg, &lines("這是你在RPG 世界的進度（各世界群組分開計算）｜等級 2　經驗 94｜職業 法師　技能點 1｜屬性點 3（每升一級獲得）"));
        note(&mut rpg, &lines("1：火球術｜2：－｜3：－｜4：－｜5：－｜6：－｜7：－｜8：－｜按 F 進入技能模式，快捷欄 1～8 施放"));
        note(&mut rpg, &lines("主動　第 1 層　消耗 1 點｜對準心目標造成 160% 魔攻的魔法傷害｜資源 15　冷卻 3 秒｜左鍵學習"));
        assert_eq!(rpg.lines, ["等級 2　經驗 94", "職業 法師　技能點 1", "屬性點 3（每升一級獲得）"]);
        assert_eq!((rpg.skills.len(), rpg.skills[0].as_str()), (8, "火球術"));
    }
}
