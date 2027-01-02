//! 進出地獄：走進傳送門，看看四周，再走回來。走不回來就用指令傳送回家。
//! 什麼時候去見 will.rs，也可以用 menu peek、rods 或 pearls 叫
use crate::{act::{self, Try}, blaze::{self, Goal}, boxes, build, go, mood, see};
use azalea::block::{BlockState, fluid_state::{FluidKind, FluidState}};
use azalea::ecs::query::Without;
use azalea::entity::LocalEntity;
use azalea::registry::builtin::{BlockKind, EntityKind, ItemKind};
use azalea::{BlockPos, Vec3, prelude::*};
use mc_self_learn::world::Block;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// 地獄那邊的門在哪裡，和走出來站哪一格
const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/nether.txt");
/// 地獄那邊的門在哪裡，給重播頁看
pub fn gate() -> Option<Vec<i32>> { let v: Vec<i32> = std::fs::read_to_string(FILE).ok()?.split_whitespace().take(3).filter_map(|n| n.parse().ok()).collect(); (v.len() == 3).then_some(v) }
/// 進地獄前放在家裡的東西，一行一種：名字和幾格。拿回來就刪掉
const STASH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/stash.txt");
fn stashed(s: &str) -> Vec<(String, usize)> { s.lines().filter_map(|l| { let (k, n) = l.trim().split_once(' ')?; Some((k.to_string(), n.parse().ok()?)) }).collect() }
/// 站在家裡：上一趟寄放的還沒拿回來，就拿回身上。
/// 真的發生過：在地獄斷線，重連後鑽石劍和頭盔都還在箱子裡，以為裝備不齊，帶著鐵劍下去挖鐵，被精英怪打死
pub async fn redeem(bot: &Client) -> Try {
    let all = stashed(&std::fs::read_to_string(STASH).unwrap_or_default());
    if all.is_empty() { return Ok(()); }
    let chests = build::boxes(bot)?.ok_or("沒有箱子")?;
    println!("        把進地獄前寄放的拿回來：{}", all.iter().map(|a| a.0.as_str()).collect::<Vec<_>>().join("、"));
    let mut lost = vec![];
    for (k, n) in all { 
        let did = boxes::some(bot, &chests, &k, n).await;
        // 背包滿了會塞不進來，箱子卻不會說。真的發生過：以為拿完了就刪掉清單，鑽石劍還在箱子裡
        let got = k.parse::<ItemKind>().is_ok_and(|i| act::count(bot, &vec![i].into()).is_ok_and(|n| n > 0));
        if did.is_err() || !got { println!("        {k} 沒拿回來：{}", did.map_or_else(|e| e.to_string(), |_| "背包滿了或箱子裡沒有".into())); if boxes::holds(&k) > 0 || k == "mace" { lost.push(format!("{k} {n}\n")); } }
    }
    if lost.is_empty() { crate::trial::remove(STASH)?; } else { crate::trial::save(STASH, lost.concat())?; }
    Ok(())
}
/// 還有東西寄放在家裡沒拿回來
pub fn owed() -> bool { !stashed(&std::fs::read_to_string(STASH).unwrap_or_default()).is_empty() }
/// 死在地獄很難撿回來，這些先放在家裡。最強的兩把武器例外，去地獄找東西要帶著，見 trip
const DEAR: [ItemKind; 8] = [ItemKind::Diamond, ItemKind::IronIngot, ItemKind::DiamondPickaxe, ItemKind::NetheritePickaxe, ItemKind::DiamondSword, ItemKind::NetheriteSword, ItemKind::NetheriteIngot, ItemKind::Mace];
/// 出發前要做工具，背包至少空這麼多格
const ROOM: usize = 10;
/// 怪物來到幾格內就不看了
const NEAR: f64 = 12.;

/// 人在地獄嗎
pub fn inside(bot: &Client) -> azalea::Result<bool> { Ok(bot.world_name()?.to_string().ends_with("the_nether")) }

