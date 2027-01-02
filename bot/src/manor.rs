//! 搬到新家以後，回家要做的事：看房子有沒有壞、東西分類放好、照設計圖修好或加蓋、做裝備、休息，再出門。
//! 上一樣蓋好了，就想下一樣要加什麼
use crate::{act::{self, Try}, boxes, build, farm::Farmer, go, home, mood::{self, Mood}, nether::Miner, see::{self, Fence}, stock::{self, Pile}};
use mc_self_learn::life::{self, Life};
use azalea::{WalkDirection, prelude::*};
use azalea::registry::builtin::{BlockKind, ItemKind};
use std::time::Duration;

/// 一趟回家最多蓋幾秒：裝備齊了，和還沒齊
const BUILD: (u64, u64) = (300, 60);
/// 有很多土要挖、舊房子要拆的時候，一趟做久一點
const RAZE: u64 = 900;
/// 砍蓋房子的木頭或挖沙子，一次最多花幾秒，砍幾根
const CHOP: (u64, i32) = (300, 64);

/// 上一樣蓋好了，就想下一樣
async fn dream(bot: &Client, arrived: bool) -> Try {
    let Some((what, why)) = build::plan_next(bot, arrived).await? else { return Ok(()) };
    println!("        接下來加蓋：{what}。{why}");
    mood::tell(bot, format!("接下來要蓋{what}，{why}"));
    Ok(())
}
/// 在新家裡把該做的做完
pub async fn settle(bot: &Client) -> Try {
    act::unbury(bot).await?;
    build::inspect(bot).await?;
    // 挖回來的先賣掉再放箱子，存夠了就買套裝，買到等一下就穿上
    if let Err(e) = crate::coin::sell(bot).await { println!("        沒賣成：{e}"); }
    if let Err(e) = crate::coin::reap(bot).await { println!("        農作物沒賣成：{e}"); }
    if let Err(e) = crate::coin::outfit(bot).await { println!("        套裝沒買成：{e}"); }
    if let Err(e) = boxes::resort(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        箱子沒分好：{e}"); }
    // 先穿好再收東西，好的裝備才不會被收走
    if let Err(e) = boxes::dress(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        裝備沒找完：{e}"); }
    if let Err(e) = act::wear(bot, see::block_at(bot.position()?)).await { println!("        沒穿好：{e}"); }
    if let Err(e) = boxes::swap(bot).await { println!("        箱子沒換好：{e}"); }
    // 換別的地方的箱子會走到屋外，不回來的話，後面收東西和拿材料都找不到箱子
    if !build::indoors(see::block_at(bot.position()?)) && !crate::home::warp(bot).await? { return Err("換完箱子回不了家".into()); }
    if let Err(e) = bale(bot).await { println!("        小麥沒壓好：{e}"); }
    if let Err(e) = boxes::store(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        放東西沒弄完：{e}"); }
    // 背包滿著回來，箱子裡多的拿不出來賣。真的發生過：箱子裡有 384 個麵包，只賣掉身上的 79 個。放好了再賣一次
    if let Err(e) = crate::coin::sell(bot).await { println!("        沒賣成：{e}"); }
    if let Err(e) = crate::coin::reap(bot).await { println!("        農作物沒賣成：{e}"); }
    // 買套裝要空 5 格，滿著回來的時候上面那次買不了。買到後面會再穿一次
    if let Err(e) = crate::coin::outfit(bot).await { println!("        套裝沒買成：{e}"); }
    if let Err(e) = litter(bot).await { println!("        落葉沒丟掉：{e}"); }
    // 背包空出來了才拿得到
    if let Err(e) = crate::hell::redeem(bot).await { println!("        寄放的沒拿回來：{e}"); }
    // 滿著回來的時候，上面那次拿不了整套
    if let Err(e) = boxes::dress(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        裝備沒找完：{e}"); }
    if let Err(e) = act::wear(bot, see::block_at(bot.position()?)).await { println!("        沒穿好：{e}"); }
    if let Err(e) = boxes::disarm(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        多的裝備沒收好：{e}"); }
    // 莊園沒整過地的話，準備好了就自己開始拆掉重蓋
    match build::renew(bot).await { Ok(None) => {} Ok(Some(why)) => println!("        莊園沒整過地，先不拆：{why}"), Err(e) => println!("        沒開始拆：{e}") }
    // 拆的時候每次都要裝很多土和石頭，用不到的先放好
    // 背包快滿的時候也放。真的發生過：滿著出門，木棒沒地方放，24 次都白等 8 秒
    // 整地要挖很多土，背包也要空
    build::swap_side(bot)?;
    let wide = build::grades(bot)?.0 >= 100;
    if (build::razing() || wide || act::room(bot)? < 6) && let Err(e) = boxes::lighten(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        背包沒清空：{e}"); }
    // 東西都放好了，背包空出來才領得到
    if let Err(e) = crate::daily::claim(bot).await { println!("        每日獎勵沒領成：{e}"); }
    dream(bot, true).await?;
    // 先整完地才蓋，建材不用帶；只有被弄壞的要修才帶
    if (!wide || build::razing() || build::hurting()) && let Err(e) = prepare(bot).await { println!("        材料沒準備好：{e}"); }
    if let Err(e) = pad(bot).await { println!("        墊腳的沒拿到：{e}"); }
    if let Err(e) = picks(bot).await { println!("        石鎬沒補好：{e}"); }
    // 沒有魚竿就買線來做一根
    if let Err(e) = crate::coin::supply(bot).await { println!("        小東西沒買成：{e}"); }
    if act::count(bot, &vec![ItemKind::MelonSlice].into())? > 0 && let Err(e) = craft(bot, &[("melon_seeds".to_string(), 4)].into()).await { println!("        西瓜種子沒做成：{e}"); }
    if !crate::fish::rod(bot)? && act::count(bot, &vec![ItemKind::String].into())? + boxes::holds("string") >= 2 && let Err(e) = craft(bot, &[("fishing_rod".to_string(), 1)].into()).await { println!("        魚竿沒做成：{e}"); }
    let digs = build::digs(bot)?;
    if digs >= 32 && let Err(e) = craft(bot, &[("stone_shovel".to_string(), 2)].into()).await { println!("        石鏟沒做成：{e}"); }
    let (high, holes) = build::grades(bot)?;
    if build::ready(bot)? {
        // 外圍的角樓和城牆常有精英怪，血有八成才去。真的發生過：剛從墓碑拿回東西，血 41／71 就出門去蓋
        if build::frail(bot)? { println!("        血 {:.0}，不到八成，先在家補", bot.health()?); if let Err(e) = act::mend(bot).await { println!("        {e}"); } }
        let done = build::work(bot, if digs as usize + holes >= 100 { RAZE } else if act::lacks(bot)?.is_empty() { BUILD.0 } else { BUILD.1 }).await;
        build::remember(bot)?;
        build::progress(bot)?;
        if let Err(e) = done { println!("        蓋到一半：{e}"); }
        // 高的地方都挖完了還有洞，就到外面挖土回來填。真的發生過：排在蓋房子前面，
        // 出門清背包把備好的樓梯和木板放回箱子，屋頂拆了蓋不回去；舊屋頂要拆的也不能算成整地要挖的
        // 沒有土就先拿箱子裡的鵝卵石填，留一些蓋房子
        // 外城的深坑先拿箱子裡的地獄石填，反正看不到
        let pit = build::pits(bot)?.min(boxes::holds("netherrack")).min(448);
        if pit >= 32 && high < 32 && home::warp(bot).await? {
            if act::room(bot)? < 12 && let Err(e) = boxes::lighten(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        背包沒清空：{e}"); }
            println!("        拿 {pit} 個地獄石填外城的坑");
            let had = act::count(bot, &ItemKind::Netherrack.into())?;
            match craft(bot, &[("netherrack".to_string(), had + pit)].into()).await { Ok(()) => if let Err(e) = build::work(bot, RAZE).await { println!("        填到一半：{e}"); }, Err(e) => println!("        地獄石沒拿到：{e}") }
            build::remember(bot)?;
        }
        let holes = build::grades(bot)?.1;
        let spare = (boxes::holds("cobblestone") - KEPT).min(holes as i32 + 64).min(448);
        let bare = act::count(bot, &act::dirt())? + boxes::holds("dirt") < 64;
        if holes > 8 && high < 32 && bare && spare >= 32 && home::warp(bot).await? {
            if act::room(bot)? < 12 && let Err(e) = boxes::lighten(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        背包沒清空：{e}"); }
            println!("        沒有土，拿 {spare} 個鵝卵石填洞，還有 {holes} 格");
            let had = act::count(bot, &ItemKind::Cobblestone.into())?;
            match craft(bot, &[("cobblestone".to_string(), had + spare)].into()).await { Ok(()) => if let Err(e) = build::work(bot, RAZE).await { println!("        填到一半：{e}"); }, Err(e) => println!("        鵝卵石沒拿到：{e}") }
            build::remember(bot)?;
        }
        let holes = build::grades(bot)?.1;
        if holes > 8 && high < 32 && bare && boxes::holds("cobblestone") < KEPT + 32 && home::warp(bot).await? {
            if act::room(bot)? < 12 && let Err(e) = boxes::lighten(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        背包沒清空：{e}"); }
            if let Err(e) = craft(bot, &[("stone_shovel".to_string(), 3)].into()).await { println!("        石鏟沒做成：{e}"); }
            crate::soil::haul(bot, holes).await?;
            if act::count(bot, &act::dirt())? >= 16 && let Err(e) = build::work(bot, RAZE).await { println!("        填到一半：{e}"); }
            build::remember(bot)?;
        }
        // 在城裡蓋完，人在外面，傳送回來比較快
        if !build::indoors(see::block_at(bot.position()?)) && !home::warp(bot).await? { return Err("蓋完回不了家".into()); }
        dream(bot, false).await?; // 先想好，出門才知道要帶什麼回來
    }
    // 蓋完還是很滿，就先放好，不然下面的工具沒地方放
    if act::room(bot)? < 6 && let Err(e) = boxes::lighten(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        背包沒清空：{e}"); }
    let have = stock::with(&stock::bag(bot)?, &boxes::all());
    let mut lack = tally(&build::todo_now(bot)?, &have).2;
    plan_ahead(&mut lack, &have);
    // 挖回來的金子和遠古遺骸也順便燒
    for (k, n) in crate::smith::smelts(&have) { let old = lack.entry(k).or_default(); *old = n.max(*old); }
    // 種得有剩的馬鈴薯燒來吃
    let spuds = have.get("potato").map_or(0, |n| n - crate::farm::STOCK);
    if spuds >= 8 && ["bread", "baked_potato"].iter().filter_map(|k| have.get(*k)).sum::<i32>() < LOAVES { lack.insert("baked_potato".into(), spuds.min(64)); }
    if let Err(e) = kiln(bot, &lack).await { println!("        熔爐：{e}"); }
    // 有要剪的東西才做剪刀，鐵的裝備都齊了才用鐵錠
    if crate::forage::sheary(&lack) && act::lacks(bot)?.is_empty() && let Err(e) = craft(bot, &[("shears".to_string(), 1)].into()).await { println!("        剪刀沒做成：{e}"); }
    // 要去挖蓋東西的石頭，鎬要帶夠
    if (lack.keys().any(|k| k.contains("cobble")) || crate::coin::short().is_some() || act::count(bot, &vec![ItemKind::StonePickaxe, ItemKind::IronPickaxe].into())? == 0) && let Err(e) = kit(bot).await { println!("        石鎬沒帶夠：{e}"); }
    if let Some(table) = build::table() {
        go_to(bot, table).await?;
        if BlockKind::from(act::block(bot, table)?) == BlockKind::CraftingTable {
            if !act::has_axe(bot)? && let Err(e) = axe(bot).await { println!("        斧頭沒做成：{e}"); }
            // 不缺吃的時候留兩個小麥餵動物
            let bread = (act::count(bot, &ItemKind::Wheat.into())? - if act::has_food(bot) { 2 } else { 0 }) / 3;
            let bread = bread.min(LOAVES - act::count(bot, &ItemKind::Bread.into())? - boxes::holds("bread"));
            if bread > 0 { match build::make(bot, "bread", bread).await { Ok(()) => println!("        做好 {bread} 個麵包"), Err(e) => println!("        麵包沒做成：{e}") } }
            if let Err(e) = act::upgrade(bot, table).await { println!("        鑽石裝沒做成：{e}"); }
            match crate::nether::tools(bot).await { Ok(did) if did.is_empty() => {} Ok(did) => println!("        做好{}", did.join("、")), Err(e) => println!("        進地獄的工具沒做成：{e}") }
            if let Err(e) = crate::feast::cook(bot).await { println!("        料理沒做：{e}"); }
        }
    }
    if let Err(e) = crate::smith::work(bot).await { println!("        獄髓裝和金蘋果：{e}"); }
    if let Err(e) = crate::anvil::work(bot).await { println!("        鐵砧：{e}"); }
    if let Err(e) = armoury(bot).await { println!("        弓箭沒做成：{e}"); }
    // 蓋完把剩的材料放回去。真的發生過：拿出來的木頭一直帶著，背包滿了，挖到的東西撿不起來
    if let Err(e) = boxes::store(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        剩的材料沒放完：{e}"); }
    // 出門就要收大田，收成要有地方放。蓋房子的石頭每種留 4 格，下次回家會再拿。
    // 真的發生過：36 格全滿去收田，小麥、胡蘿蔔和馬鈴薯掉了一地，五分鐘後就不見了
    if !build::fields().is_empty() && act::room(bot)? < crate::farm::HARVEST + 6 && let Err(e) = boxes::lighten(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        背包沒清空：{e}"); }
    if let Err(e) = pad(bot).await { println!("        墊腳的沒拿到：{e}"); }
    if let Err(e) = restock(bot, &lack).await { println!("        沒補齊：{e}"); }
    // 上面放東西只留兩把，剩的次數不夠下礦就再拿
    if let Err(e) = picks(bot).await { println!("        石鎬沒補好：{e}"); }
    // 大田出門才種，種子要帶夠。真的發生過：種子都在箱子裡，48 株只種了 31 株
    if !build::fields().is_empty() && act::count(bot, &ItemKind::WheatSeeds.into())? < crate::farm::BIG && boxes::holds("wheat_seeds") > 0
        && let Err(e) = boxes::some(bot, &build::boxes(bot)?.unwrap_or_default(), "wheat_seeds", ((crate::farm::BIG - act::count(bot, &ItemKind::WheatSeeds.into())?) as usize).div_ceil(64)).await { println!("        拿不出種子：{e}"); }
    // 胡蘿蔔和馬鈴薯各種一排，也是拿出來種
    for (k, name) in [(ItemKind::Carrot, "carrot"), (ItemKind::Potato, "potato")] {
        if !build::fields().is_empty() && act::count(bot, &k.into())? < 9 && boxes::holds(name) > 0 && let Err(e) = boxes::some(bot, &build::boxes(bot)?.unwrap_or_default(), name, 1).await { println!("        拿不出{name}：{e}"); }
    }
    // 真的發生過：鋤頭收進箱子以後沒人拿出來，大田一直沒翻土
    if !build::fields().is_empty() && act::count(bot, &crate::farm::HOES.to_vec().into())? == 0
        && let Some(hoe) = crate::farm::HOES.iter().map(|&k| boxes::name(k)).find(|n| boxes::holds(n) > 0)
        && let Err(e) = boxes::some(bot, &build::boxes(bot)?.unwrap_or_default(), &hoe, 1).await { println!("        拿不出鋤頭：{e}"); }
    let hoes = if build::fields().is_empty() { 0 } else { crate::farm::hoes(see::total(bot, &crate::farm::HOES)?) };
    if hoes > 0 && let Err(e) = craft(bot, &[("stone_hoe".to_string(), hoes + act::count(bot, &ItemKind::StoneHoe.into())?)].into()).await { println!("        鋤頭沒做成：{e}"); }
    if let Err(e) = crate::bed::rest(bot).await { println!("        睡覺：{e}"); }
    // 沒受傷也不餓就不用休息
    if bot.health()? < *crate::MOST.lock().unwrap() - 1. || bot.hunger()?.food < 18 && act::has_food(bot) { act::mend(bot).await?; }
    Ok(())
}
/// 墊腳和補牆的，照這個順序拿。地獄石蓋房子用不到，先用掉
const PADS: [&str; 4] = ["netherrack", "dirt", "cobblestone", "cobbled_deepslate"];
/// 身上要帶幾塊墊腳的
const PAD: i32 = 64;
/// 箱子和身上的墊腳方塊太少的話，還要去挖幾個圓石
fn thin(have: &Pile) -> i32 { if PADS.iter().filter_map(|k| have.get(*k)).sum::<i32>() < PAD { 2 * PAD } else { 0 } }
/// 箱子裡太多的東西，和總共要留幾個。種子留 512 顆，落葉全丟
const PILES: [(ItemKind, i32); 2] = [(ItemKind::LeafLitter, 0), (ItemKind::WheatSeeds, 512)];
/// 背包裡的 stacks 丟哪幾格，丟完總共還有 keep 個以上。there 是箱子裡有幾個
fn extra(stacks: &[(usize, i32)], there: i32, keep: i32) -> Vec<usize> {
    let mut spare = there + stacks.iter().map(|s| s.1).sum::<i32>() - keep;
    stacks.iter().filter(|s| { let ok = s.1 <= spare; if ok { spare -= s.1; } ok }).map(|s| s.0).collect()
}
/// 太多的拿出來丟進伺服器的垃圾桶，一輪最多一背包，回家一次最多 10 輪。
/// 真的發生過：一千多片落葉和兩千多顆種子佔滿箱子，背包也滿了，連石鎬都做不出來
async fn litter(bot: &Client) -> Try {
    for _ in 0..10 { if !clear(bot).await? { break; } }
    Ok(())
}
/// 丟一輪，回傳有沒有丟
async fn clear(bot: &Client) -> Try<bool> {
    let mut did = false;
    for (kind, keep) in PILES {
        let name = boxes::name(kind);
        let more = boxes::holds(&name) + act::count(bot, &vec![kind].into())? - keep;
        if more < 64 { continue; }
        let slots = act::room(bot)?.saturating_sub(2).min(more as usize / 64);
        if slots > 0 && boxes::holds(&name) > 0 { boxes::some(bot, &build::boxes(bot)?.ok_or("沒有箱子")?, &name, slots).await?; }
        let menu = bot.menu()?;
        // 有自己名字的是伺服器的特殊東西，不丟
        let stacks: Vec<(usize, i32)> = menu.player_slots_range().enumerate().filter_map(|(n, i)| menu.slot(i).filter(|s| s.kind() == kind && crate::menu::title(s).is_none()).map(|s| (n, s.count()))).collect();
        let junk: Vec<(usize, ItemKind)> = extra(&stacks, boxes::holds(&name), keep).into_iter().map(|n| (n, kind)).collect();
        if junk.is_empty() { continue; }
        if !act::bin(bot, &junk).await? { return Err("垃圾桶打不開".into()); }
        did = true;
        println!("        太多的 {name} 丟了 {} 格，箱子和身上還有 {} 個", junk.len(), boxes::holds(&name) + act::count(bot, &vec![kind].into())?);
    }
    Ok(did)
}
/// 帶一疊墊腳的。真的發生過：圓石全蓋進小屋，身上一塊都沒有，爬不上去，5 分鐘做了 0 件，狩獵也一直去不成
async fn pad(bot: &Client) -> Try {
    if act::count(bot, &act::filler())? >= PAD { return Ok(()); }
    let Some(k) = PADS.iter().max_by_key(|k| boxes::holds(k).min(PAD)).filter(|k| boxes::holds(k) > 0) else { return Ok(()) };
    boxes::some(bot, &build::boxes(bot)?.unwrap_or_default(), k, 1).await
}
/// 站在工作台前面做一把石斧，砍樹快很多
async fn axe(bot: &Client) -> Try {
    if act::count(bot, &vec![ItemKind::Cobblestone].into())? < 3 { return Ok(()); }
    if act::count(bot, &vec![ItemKind::Stick].into())? < 2 {
        if act::count(bot, &vec![ItemKind::OakPlanks].into())? < 2 { build::make(bot, "oak_planks", 4).await?; }
        build::make(bot, "stick", 2).await?;
    }
    build::make(bot, "stone_axe", 1).await
}
/// 身上和箱子裡最多備幾支箭
const ARROWS: i32 = 128;
/// 有線就做弓，有羽毛和燧石就做箭。燧石留一個做打火石。鐵的裝備都齊了才做，木棒先留給劍
async fn armoury(bot: &Client) -> Try {
    if !act::lacks(bot)?.is_empty() { return Ok(()); }
    let mut have = stock::with(&stock::bag(bot)?, &boxes::all());
    if let Some(n) = have.get_mut("flint") { *n -= 1; }
    let of = |k: &str| have.get(k).copied().unwrap_or(0);
    let mut need = Pile::new();
    if of("bow") == 0 && !stock::afford(["bow"], &have, 1).is_empty() { need.insert("bow".into(), 1); }
    let more = (ARROWS - of("arrow")).clamp(0, 64);
    let mut raw = have.clone();
    raw.remove("arrow");
    let n = stock::afford(vec!["arrow"; more as usize], &raw, more).get("arrow").copied().unwrap_or(0);
    // 已經有的箭也算在裡面，craft 才會真的多做
    if n >= 4 && (of("bow") > 0 || !need.is_empty()) { need.insert("arrow".into(), of("arrow") + n); }
    if need.is_empty() { return Ok(()); }
    craft(bot, &need).await
}
/// 出門前身上要有的，和幾個以下才補、補到幾個
const TAKE: [(&str, i32, i32); 5] = [("iron_ingot", 12, 36), ("torch", 16, 64), ("arrow", 32, 64), ("bow", 1, 1), ("golden_apple", 2, 4)];
/// 箱子裡有、身上不夠的：吃的補到 24 份、火把、弓箭、剪刀，還有缺的裝備。bag 是身上的，gear 是還缺哪幾件
fn wants(bag: &Pile, there: &Pile, gear: &[(String, String)], shears: bool) -> Pile {
    let (of, box_) = (|k: &str| bag.get(k).copied().unwrap_or(0), |k: &str| there.get(k).copied().unwrap_or(0));
    let mut want = Pile::new();
    let mut add = |k: &str, n: i32| { let n = n.min(box_(k)); if n > 0 { want.insert(k.into(), n); } n.max(0) };
    let foods = ["bread", "baked_potato", "cooked_beef", "cooked_porkchop", "cooked_mutton", "cooked_chicken"];
    let mut food = foods.iter().map(|k| of(k)).sum::<i32>();
    if food < 12 { for k in foods { food += add(k, 24 - food); } }
    for (k, few, most) in TAKE { if of(k) < few { add(k, most - of(k)); } }
    if shears && of("shears") == 0 { add("shears", 1); }
    // 鐵的和鑽石的都算，好的先拿
    for (iron, gem) in gear { if add(gem, 1) == 0 { add(iron, 1); } }
    want
}
/// 出門前把箱子裡有的補齊。以前只會拿蓋房子的材料，吃的、火把和裝備都要人下指令
async fn restock(bot: &Client, lack: &Pile) -> Try {
    let gear: Vec<(String, String)> = act::missing(bot)?.into_iter().map(|(a, b)| (boxes::name(a), boxes::name(b))).collect();
    let want = wants(&stock::bag(bot)?, &boxes::all(), &gear, crate::forage::sheary(lack));
    if want.is_empty() { return Ok(()); }
    println!("        從箱子補：{}", want.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join("、"));
    boxes::get(bot, &build::boxes(bot)?.unwrap_or_default(), &want).await?;
    act::wear(bot, see::block_at(bot.position()?)).await?;
    Ok(())
}
/// 走到家裡的工作台前面
pub async fn bench(bot: &Client) -> Try { go_to(bot, build::table().ok_or("沒有工作台")?).await }
/// 走到家具前面
async fn go_to(bot: &Client, what: azalea::BlockPos) -> Try {
    let front = what.south(1);
    build::cross(bot, front).await?;
    if see::block_at(bot.position()?) != front { go::travel(bot, front, true).await?; }
    Ok(())
}

/// 一趟回家最多先備好幾塊的材料。5 分鐘大約放得完這麼多，再多背包會塞滿
const BATCH: i32 = 320;
/// 出門帶幾把石鎬，一把挖 131 塊。快用完就用帶著的材料當場做，見 trek.rs
pub const PICKS: usize = 2;
/// 鐵錠留幾個備用：做水桶、打火石、剪刀，掉了鐵的裝備也要補
const IRON: i32 = 24;
/// 要不要多做一把鐵鎬：left 是身上的鐵鎬還能用幾次，iron 是身上加箱子裡的鐵錠
fn forges(left: u32, iron: i32) -> bool { left < crate::nether::DIGS && iron - 3 >= IRON }
/// 鐵有多的就做鐵鎬：能挖 250 次，石鎬 131 次，挖一塊石頭 0.4 秒，石鎬 0.6 秒。箱子裡有現成的就直接拿。
/// 真的發生過：身上有 46 個鐵錠，還是一直做石鎬，鵝卵石用光就不去挖了
async fn forge(bot: &Client) -> Try {
    for _ in 0..2 {
        let iron = act::count(bot, &vec![ItemKind::IronIngot].into())? + boxes::holds("iron_ingot");
        let left = see::total(bot, &[ItemKind::IronPickaxe])?;
        if !(forges(left, iron) || left < crate::nether::DIGS && boxes::holds("iron_pickaxe") > 0) || !act::lacks(bot)?.is_empty() { return Ok(()); }
        let want = act::count(bot, &vec![ItemKind::IronPickaxe].into())? + 1;
        craft(bot, &[("iron_pickaxe".to_string(), want)].into()).await?;
    }
    Ok(())
}
/// 石鎬剩的次數不夠下礦，就從箱子拿或再做。鐵有多的先做鐵鎬。
/// 真的發生過：蓋完才補石鎬，身上一把都沒有，拿著樓梯用手拆石頭
pub async fn picks(bot: &Client) -> Try {
    if let Err(e) = forge(bot).await { println!("        鐵鎬沒做成：{e}"); }
    // 要夠下礦一趟。真的發生過：剩 185 次，補的標準是 131、下礦的標準是 200，就一直不去挖
    for _ in 0..3 {
        if see::total(bot, &[ItemKind::StonePickaxe, ItemKind::IronPickaxe])? >= crate::nether::DIGS { return Ok(()); }
        let want = (act::count(bot, &ItemKind::StonePickaxe.into())? + 1).max(PICKS as i32);
        craft(bot, &[("stone_pickaxe".to_string(), want)].into()).await?;
    }
    if see::total(bot, &[ItemKind::StonePickaxe, ItemKind::IronPickaxe])? == 0 { return Err("沒有石鎬".into()); }
    Ok(())
}
/// 下礦帶的：石鎬，還有挖斷了當場再做要的木棒和工作台。
/// 真的發生過：清背包把原木都放了，也沒帶工作台，鎬用完就爬出來找樹，一塊要的石頭都沒挖到
pub async fn kit(bot: &Client) -> Try {
    craft(bot, &[("stick".to_string(), 16), ("crafting_table".to_string(), 1)].into()).await?;
    picks(bot).await
}
/// 填洞的時候，箱子裡留幾個鵝卵石蓋房子和做石鎬
const KEPT: i32 = 256;
/// 身上加箱子裡有這麼多麵包就不再做
pub const LOAVES: i32 = 192;
/// 小麥留幾個不壓，做麵包和餵動物用
const GRAIN: i32 = 256;
/// 身上有 bag 個小麥、箱子裡有 kept 個、空 room 格：這一輪從箱子拿幾個、壓成幾個乾草塊
fn bales(bag: i32, kept: i32, room: i32) -> (i32, i32) {
    let spare = (bag + kept - GRAIN).max(0) / 9 * 9;
    let take = (spare - bag).min((room - 4).clamp(0, 10) * 64).max(0);
    (take, spare.min(bag + take) / 9)
}
/// 收田收來的
const HARVEST: [ItemKind; 8] = [ItemKind::Wheat, ItemKind::WheatSeeds, ItemKind::Carrot, ItemKind::Potato, ItemKind::HayBlock, ItemKind::OakLog, ItemKind::OakSapling, ItemKind::SugarCane];
/// 收完田背包很滿的話，放好再出門。真的發生過：收田是回家的最後一件事，收完背包滿了，一出門就又回家，
/// 整地、蓋城、收田整輪重做一次，一個多小時都沒有出去找材料
pub async fn unload(bot: &Client) -> Try {
    if act::room(bot)? >= 8 || !home::warp(bot).await? { return Ok(()); }
    println!("        收成塞滿背包了，放好再出門");
    if let Err(e) = bale(bot).await { println!("        小麥沒壓好：{e}"); }
    if let Err(e) = boxes::store(bot, &build::boxes(bot)?.unwrap_or_default()).await { println!("        放東西沒弄完：{e}"); }
    if act::room(bot)? < 8 && let Err(e) = boxes::stow(bot, &build::boxes(bot)?.unwrap_or_default(), &HARVEST).await { println!("        收成沒放完：{e}"); }
    println!("        背包空出 {} 格", act::room(bot)?);
    home::leave(bot).await
}
/// 多的小麥壓成乾草塊，9 個變 1 個。真的發生過：大田一直收，七千多個小麥把箱子和背包塞滿，
/// 背包滿了就不能挖，好幾個小時每趟都做 0 件
async fn bale(bot: &Client) -> Try {
    for _ in 0..4 {
        let bag = act::count(bot, &ItemKind::Wheat.into())?;
        // 先壓身上的，空出位子才拿箱子裡的
        let (take, n) = if bag >= 128 { (0, bag / 9) } else { bales(bag, boxes::holds("wheat"), act::room(bot)? as i32) };
        if n < 7 { break; }
        if take > 0 { boxes::get(bot, &build::boxes(bot)?.unwrap_or_default(), &[("wheat".to_string(), take)].into()).await?; }
        go_to(bot, build::table().ok_or("沒有工作台")?).await?;
        stock::make(bot, "hay_block", n.min(act::count(bot, &ItemKind::Wheat.into())? / 9)).await?;
    }
    Ok(())
}
/// 從箱子拿材料，做得出來的先做好
async fn prepare(bot: &Client) -> Try {
    let bag = stock::bag(bot)?;
    let have = stock::with(&bag, &boxes::all());
    let all = build::todo_now(bot)?;
    // 旁邊那塊缺材料、貼不上去的，這趟不用帶
    let able = stock::afford(all.iter().map(|k| k.as_str()), &have, i32::MAX);
    let near = build::sticking(bot, |k| able.contains_key(k))?;
    let need = stock::afford(near.iter().map(|k| k.as_str()), &have, BATCH);
    if need.is_empty() { if !all.is_empty() { println!("        還差 {} 塊，手上的材料都放不上去，要先去找缺的", all.len()); } return Ok(()); }
    println!("        還差 {} 塊，這趟先準備：{}", all.len(), need.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join("、"));
    craft(bot, &need).await
}
/// 要拿東西的箱子。離家超過 16 格就看不到，先走回來。
/// 真的發生過：從鐵匠鋪直接做石鎬，箱子一個都看不到，什麼都沒拿也不會說，每次都說材料不夠，箱子裡其實有七百多個原木
async fn stores(bot: &Client) -> Try<Vec<Option<azalea::BlockPos>>> {
    if build::boxes(bot)?.is_none() { bench(bot).await?; }
    Ok(build::boxes(bot)?.ok_or("看不到箱子")?)
}
/// 把 need 湊齊帶在身上：先從箱子拿原料，再照配方一樣一樣做
pub async fn craft(bot: &Client, need: &Pile) -> Try {
    let bag = stock::bag(bot)?;
    let plan = stock::plan(need, &stock::with(&bag, &boxes::all()));
    let short: Pile = plan.take.iter().map(|(k, n)| (k.clone(), n - bag.get(k).copied().unwrap_or(0))).filter(|a| a.1 > 0).collect();
    if !short.is_empty() { boxes::get(bot, &stores(bot).await?, &short).await?; }
    if plan.make.is_empty() { return Ok(()); }
    go_to(bot, build::table().ok_or("沒有工作台")?).await?;
    for (k, n) in plan.make { if let Err(e) = stock::make(bot, k, n).await { println!("        {k} 沒做夠：{e}"); } }
    Ok(())
}
/// 可以燒成木炭的，各至少留這麼多蓋房子
const LOGS: [&str; 2] = ["oak_log", "birch_log"];
const TIMBER: i32 = 128;
/// 這幾個熔爐各放什麼、放幾個。一爐最多 64 個，要 8 個煤；缺最多的先燒，材料和煤不夠就少放。
/// 煤不夠燒完的話，先拿多的原木燒木炭，8 個煤變 64 個。真的發生過：箱子裡只剩 8 個煤，還有一千多個石頭要燒
fn loads(lack: &Pile, have: &Pile, free: usize) -> Vec<(&'static str, i32)> {
    let of = |k: &str| have.get(k).copied().unwrap_or(0);
    let (mut coal, mut out) = (of("coal"), vec![]);
    let mut left: Vec<(&'static str, i32)> = stock::SMELT.iter().map(|&(to, from)| (from, lack.get(to).copied().unwrap_or(0).min(of(from)))).filter(|a| a.1 > 0).collect();
    let want: i32 = left.iter().map(|a| a.1).sum();
    let log = LOGS.iter().filter(|k| !lack.contains_key(**k)).map(|&k| (k, of(k) - TIMBER)).max_by_key(|a| a.1);
    if free > 0 && coal * 8 < want && let Some((k, n)) = log.map(|(k, n)| (k, n.min(64).min(coal * 8))).filter(|a| a.1 >= 8) {
        coal -= (n + 7) / 8;
        out.push((k, n));
    }
    while out.len() < free && let Some(a) = left.iter_mut().max_by_key(|a| a.1).filter(|a| a.1 > 0) {
        let n = a.1.min(64).min(coal * 8);
        if n < 1 { break; }
        coal -= (n + 7) / 8;
        a.1 -= n;
        out.push((a.0, n));
    }
    out
}
/// 這趟要走去哪幾個熔爐：full 是裡面有東西要拿的，一定去；還有要放的，再挑離 me 近的空爐子。
/// 真的發生過：只有 4 個金礦要燒，家裡放好了，還是把鐵匠鋪的也走一趟，來回花了 100 秒。
/// 有東西的那幾個可能還沒燒完、放不進去，所以空的也排上，都放完了就不用去
fn stops(mut idle: Vec<azalea::BlockPos>, full: impl Fn(azalea::BlockPos) -> bool, loads: usize, me: azalea::BlockPos) -> Vec<azalea::BlockPos> {
    let must = idle.iter().filter(|p| full(**p)).count();
    idle.sort_by_key(|&p| (!full(p), p.distance_squared_to(me)));
    idle.truncate(must + loads);
    idle
}
/// 用家裡和鐵匠鋪的熔爐燒玻璃、石頭、鐵錠和金錠：每個熔爐放一爐，下次回家再拿，人不用等
async fn kiln(bot: &Client, lack: &Pile) -> Try {
    // 上次放了哪幾個熔爐，一行一個
    let baking: Vec<String> = std::fs::read_to_string(BAKING).unwrap_or_default().lines().map(|l| l.to_string()).collect();
    let key = |p: azalea::BlockPos| format!("{} {} {}", p.x, p.y, p.z);
    let mut idle = vec![];
    for at in build::placed("furnace") {
        let Ok(s) = act::block(bot, at) else { continue };
        if BlockKind::from(s) == BlockKind::Furnace && !s.to_trait().property_map().get("lit").is_some_and(|v| *v == "true") { idle.push(at); }
    }
    let mut have = stock::with(&stock::bag(bot)?, &boxes::all());
    // 裡面可能還有沒燒完的，每個熔爐留一個煤去補
    let spark = (idle.iter().filter(|p| baking.contains(&key(**p))).count() as i32).min(have.get("coal").copied().unwrap_or(0));
    if let Some(c) = have.get_mut("coal") { *c -= spark; }
    let mut todo = loads(lack, &have, idle.len());
    // 什麼都沒在燒、也沒有要燒的，就不用過去
    if todo.is_empty() && baking.is_empty() { return Ok(()); }
    let idle = stops(idle, |p| baking.contains(&key(p)), todo.len(), see::block_at(bot.position()?));
    let mut need = Pile::new();
    for (k, n) in &todo { *need.entry(k.to_string()).or_default() += n; *need.entry("coal".to_string()).or_default() += (n + 7) / 8; }
    if spark > 0 { *need.entry("coal".to_string()).or_default() += spark; }
    if !need.is_empty() { boxes::get(bot, &stores(bot).await?, &need).await?; }
    todo.reverse();
    let mut now: Vec<String> = baking.iter().filter(|b| !idle.iter().any(|p| key(*p) == **b)).cloned().collect();
    for at in idle {
        if todo.is_empty() && !baking.contains(&key(at)) { break; }
        go_to(bot, at).await?;
        let (k, n) = todo.last().copied().unwrap_or(("sand", 0));
        let (left, fresh) = act::bake(bot, at, k.parse().map_err(|_| "沒有這種東西")?, n, (n + 7) / 8).await?;
        if fresh { todo.pop(); }
        if left > 0 { now.push(key(at)); println!("        {}", if fresh { format!("放了 {left} 個 {k} 進熔爐，下次回家再拿") } else { format!("熔爐裡還有 {left} 個沒燒完，補了煤") }); }
    }
    if now.is_empty() { let _ = crate::trial::remove(BAKING); } else { crate::trial::save(BAKING, now.join("\n") + "\n")?; }
    Ok(())
}
/// 哪幾個熔爐裡放著東西在燒
const BAKING: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/baking.txt");

/// 砍蓋房子要的橡木，還缺 n 根
pub async fn chop(bot: &Client, n: i32) -> Try {
    let fence = Fence { lit: crate::light::load(), farms: crate::farm::load(), ..Default::default() };
    let want = act::count(bot, &vec![ItemKind::OakLog].into())? + n.min(CHOP.1);
    println!("        砍蓋房子的木頭，砍到身上有 {want} 根");
    match tokio::time::timeout(Duration::from_secs(CHOP.0), home::gather(bot, &fence, BlockKind::OakLog, ItemKind::OakLog, want)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => println!("        沒砍夠：{e}"),
        Err(_) => println!("        砍了 {} 秒，剩下的下次再砍", CHOP.0),
    }
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    act::halt(bot, see::block_at(bot.position()?)).await.or(Ok(())) // 斜坡上停不穩沒關係
}

/// 去附近挖沙子，燒玻璃用
pub async fn sand(bot: &Client) -> Try {
    let fence = Fence { lit: crate::light::load(), farms: crate::farm::load(), ..Default::default() };
    let want = act::count(bot, &vec![ItemKind::Sand].into())? + SAND;
    println!("        挖沙子，要燒玻璃或做砂岩");
    let did = tokio::time::timeout(Duration::from_secs(CHOP.0), home::gather(bot, &fence, BlockKind::Sand, ItemKind::Sand, want)).await;
    bot.walk(WalkDirection::None);
    bot.set_jumping(false);
    let _ = act::halt(bot, see::block_at(bot.position()?)).await;
    did.unwrap_or_else(|_| Err("時間到了還沒挖夠".into()))
}
/// 一次挖幾個沙子
const SAND: i32 = 32;

/// 大田以前種 48 株，模型是照那時候練的。種滿以後還是跟她說 48 株，不用重練
const CROPS: u32 = 48;
/// 第一次要找幾根甘蔗回來種
const SPROUTS: i32 = 8;
/// 還缺的原料，缺最多的在前，給畫面看
pub static LACK: std::sync::Mutex<Vec<(String, i32)>> = std::sync::Mutex::new(vec![]);
/// 家和田的近況。離遠了看不到，所以記著最後一次在附近看到的
#[derive(Default)]
pub struct Ledger { /** 一叢甘蔗都還沒種 */ fallow: bool, /** 沒東西可蓋，有空去挖石頭賣或釣魚 */ pub idle: bool, /** 還缺幾個金子 */ gold: i32, /** 家被弄壞了幾格 */ pub hurt: usize, /** 要挖和要拆的 */ digs: u32, /** 設計圖上還沒放的每一塊 */ pub need: Vec<String>, boxes: Pile, out: u32, ripe: u32, crops: u32, /** 還缺哪些原料 */ pub lack: Pile }
impl Ledger {
    pub fn new() -> Ledger { Ledger { boxes: boxes::all(), ..Default::default() } }
    /// 剛從家裡出來，箱子裡的東西會變
    pub fn left(&mut self, bot: &Client, farmer: &Farmer, now: u32) -> Try { (self.boxes, self.out) = (boxes::all(), now); self.look(bot, farmer)?; self.miss(bot, &stock::with(&stock::bag(bot)?, &self.boxes))?; let all = LACK.lock().unwrap().iter().take(8).map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join("、"); if !all.is_empty() { println!("        出門前算好，還缺：{all}"); } Ok(()) }
    fn look(&mut self, bot: &Client, farmer: &Farmer) -> Try {
        self.need = build::todo_now(bot)?;
        (self.hurt, self.digs) = (build::damage(bot)?, build::digs(bot)?);
        (self.ripe, self.crops) = farmer.tally(bot)?;
        self.fallow = crate::grove::fallow(bot)?;
        Ok(())
    }
    /// 算缺哪些原料，記下來給找材料和畫面看。回傳還差幾塊、手上做得出幾塊。出門的時候就要算：
    /// 真的發生過：等到 AI 選下一件事才算，重連以後 25 分鐘都有事做，清單一直是空的，黏土和沙子都沒去挖
    fn miss(&mut self, bot: &Client, have: &Pile) -> Try<(u32, u32)> {
        let home = build::door();
        let (left, ready, mut lack) = tally(&self.need, have);
        plan_ahead(&mut lack, have);
        let more = thin(have);
        if more > 0 { *lack.entry("cobblestone".into()).or_default() += more; }
        // 出遠門要帶材料路上做鎬，家裡不夠就先挖、先砍
        for (k, n) in crate::trek::short(have) { let old = lack.entry(k.to_string()).or_default(); *old = n.max(*old); }
        // 甘蔗要先有第一根才種得起來。真的發生過：現在蓋的東西用不到就不算缺，一直沒去拿
        if home.is_some() && self.fallow && have.get("sugar_cane").is_none_or(|&n| n == 0) { lack.insert("sugar_cane".into(), SPROUTS); }
        // 料理缺的肉和牛奶，出門順路找
        if home.is_some() { for (k, n) in crate::feast::note(&crate::feast::larder(bot, &self.boxes)?) { lack.insert(k, n); } }
        // 背包滿了也不要把還缺的丟掉
        *stock::WANT.lock().unwrap() = lack.keys().filter_map(|k| match k.as_str() { "glass" => "sand", "brick" => "clay_ball", k => k }.parse().ok()).chain(crate::coin::GOODS.into_iter().filter(|_| crate::coin::saving())).collect();
        let mut most: Vec<(String, i32)> = lack.iter().filter(|a| *a.1 > 0).map(|(k, n)| (k.clone(), *n)).collect();
        most.sort_by_key(|a| -a.1);
        *LACK.lock().unwrap() = most;
        self.lack = lack;
        Ok((left, ready))
    }
    /// AI 選下一件事要知道的。fresh 是再往外走看得到幾個新的區塊
    pub fn life(&mut self, bot: &Client, farmer: &Farmer, miner: &Miner, fresh: u32, now: u32) -> Try<Life> {
        let me = see::block_at(bot.position()?);
        let home = build::door();
        let far = home.map_or(0, |h| crate::nether::apart(h, me));
        if home.is_some() && far <= life::NEAR && !miner.busy(now) { self.look(bot, farmer)?; }
        let have = stock::with(&stock::bag(bot)?, &self.boxes);
        let (left, ready) = self.miss(bot, &have)?;
        // 金子要鐵鎬或鑽石鎬才挖得到
        let fine = act::count(bot, &vec![ItemKind::IronPickaxe, ItemKind::DiamondPickaxe, ItemKind::NetheritePickaxe].into())? > 0;
        self.gold = if fine && act::lacks(bot)?.is_empty() { crate::smith::gold(&have, crate::smith::left(bot)?.len()) } else { 0 };
        // 蓋帝國優先：手上做得了的都做完了，才特地為了錢去挖
        self.idle = (ready + self.digs == 0 || build::STUCK.load(std::sync::atomic::Ordering::Relaxed)) && crate::coin::saving();
        let raw = |k: &str| self.lack.get(k).copied().unwrap_or(0) as u32;
        let glass = have.get("obsidian").copied().unwrap_or(0);
        let n = |k: ItemKind| act::count(bot, &k.into()).map(|n| n as u32);
        Ok(Life {
            far, out: if home.is_some() { now - self.out.min(now) } else { 0 }, stay: 0,
            left: left + self.digs, ready: ready + self.digs,
            lack: [raw("oak_log"), raw("cobblestone") + raw("cobbled_deepslate") + if self.idle || crate::coin::short().is_some() { crate::coin::HAUL as u32 } else { 0 } + if self.gold >= GOLD { crate::nether::LOAD as u32 } else { 0 }, if build::planned("地獄傳送門") { 0 } else { (crate::nether::FRAME - glass).max(0) as u32 }],
            meals: act::count(bot, &act::food())? as u32, wheat: n(ItemKind::Wheat)?, seeds: n(ItemKind::WheatSeeds)?,
            ripe: self.ripe.min(CROPS), crops: self.crops.min(CROPS), fresh, delve: miner.ready(bot, now, me)?, deep: miner.busy(now),
        })
    }
}
/// 還差幾塊、其中手上的材料做得出幾塊、還缺哪些原料。不知道去哪裡拿原料的，有材料才算
pub fn tally(need: &[String], have: &Pile) -> (u32, u32, Pile) {
    let ready: i32 = stock::afford(need.iter().map(|k| k.as_str()), have, i32::MAX).values().sum();
    let (mut sure, mut rest) = (Pile::new(), Pile::new());
    for k in need { *if stock::common(k) { &mut sure } else { &mut rest }.entry(k.clone()).or_default() += 1; }
    let mut lack = stock::plan(&sure, have).lack;
    // 窗戶要的玻璃和填地的土也留意，沒有也不擋著蓋別的
    let more = stock::plan(&rest, have).lack;
    for k in ["glass", "dirt", "stone"].into_iter().chain(crate::forage::WILD) { if let Some(&n) = more.get(k) { lack.insert(k.into(), n); } }
    // 紅磚是黏土燒的，方解石只有晶洞有。這兩種沒有也不擋著蓋別的
    for k in ["brick", "calcite", "sand"] { if let Some(&n) = more.get(k) { lack.insert(k.into(), n); } }
    // 石頭是鵝卵石燒的
    if let Some(&n) = lack.get("stone") { let n = n - have.get("cobblestone").copied().unwrap_or(0); if n > 0 { *lack.entry("cobblestone".into()).or_default() += n; } }
    let some = stock::afford(need.iter().filter(|k| !stock::common(k)).map(|k| k.as_str()), have, i32::MAX).values().sum::<i32>();
    ((sure.values().sum::<i32>() + some) as u32, ready as u32, lack)
}
/// 外城再來幾步要的紅磚、方解石和沙子也算缺，先存起來。紅磚換算成還要挖幾個黏土球
fn plan_ahead(lack: &mut Pile, have: &Pile) {
    for (k, n) in build::ahead(have) { let old = lack.entry(k).or_default(); *old = n.max(*old); }
    if let Some(&n) = lack.get("brick") { let n = n - have.get("clay_ball").copied().unwrap_or(0); if n > 0 { lack.insert("clay_ball".into(), n); } }
}
impl Ledger {
    /// 缺得比較多的那種石頭，和缺幾個。缺錢的話去石頭那層，花崗岩和閃長岩都在那裡
    pub fn rock(&self) -> Option<(ItemKind, i32)> {
        if crate::coin::short().is_some() { return Some((ItemKind::Cobblestone, crate::coin::HAUL.max(self.lack.get("cobblestone").copied().unwrap_or(0)))); }
        [("cobblestone", ItemKind::Cobblestone), ("cobbled_deepslate", ItemKind::CobbledDeepslate)].into_iter().filter_map(|(k, i)| Some((i, *self.lack.get(k)?))).max_by_key(|a| a.1).filter(|a| a.1 >= crate::nether::LOAD)
            // 石頭夠了才去挖金子
            .or((self.gold >= GOLD).then_some((ItemKind::RawGold, self.gold)))
            // 都不缺的時候去石頭那層，花崗岩和閃長岩挖回來賣
            .or(self.idle.then_some((ItemKind::Cobblestone, crate::coin::HAUL)))
    }
}

/// 金子缺這麼多個才特地去挖一趟
pub const GOLD: i32 = 8;

/// 房子的樣子跟上次離開時比：多壞了 n 塊、變高、被換掉
pub fn react(bot: &Client, broken: usize, taller: i32, changed: usize) {
    if broken >= 150 { println!("        家不見了，少了 {broken} 塊"); mood::say(bot, Mood::Gone); }
    else if broken > 0 { println!("        家破了 {broken} 塊"); mood::say(bot, Mood::Broken); }
    if taller > 0 { println!("        屋頂上面多了東西，高了 {taller} 格"); mood::say(bot, Mood::Taller); }
    if changed > 0 { println!("        有 {changed} 塊被換成別的，或放了別人的箱子，不拆"); mood::say(bot, Mood::Changed); }
    if broken == 0 && taller == 0 && changed == 0 { mood::say(bot, Mood::Home); }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 鐵有多的才做鐵鎬，做完還要留 24 個；鐵鎬還夠用就不做
    #[test]
    fn forges_iron_pickaxes_from_spare_iron() {
        assert_eq!((forges(0, 46), forges(0, 27), forges(0, 26), forges(199, 46), forges(200, 46)), (true, true, false, true, false));
    }
    /// 箱子裡有、身上不夠的才拿
    #[test]
    fn restocks_from_the_boxes() {
        let pile = |all: &[(&str, i32)]| -> Pile { all.iter().map(|&(k, n)| (k.to_string(), n)).collect() };
        let there = pile(&[("bread", 10), ("cooked_beef", 64), ("torch", 100), ("iron_helmet", 2), ("diamond_sword", 1), ("iron_sword", 1), ("shears", 1)]);
        let gear = [("iron_sword".to_string(), "diamond_sword".to_string()), ("iron_helmet".into(), "diamond_helmet".into()), ("bucket".into(), "water_bucket".into())];
        assert_eq!(wants(&pile(&[("bread", 2), ("torch", 3)]), &there, &gear, false), pile(&[("bread", 10), ("cooked_beef", 12), ("torch", 61), ("diamond_sword", 1), ("iron_helmet", 1)]));
        assert!(wants(&pile(&[("bread", 20), ("torch", 20)]), &there, &[], false).is_empty());
        assert_eq!(wants(&pile(&[("bread", 20), ("torch", 20)]), &there, &[], true), pile(&[("shears", 1)]));
    }
    /// 一次燒很多：缺最多的先放，每爐 64 個，煤和材料不夠就少放
    #[test]
    fn fills_every_furnace() {
        let pile = |all: &[(&str, i32)]| -> Pile { all.iter().map(|&(k, n)| (k.to_string(), n)).collect() };
        let lack = pile(&[("stone", 200), ("glass", 10)]);
        assert_eq!(loads(&lack, &pile(&[("cobblestone", 999), ("sand", 5), ("coal", 64)]), 5), [("cobblestone", 64), ("cobblestone", 64), ("cobblestone", 64), ("cobblestone", 8), ("sand", 5)]);
        assert_eq!(loads(&lack, &pile(&[("cobblestone", 999), ("coal", 2)]), 5), [("cobblestone", 16)]);
        assert!(loads(&lack, &pile(&[("cobblestone", 999)]), 5).is_empty(), "沒有煤");
        let logs = |coal, oak| pile(&[("cobblestone", 272), ("coal", coal), ("oak_log", oak), ("birch_log", 100)]);
        assert_eq!(loads(&lack, &logs(8, 639), 5), [("oak_log", 64)], "煤只夠一爐，先燒木炭");
        assert_eq!(loads(&lack, &logs(12, 639), 5), [("oak_log", 64), ("cobblestone", 32)], "剩的煤照樣燒石頭");
        assert_eq!(loads(&lack, &logs(64, 639), 5)[0], ("cobblestone", 64), "煤夠就不燒木頭");
        assert_eq!(loads(&lack, &logs(8, 130), 5), [("cobblestone", 64)], "原木不多就留著蓋房子");
        assert_eq!(bales(20, 200, 20), (0, 0), "不多就留著");
        assert_eq!(bales(0, 7000, 20), (640, 71));
        assert_eq!(bales(0, 7000, 3), (0, 0), "沒位子就不拿");
        let iron = pile(&[("raw_iron", 39), ("coal", 64)]);
        assert_eq!(loads(&crate::smith::smelts(&iron), &iron, 2), [("raw_iron", 39)], "箱子裡的生鐵也要燒");
        assert!(loads(&pile(&[]), &pile(&[("cobblestone", 999), ("coal", 9)]), 5).is_empty());
    }
    /// 只去有東西要拿和要放的熔爐，空的不用走一趟
    #[test]
    fn visits_only_the_furnaces_it_needs() {
        let [home, smith, far] = [(0, 0), (35, 30), (60, 30)].map(|(x, z)| azalea::BlockPos::new(x, 64, z));
        let go = |full: Option<azalea::BlockPos>, loads| stops(vec![far, smith, home], |p| full == Some(p), loads, home.south(1));
        assert_eq!(go(None, 1), [home]);
        assert_eq!(go(Some(smith), 1), [smith, home], "先去拿的時候順便放，放不進去才去空的");
        assert_eq!(go(Some(smith), 2), [smith, home, far]);
        assert_eq!(go(Some(smith), 0), [smith], "只拿不放");
        assert_eq!(go(None, 3).len(), 3);
    }
    /// 種子丟到剩 512 顆以上，不會丟過頭；落葉全丟
    #[test]
    fn throws_out_only_the_extra() {
        let bag: Vec<(usize, i32)> = (0..10).map(|n| (n, 64)).collect();
        assert_eq!(extra(&bag, 1728, 512).len(), 10, "箱子裡還很多");
        assert_eq!(extra(&bag, 0, 512).len(), 2);
        assert_eq!(extra(&bag, 0, 0).len(), 10);
        assert!(extra(&[(3, 64), (4, 22)], 440, 512).is_empty());
        assert_eq!(extra(&[(3, 64), (4, 22)], 470, 512), [4], "整疊會丟過頭，只丟零頭");
        for there in 0..700 { let gone: i32 = extra(&bag, there, 512).iter().map(|&n| bag[n].1).sum(); assert!(gone == 0 || there + 640 - gone >= 512); }
    }
    /// 墊腳的快沒了就要去挖，地獄石也算
    #[test]
    fn keeps_blocks_to_stand_on() {
        let of = |k: &str, n: i32| Pile::from([(k.to_string(), n)]);
        assert!(thin(&Pile::new()) > 0 && thin(&of("andesite", 500)) > 0 && thin(&of("dirt", 20)) > 0);
        assert_eq!((thin(&of("netherrack", 307)), thin(&of("cobblestone", 64))), (0, 0));
    }
    /// 出門要帶什麼回來：箱子裡有的不用再找，做得出來的換算成原料；不知道去哪裡拿的，沒有就不算
    #[test]
    fn knows_what_to_bring() {
        let map = |all: &[(&str, i32)]| all.iter().map(|&(k, n)| (k.to_string(), n)).collect::<Pile>();
        let need = |all: &[(&str, usize)]| all.iter().flat_map(|&(k, n)| vec![k.to_string(); n]).collect::<Vec<_>>();
        let lamps = need(&[("oak_fence", 12), ("torch", 6)]);
        // 柵欄 12 個要 16 片木板和 8 根木棒，一共 5 根原木。沒有煤，火把就不算
        assert_eq!(tally(&lamps, &map(&[])), (12, 0, map(&[("oak_log", 5)])));
        assert_eq!(tally(&lamps, &map(&[("coal", 2), ("stick", 40), ("oak_planks", 16)])), (18, 18, map(&[])));
        assert_eq!(tally(&need(&[("andesite", 18)]), &map(&[("andesite", 4)])), (4, 4, map(&[])), "安山岩只算手上有的");
        assert_eq!(tally(&need(&[("cobblestone", 18), ("cobblestone_slab", 2)]), &map(&[("cobblestone", 9)])), (20, 9, map(&[("cobblestone", 12)])), "半磚一次要用三個");
        assert_eq!(tally(&need(&[("glass_pane", 16)]), &map(&[])), (0, 0, map(&[("glass", 6)])));
        // 附魔台的書櫃：甘蔗和木頭都有，只差皮革。有 4 張就先做一個
        let shelf = |hides: i32| tally(&need(&[("bookshelf", 15)]), &map(&[("sugar_cane", 291), ("oak_log", 64), ("leather", hides)]));
        assert_eq!((shelf(0), shelf(4)), ((0, 0, map(&[("leather", 45)])), (1, 1, map(&[("leather", 41)]))));
    }
}