/// 拿著盾牌
pub fn shielded(bot: &Client) -> azalea::Result<bool> { Ok(bot.menu()?.slot(azalea::inventory::Player::OFFHAND_SLOT).is_some_and(|i| i.kind() == ItemKind::Shield)) }

/// 先把捨不得的東西放在家裡，進地獄再回來，再把東西拿回身上。
/// find 是去找什麼、最多幾分鐘，沒有的話看一眼就回來。找終界傳送門是在主世界走，不進地獄
pub async fn trip(bot: &Client, find: Option<(Goal, u64)>) -> Try {
    redeem(bot).await?;
    // 真的發生過：從墓碑拿回來的護甲和盾牌還在背包裡，沒穿就收進箱子，盾牌不在手上就去不成
    act::wear(bot, see::block_at(bot.position()?)).await?;
    let all = build::boxes(bot)?.ok_or("沒有箱子可以放捨不得的東西")?;
    // 真的發生過：背包滿的，石鎬做好了放不進來，到要出發才說不夠
    if act::room(bot)? < ROOM { boxes::lighten(bot, &all).await?; }
    // 石鎬不夠就先做滿。真的發生過：箱子裡沒有石鎬，以為會自己做，結果第一趟只帶了 3 把，後來剩 1 把就去不成
    if find.is_some_and(|f| f.0 != Goal::Gate) && let Err(e) = crate::manor::craft(bot, &[("stone_pickaxe".to_string(), blaze::PICKS), ("stick".to_string(), crate::trek::STICKS), ("crafting_table".to_string(), 1)].into()).await { println!("        石鎬沒做成：{e}"); }
    // 穿一件金的，豬布林就不會打人。放在記清單以前，換下來的靴子才會收進箱子
    if find.is_none_or(|f| f.0 != Goal::Gate) && let Err(e) = gild(bot, &all).await { println!("        沒有金裝可以穿：{e}"); }
    // 去地獄帶最強的兩把武器，第三把以後的收起來。只帶鐵劍的話，一次只打得贏一隻豬布獸
    let nether = find.is_some_and(|f| f.0 != Goal::Gate);
    if nether { boxes::disarm(bot, &all).await?; }
    let arms = if nether { act::arms(bot)? } else { vec![] };
    if !arms.is_empty() { println!("        帶去的武器：{}", arms.iter().map(|&k| boxes::name(k)).collect::<Vec<_>>().join("、")); }
    // 沒有像樣的武器可以帶，才帶鐵劍，箱子裡沒有就做一把
    if find.is_some() && arms.is_empty() && act::count(bot, &vec![ItemKind::IronSword].into())? == 0 && let Err(e) = crate::manor::craft(bot, &[("iron_sword".to_string(), 1)].into()).await { println!("        鐵劍沒做成：{e}"); }
    let menu = bot.menu()?;
    // 各帶了幾格，回來就拿回幾格。箱子裡本來就有的不動
    let mut kinds: Vec<ItemKind> = DEAR.into_iter().filter(|k| !arms.contains(k) && find.is_none_or(|f| !blaze::kit(*k, f.0))).collect();
    let dear = kinds.clone();
    // 去久一點的話只帶用得到的，死了才不會全部掉在那裡
    if let Some((goal, _)) = find { for s in &menu.slots()[menu.player_slots_range()] { if s.is_present() && !blaze::kit(s.kind(), goal) && !arms.contains(&s.kind()) && !kinds.contains(&s.kind()) { kinds.push(s.kind()); } } }
    let had: Vec<(ItemKind, usize)> = kinds.iter().map(|&k| (k, menu.player_slots_range().filter(|&i| menu.slot(i).is_some_and(|s| s.is_present() && s.kind() == k)).count())).filter(|a| a.1 > 0).collect();
    // 先記下來，中途斷線或死了，下次回家才知道要拿什麼
    crate::trial::save(STASH, had.iter().map(|(k, n)| format!("{} {n}\n", boxes::name(*k))).collect::<String>())?;
    boxes::stow(bot, &all, &kinds).await?;
    let mut did = Err("捨不得的東西箱子放不下，不去了".into());
    if act::count(bot, &dear.into())? == 0 {
        did = match find {
            None => peek(bot, None).await,
            Some((Goal::Gate, m)) => async { pack(bot, &all).await?; quiver(bot, &all).await?; crate::end::trip(bot, &all, m).await }.await,
            Some((Goal::Loot, _)) if !act::gilded(bot)? => Err("沒有金裝可以穿，豬布林會打人，不去堡壘遺跡".into()),
            Some(_) => async { pack(bot, &all).await?; blaze::ready(bot)?; peek(bot, find).await }.await,
        };
    }
    // 不管哪裡出錯，人還在地獄就先傳送回來
    for n in 0..3 {
        if !(inside(bot)? || crate::end::inside(bot)?) || bot.health()? <= 0. { break; }
        if let Err(e) = recall(bot).await { println!("        {e}"); if n == 2 { return Err(e); } }
    }
    if bot.health()? <= 0. { return Err("死了，東西在那邊的墓碑裡".into()); }
    // 門可能把人送到別的地方，死了會在重生點，先傳送回家再拿。傳不了又離家遠就先不拿
    go::retreat(bot).await?;
    let me = see::block_at(bot.position()?);
    if build::door().is_none_or(|d| (d - me).length_squared() > 48 * 48) { println!("        離家太遠，東西先留在箱子裡"); }
    else {
        // 拿到的先收進箱子
        if let Some((what, _)) = find.and_then(|f| f.0.prize()) && let n = act::count(bot, &what.into())? && n > 0 { println!("        帶回 {n} 個{}", find.map_or("", |f| f.0.name())); boxes::stow(bot, &all, &[what]).await?; }
        redeem(bot).await?;
        // 金的換回本來的
        act::wear(bot, see::block_at(bot.position()?)).await?;
        build::leave(bot).await?;
    }
    did
}

/// 穿上一件金的。最不擋傷害的是靴子，所以先換靴子：身上或箱子裡有就穿，不然用 4 個金錠做
async fn gild(bot: &Client, all: &[Option<BlockPos>]) -> Try {
    if act::gilded(bot)? { return Ok(()); }
    let kinds = [ItemKind::GoldenBoots, ItemKind::GoldenHelmet];
    let mine = |k: ItemKind| act::count(bot, &vec![k].into()).is_ok_and(|n| n > 0);
    let k = match kinds.into_iter().find(|&k| mine(k) || boxes::holds(&boxes::name(k)) > 0) {
        Some(k) => { if !mine(k) { boxes::some(bot, all, &boxes::name(k), 1).await?; } k }
        None => {
            if act::count(bot, &vec![ItemKind::GoldIngot].into())? + boxes::holds("gold_ingot") < 4 { return Err("金錠不到 4 個".into()); }
            crate::manor::craft(bot, &[("golden_boots".to_string(), 1)].into()).await?;
            kinds[0]
        }
    };
    act::don(bot, k).await?;
    println!("        穿上 {}", k.to_str());
    Ok(())
}
/// 搭橋圍牆的要帶幾塊
const FILL: i32 = 192;
/// 去終界要帶弓和兩組箭，箱子裡有就拿
async fn quiver(bot: &Client, all: &[Option<BlockPos>]) -> Try {
    let own = act::count(bot, &vec![ItemKind::Bow, ItemKind::Crossbow].into())?;
    let gun = if own == 0 && boxes::holds("bow") == 0 { "crossbow" } else { "bow" };
    for (k, want) in [(gun, if own > 0 { 0 } else { 1 }), ("arrow", 128)] {
        let lack = (want - act::count(bot, &vec![k.parse::<ItemKind>().map_err(|_| "沒有這種東西")?].into())?).min(boxes::holds(k));
        if lack > 0 { boxes::some(bot, all, k, (lack as usize).div_ceil(64)).await?; }
    }
    Ok(())
}
/// 路上做石鎬的石頭不到一組，要從箱子拿幾格深板岩圓石。cobble、deep 是身上的鵝卵石和深板岩圓石，兩種不能混著做。
/// 真的發生過：鵝卵石全拿去燒了，身上 22 個深板岩圓石只夠做 7 把，出不了門，箱子裡卻有 278 個
fn chips(cobble: i32, deep: i32, stored: i32) -> usize { (cobble.max(deep) < 64 && stored > 0) as usize }
/// 從箱子補滿搭橋的、吃的和鎬
async fn pack(bot: &Client, all: &[Option<BlockPos>]) -> Try {
    for (k, want, slot) in [(ItemKind::Dirt, 128, 64), (ItemKind::Cobblestone, 128, 64), (ItemKind::StonePickaxe, blaze::PICKS, 1), (ItemKind::Bread, 32, 64)] {
        let lack = want - act::count(bot, &vec![k].into())?;
        let name = boxes::name(k);
        if lack > 0 && boxes::holds(&name) > 0 { boxes::some(bot, all, &name, (lack as usize).div_ceil(slot)).await?; }
    }
    let of = |k: ItemKind| act::count(bot, &vec![k].into());
    let deep = boxes::name(ItemKind::CobbledDeepslate);
    let lack = chips(of(ItemKind::Cobblestone)?, of(ItemKind::CobbledDeepslate)?, boxes::holds(&deep) as i32);
    if lack > 0 { boxes::some(bot, all, &deep, lack).await?; }
    // 搭橋圍牆的還不夠，就拿地獄岩補。真的發生過：做石鎬用掉鵝卵石，差 2 塊去不成，箱子裡卻有 384 塊地獄岩
    for k in [ItemKind::Netherrack, ItemKind::CobbledDeepslate] {
        let (lack, name) = (FILL - act::count(bot, &act::filler())?, boxes::name(k));
        if lack > 0 && boxes::holds(&name) > 0 { boxes::some(bot, all, &name, (lack as usize).div_ceil(64)).await?; }
    }
    Ok(())
}

async fn peek(bot: &Client, find: Option<(Goal, u64)>) -> Try {
    let gate = build::portal().ok_or("還沒蓋門")?;
    let front = gate.south(2);
    build::cross(bot, front).await?;
    if see::block_at(bot.position()?) != front { go::travel(bot, front, true).await?; }
    if BlockKind::from(act::block(bot, gate)?) != BlockKind::NetherPortal { return Err("門沒有點著".into()); }
    if !act::menace(bot, act::WARY)?.is_empty() { return Err("附近有精英怪，先不進去".into()); }
    if bot.health()? < *crate::MOST.lock().unwrap() * 0.9 || bot.hunger()?.food < 18 { act::mend(bot).await?; }
    println!("        從 {} 的 {} {} {} 走進傳送門", bot.world_name()?.to_string(), gate.x, gate.y, gate.z);
    mood::tell(bot, "要進地獄了，好緊張".into());
    act::walk(bot, gate.south(1)).await?;
    if !through(bot, gate, false).await? { act::walk(bot, gate.south(1)).await?; return Err("在門裡站了 20 秒，沒有傳送".into()); }
    let hp = bot.health()?;
    if let Err(e) = report(bot) { println!("        看不到四周：{e}"); }
    if let Some((goal, m)) = find {
        out(bot).await?;
        if goal == Goal::Debris { crate::dig::debris(bot, crate::smith::wants(bot)?.clamp(1, 20) + act::count(bot, &vec![ItemKind::AncientDebris].into())?, m).await?; } else { blaze::hunt(bot, goal, m).await?; }
        if let Some((what, _)) = goal.prize() { mood::tell(bot, format!("我拿到 {} 個{}了！", act::count(bot, &what.into())?, goal.name())); }
        return Ok(());
    }
    if let Err(e) = back(bot, hp).await {
        if bot.health()? <= 0. { return Err("死在地獄裡了".into()); }
        println!("        走不回去：{e}。用指令傳送");
        recall(bot).await?;
    }
    // 站在門裡的話先走出來，不然又會被送走
    let me = see::block_at(bot.position()?);
    let out = { let world = bot.world()?; let world = world.read(); exits(|p| world.get_block_state(p), me).first().copied() };
    if let Some((into, out)) = out && BlockKind::from(act::block(bot, me)?) == BlockKind::NetherPortal { if me != into { act::walk(bot, into).await?; } act::walk(bot, out).await?; }
    println!("        回到家這邊了，血 {:.1}", bot.health()?);
    mood::tell(bot, "回來了，還是家裡好".into());
    Ok(())
}

/// 記下門的位置，走出來。回傳門裡和門外站哪一格
async fn out(bot: &Client) -> Try<(BlockPos, BlockPos)> {
    let me = see::block_at(bot.position()?);
    let all = { let world = bot.world()?; let world = world.read(); exits(|p| world.get_block_state(p), me) };
    let &(into, out) = all.first().ok_or("門旁邊沒有安全的地方可以站")?;
    crate::trial::save(FILE, format!("{} {} {} {} {} {}\n", into.x, into.y, into.z, out.x, out.y, out.z))?;
    println!("        門在 {} {} {}，走到 {} {} {} 看看", into.x, into.y, into.z, out.x, out.y, out.z);
    if me != into { act::walk(bot, into).await?; }
    act::walk(bot, out).await?;
    Ok((into, out))
}
/// 走出來轉頭看一圈，再走回門裡。有危險就馬上回去
async fn back(bot: &Client, hp: f32) -> Try {
    let (into, _) = out(bot).await?;
    // 離開門超過半秒，再走進去伺服器才會送人，所以至少站 15 tick
    let mut scared = false;
    for t in 0..60 {
        if t % 15 == 0 { bot.set_direction(t as f32 * 6., 5.); }
        bot.wait_ticks(1).await;
        scared |= bot.health()? < hp - 0.5 || piglins(bot)? || !act::menace(bot, act::WARY)?.is_empty() || crate::magic::seen(bot)?.first().is_some_and(|f| f.0 < NEAR);
        if scared && t >= 15 { println!("        有怪物，不看了，血 {:.1}", bot.health()?); break; }
    }
    // 剛到的時候生物還沒載入，看完才數。真的發生過：一到就數，說一隻也沒有，其實旁邊有豬布林蠻兵
    let mobs = crowd(bot)?;
    println!("        48 格內的生物：{}", if mobs.is_empty() { "沒有".into() } else { mobs.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join("、") });
    if !through(bot, into, true).await? { return Err("在門裡站了 20 秒，沒有傳送".into()); }
    Ok(())
}

/// 走進門裡的 into 那格站好，等伺服器把人送走，要站滿 4 秒。被撞開就再走進來，最多 20 秒，回傳有沒有送走。
/// home 是同時也用指令傳送回家，哪個快就用哪個
async fn through(bot: &Client, into: BlockPos, home: bool) -> Try<bool> {
    let here = bot.world_name()?;
    let begin = Instant::now();
    let mut asked = 6; // 6 秒還沒走才開始用指令
    while begin.elapsed() < Duration::from_secs(20) {
        // 走到一半就被送走的話，會說被推開了，不用管
        if bot.position().is_ok_and(|p| see::block_at(p) != into) { let _ = act::walk(bot, into).await; }
        if bot.world_name().is_ok_and(|w| w != here) { bot.walk(azalea::WalkDirection::None); bot.set_jumping(false); return arrive(bot).await.map(|_| true); }
        if bot.health().is_ok_and(|h| h <= 0.) { return Err("死了".into()); }
        if home && begin.elapsed().as_secs() >= asked { asked += 3; crate::ticket::run(bot, "/home estate"); }
        bot.wait_ticks(1).await;
    }
    Ok(false)
}

/// 換了世界以後，等伺服器送來位置和四周的方塊，最多 30 秒
pub async fn arrive(bot: &Client) -> Try {
    for _ in 0..600 {
        bot.wait_ticks(1).await;
        let (Ok(p), Ok(world)) = (bot.position(), bot.world()) else { continue };
        // 剛換的時候位置是 0 0 0
        if p.distance_to(Vec3::ZERO) < 0.1 { continue; }
        let me = see::block_at(p);
        let ready = { let world = world.read(); [me, me.north(16), me.south(16), me.east(16), me.west(16)].iter().all(|&q| world.get_block_state(q).is_some()) };
        if ready { bot.wait_ticks(10).await; return Ok(()); }
    }
    Err("換了世界，四周一直沒有載入".into())
}

/// 用指令傳送回家。剛被打過伺服器不給傳，就每 2 秒再試，最多 40 秒
pub async fn recall(bot: &Client) -> Try { call(bot, 20).await }
/// 同上，試 n 次，一次 2 秒
pub async fn call(bot: &Client, n: usize) -> Try {
    let here = bot.world_name()?;
    for _ in 0..n {
        crate::ticket::run(bot, crate::trial::back());
        for _ in 0..40 {
            bot.wait_ticks(1).await;
            if bot.world_name().is_ok_and(|w| w != here) { return arrive(bot).await; }
        }
        if bot.health().is_ok_and(|h| h <= 0.) { return Err("死了".into()); }
    }
    Err("傳送不回家".into())
}

/// 旁邊有野豬人。沒穿金裝牠們就會打人，在主世界才不用理
fn piglins(bot: &Client) -> azalea::Result<bool> {
    if act::gilded(bot)? { return Ok(false); }
    let me = bot.position()?;
    Ok(see::near::<Without<LocalEntity>>(bot)?.iter().any(|e| e.kind().is_ok_and(|k| k == EntityKind::Piglin) && e.position().is_ok_and(|p| p.distance_to(me) < 16.)))
}

/// 會燒到人的
fn hot(s: BlockState) -> bool { FluidState::from(s).kind == FluidKind::Lava || matches!(BlockKind::from(s), BlockKind::Fire | BlockKind::SoulFire | BlockKind::MagmaBlock) }
/// 附近的傳送門可以怎麼走出來：從門的哪一格，走到旁邊哪一格。旁邊要站得住、頭上空著，
/// 2 格內會燒到人的東西越少越前面，再來挑近的
fn exits(at: impl Fn(BlockPos) -> Option<BlockState>, me: BlockPos) -> Vec<(BlockPos, BlockPos)> {
    let gate = |p| at(p).is_some_and(|s| BlockKind::from(s) == BlockKind::NetherPortal);
    let free = |p| at(p).is_some_and(|s| see::solid(s).is_none());
    let firm = |p| at(p).is_some_and(|s| see::solid(s).is_some_and(|b| b != Block::Water));
    let heat = |p: BlockPos| (-2..=2).flat_map(|x| (-1..=2).flat_map(move |y| (-2..=2).map(move |z| p + BlockPos::new(x, y, z)))).filter(|&q| at(q).is_some_and(hot)).count();
    let mut all = vec![];
    for x in -3..=3 { for y in -3..=3 { for z in -3..=3 {
        let p = me + BlockPos::new(x, y, z);
        if !gate(p) || gate(p.down(1)) { continue; } // 只看最下面那排
        for n in [p.north(1), p.south(1), p.east(1), p.west(1)] {
            if free(n) && free(n.up(1)) && firm(n.down(1)) { all.push((heat(n), (n - me).length_squared(), p, n)); }
        }
    } } }
    all.sort_by_key(|a| (a.0, a.1));
    all.into_iter().map(|a| (a.2, a.3)).collect()
}

/// 印出這裡是什麼地方：生態系、16 格內最多的方塊、附近的生物，再講一句感想。只給人看，她不會拿來找路
fn report(bot: &Client) -> azalea::Result<()> {
    let me = see::block_at(bot.position()?);
    let (biome, mut kinds) = {
        let world = bot.world()?;
        let world = world.read();
        let mut n = BTreeMap::<BlockKind, i32>::new();
        for x in -16..=16 { for y in -10..=10 { for z in -16..=16 {
            if let Some(s) = world.get_block_state(me + BlockPos::new(x, y, z)) && !s.is_air() { *n.entry(s.into()).or_default() += 1; }
        } } }
        (world.get_biome(me).map_or("不知道".into(), |b| format!("{b:?}").to_lowercase()), n.into_iter().collect::<Vec<_>>())
    };
    kinds.sort_by_key(|k| -k.1);
    let short = |s: &str| s.trim_start_matches("minecraft:").to_string();
    println!("        到了 {}：{} {} {}，生態系 {biome}，血 {:.1}", bot.world_name()?.to_string(), me.x, me.y, me.z, bot.health()?);
    println!("        16 格內：{}", kinds.iter().take(10).map(|(k, n)| format!("{} {n}", short(k.to_str()))).collect::<Vec<_>>().join("、"));
    let mobs = crowd(bot)?;
    let lava = kinds.iter().find(|k| k.0 == BlockKind::Lava).map_or(0, |k| k.1);
    mood::tell(bot, thought(&biome, lava, mobs.contains_key("ghast")).into());
    Ok(())
}
/// 48 格內有哪些生物，各幾隻
fn crowd(bot: &Client) -> azalea::Result<BTreeMap<String, i32>> {
    let mut mobs = BTreeMap::<String, i32>::new();
    for e in see::near::<Without<LocalEntity>>(bot)? {
        let (Ok(k), Ok(p)) = (e.kind(), e.position()) else { continue };
        if p.distance_to(bot.position()?) < 48. { *mobs.entry(format!("{}{}", if see::named(&e) { "有名字的 " } else { "" }, k.to_str().trim_start_matches("minecraft:"))).or_default() += 1; }
    }
    Ok(mobs)
}
/// 看到這個地方的感想
fn thought(biome: &str, lava: i32, ghast: bool) -> &'static str {
    match biome {
        _ if ghast => "天上有一個白白的一直在看我…",
        _ if lava >= 60 => "哇，到處都是岩漿，千萬不能掉下去",
        b if b.contains("crimson") => "紅色的森林，蘑菇比樹還高",
        b if b.contains("warped") => "藍綠色的森林，好像在海底",
        b if b.contains("soul") => "好多骨頭，這裡好陰森",
        b if b.contains("basalt") => "灰濛濛的，一直在掉灰",
        _ => "原來地獄長這樣，好熱好紅",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remembers_what_it_left_at_home() { assert_eq!(stashed("diamond_sword 1\niron_ingot 2\n壞掉\n\n"), [("diamond_sword".to_string(), 1), ("iron_ingot".to_string(), 2)]); assert!(stashed("").is_empty()); }
    /// 鵝卵石用光了就帶深板岩圓石；已經有一組，或箱子裡沒有，就不拿
    #[test]
    fn packs_other_stone_for_pickaxes() { assert_eq!((chips(0, 22, 278), chips(68, 0, 278), chips(0, 64, 278), chips(0, 22, 0)), (1, 0, 0, 0)); }
    use BlockKind::*;
    use std::collections::HashMap;

    /// 地獄岩的地板，上面一個東西向的門，腳下和兩邊是黑曜石。z 0 是門，最左下的門格在 0 0 0
    fn gate(put: &[(i32, i32, i32, BlockKind)]) -> impl Fn(BlockPos) -> Option<BlockState> {
        let mut all: HashMap<BlockPos, BlockKind> = HashMap::new();
        for x in -1..=2 { for y in -1..=3 { all.insert(BlockPos::new(x, y, 0), if (0..2).contains(&x) && (0..3).contains(&y) { NetherPortal } else { Obsidian }); } }
        for &(x, y, z, k) in put { all.insert(BlockPos::new(x, y, z), k); }
        move |p| Some(all.get(&p).copied().unwrap_or(if p.y < 0 { Netherrack } else { Air }).into())
    }
    const ME: BlockPos = BlockPos { x: 1, y: 0, z: 0 };

    /// 兩邊都能走就挑近的；一邊有岩漿就走另一邊
    #[test]
    fn walks_out_on_the_safe_side() {
        let all = exits(gate(&[]), ME);
        assert_eq!(all.len(), 4);
        assert_eq!(all[0].0, ME, "從站的那格直接走出來");
        let lava: Vec<_> = (-2..=3).flat_map(|x| [(x, -1, 2, Lava), (x, -1, 3, Lava)]).collect();
        assert!(exits(gate(&lava), ME)[0].1.z == -1);
        let lava: Vec<_> = lava.into_iter().map(|(x, y, z, k)| (x, y, -z, k)).collect();
        assert!(exits(gate(&lava), ME)[0].1.z == 1);
    }
    /// 底下是空的、岩漿或岩漿塊，頭上有東西，或正在燒，都不能站
    #[test]
    fn never_steps_into_trouble() {
        let side = |z: i32, y: i32, k| [(0, y, z, k), (1, y, z, k)];
        for (y, k) in [(-1, Air), (-1, Lava), (-1, MagmaBlock), (0, Fire), (0, Netherrack), (1, Netherrack), (0, Lava)] {
            let one = side(1, y, k);
            assert!(exits(gate(&one), ME).iter().all(|e| e.1.z == -1), "{k:?} 在 {y}");
            let both: Vec<_> = one.into_iter().chain(side(-1, y, k)).collect();
            assert!(exits(gate(&both), ME).is_empty(), "兩邊都是 {k:?}");
        }
    }
    /// 南北向的門要往東西走；靈魂沙矮一點也站得住；沒有門就是空的
    #[test]
    fn knows_which_way_the_door_faces() {
        let at = gate(&[]);
        let turned = |p: BlockPos| at(BlockPos::new(p.z, p.y, p.x));
        let all = exits(turned, BlockPos::new(0, 0, 1));
        assert!(all.len() == 4 && all.iter().all(|e| e.1.x.abs() == 1 && e.1.z == e.0.z));
        assert_eq!(exits(gate(&[(0, -1, 1, SoulSand), (1, -1, 1, SoulSand)]), ME).len(), 4);
        assert!(exits(|p: BlockPos| Some(if p.y < 0 { Netherrack } else { Air }.into()), ME).is_empty());
    }
    /// 家裡蓋的門兩邊都走得出來
    #[test]
    fn leaves_the_gate_at_home() {
        use crate::estate::{self, Part, Taste};
        let plan = estate::design(&Taste::new(2, true), &[Part::Portal]);
        let &(x, _, z) = plan.keys().find(|k| k.1 == -1).unwrap();
        let at = |p: BlockPos| Some(match plan.get(&(p.x, p.y, p.z)) {
            Some(s) => estate::state(s).unwrap(),
            None if (x..x + 2).contains(&p.x) && p.z == z && (0..3).contains(&p.y) => NetherPortal.into(),
            None => if p.y < 0 { GrassBlock } else { Air }.into(),
        });
        let all = exits(at, BlockPos::new(x, 0, z));
        assert_eq!(all.len(), 4);
        assert!(all.iter().all(|e| (e.1.z - z).abs() == 1 && e.1.y == 0));
    }
}
