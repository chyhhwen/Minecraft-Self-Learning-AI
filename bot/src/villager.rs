//! 跟村民交易：探險的時候看到站在外面的村民，就過去看他要什麼。多的農作物和雜物換綠寶石，再拿綠寶石換蓋東西缺的材料和珍珠。
//! 有名字的多半是伺服器的 NPC，不碰；屋子裡的可能是別人養的，也不進去
use crate::{act::{self, Try}, boxes, nether, ranch, see::{self, Fence}, stock::{self, Pile}};
use azalea::container::handle::ContainerHandle;
use azalea::ecs::query::{Or, With};
use azalea::entity::metadata::{Villager, WanderingTrader};
use azalea::inventory::Menu;
use azalea::prelude::*;
use azalea::protocol::packets::game::{ServerboundSelectTrade, c_merchant_offers::MerchantOffer};
use azalea::registry::builtin::{ItemKind, MenuKind};
use azalea::{BlockPos, EntityRef};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 打開的這個村民賣什麼，伺服器送來的
pub static OFFERS: Mutex<Option<Vec<MerchantOffer>>> = Mutex::new(None);
/// 看過的村民隔多久再去，他一天補兩次貨
const AGAIN: Duration = Duration::from_secs(1200);
static SEEN: Mutex<Vec<(i32, Instant)>> = Mutex::new(vec![]);
/// 看幾格內的
const WIDE: i32 = 16;
/// 可以拿去換綠寶石的，和身上要留幾個
const SPARE: [(&str, i32); 16] = [
    ("wheat", 64), ("carrot", crate::farm::STOCK), ("potato", crate::farm::STOCK), ("beetroot", 0), ("rotten_flesh", 0), ("coal", 48), ("stick", 64), ("string", 8),
    ("chicken", 8), ("porkchop", 8), ("beef", 8), ("mutton", 8), ("cod", 0), ("salmon", 0), ("clay_ball", 0), ("flint", 8),
];
/// 蓋東西沒有缺，也想買的，和最多要有幾個
const GOODS: [(&str, i32); 1] = [("ender_pearl", 16)];
/// 綠寶石留幾個就不再換
const RICH: i32 = 64;

/// 一筆交易：給什麼、拿到什麼、還能換幾次。要給兩樣東西的不做，算成 0 次
#[derive(Clone, Debug, PartialEq)]
struct Deal { give: (String, i32), get: (String, i32), left: i32 }
/// 現在一次要幾個。搶手的會變貴，算法照原版
fn price(count: i32, demand: i32, rate: f32, extra: i32, most: i32) -> i32 { (count + ((count * demand) as f32 * rate).floor().max(0.) as i32 + extra).clamp(1, most) }
impl Deal {
    fn new(o: &MerchantOffer) -> Deal {
        let a = &o.base_cost_a;
        Deal {
            give: (boxes::name(a.item), price(a.count, o.demand, o.price_multiplier, o.special_price_diff, 64)),
            get: (boxes::name(o.result.kind()), o.result.count()), left: if o.out_of_stock || o.cost_b.is_some() { 0 } else { o.max_uses - o.uses },
        }
    }
}
/// 下一筆做哪個、換幾次。有想買的先買，買不起再拿多的去換綠寶石。short 是蓋東西還缺幾個，have 是身上的
fn choose(deals: &[Deal], have: &Pile, short: &Pile) -> Option<(usize, i32)> {
    let of = |k: &str| have.get(k).copied().unwrap_or(0);
    // 付錢那格和拿在手上的都是一疊最多 64 個
    let fits = |d: &Deal, n: i32| n.min(d.left).min(64 / d.get.1.max(1)).min(64 / d.give.1.max(1));
    let buy = deals.iter().enumerate().filter(|(_, d)| d.give.0 == "emerald").filter_map(|(i, d)| {
        let want = short.get(&d.get.0).copied().unwrap_or(0).max(GOODS.iter().find(|g| g.0 == d.get.0).map_or(0, |g| g.1 - of(&d.get.0)));
        let n = fits(d, (want + d.get.1 - 1) / d.get.1.max(1)).min(of("emerald") / d.give.1);
        (n > 0).then_some((i, n))
    }).next();
    let sell = || deals.iter().enumerate().filter(|(_, d)| d.get.0 == "emerald" && of("emerald") < RICH).filter_map(|(i, d)| {
        let keep = SPARE.iter().find(|s| s.0 == d.give.0)?.1;
        let n = fits(d, (of(&d.give.0) - keep) / d.give.1);
        (n > 0).then_some((i, n))
    }).next();
    buy.or_else(sell)
}

/// 還缺什麼、各幾個：原料照 lack，成品是還沒放的扣掉已經有的
fn shorts(lack: &Pile, need: &[String], have: &Pile) -> Pile {
    let mut all = Pile::new();
    for k in need { *all.entry(k.clone()).or_default() += 1; }
    for (k, n) in all.iter_mut() { *n -= have.get(k).copied().unwrap_or(0); }
    all.retain(|_, n| *n > 0);
    for (k, n) in lack { let old = all.entry(k.clone()).or_default(); *old = (*n).max(*old); }
    all
}
/// 附近有沒看過的村民就過去換一次。lack 是蓋東西缺的原料，need 是設計圖上還沒放的每一塊。回傳有沒有做，做了的話人會移動
pub async fn step(bot: &Client, fence: &Fence, lack: &Pile, need: &[String]) -> Try<bool> {
    if act::room(bot)? < 3 { return Ok(false); }
    let me = see::block_at(bot.position()?);
    SEEN.lock().unwrap().retain(|s| s.1.elapsed() < AGAIN);
    // 先問好每個在哪裡，再拿地圖看頭上有沒有屋頂
    let all: Vec<(EntityRef, BlockPos)> = see::near::<Or<(With<Villager>, With<WanderingTrader>)>>(bot)?.into_iter().filter_map(|e| {
        let p = see::block_at(e.position().ok()?);
        let new = e.minecraft_id().is_ok_and(|id| !SEEN.lock().unwrap().iter().any(|s| s.0 == id.0));
        (nether::apart(p, me) <= WIDE && (p.y - me.y).abs() <= 4 && !fence.out(p) && new && !see::named(&e)).then_some((e, p))
    }).collect();
    let found = { let world = bot.world()?; let world = world.read(); all.into_iter().find(|a| (2..=12).all(|y| world.get_block_state(a.1.up(y)).is_some_and(|s| see::solid(s).is_none()))) };
    let Some((e, _)) = found else { return Ok(false) };
    SEEN.lock().unwrap().push((e.minecraft_id()?.0, Instant::now()));
    println!("        看到村民，過去看看");
    // 缺的原料，加上直接拿來蓋的成品
    trade(bot, fence, &e, &shorts(lack, need, &stock::with(&stock::bag(bot)?, &boxes::all()))).await?;
    Ok(true)
}
/// 走到村民旁邊，打開交易，把划算的都換完
pub async fn trade(bot: &Client, fence: &Fence, e: &EntityRef, short: &Pile) -> Try {
    ranch::near(bot, fence, e).await?;
    *OFFERS.lock().unwrap() = None;
    act::face(bot, e.position().map_err(|_| "村民不見了")?.up(1.2)).await?;
    e.interact();
    let mut offers = None;
    for _ in 0..40 { bot.wait_ticks(1).await; offers = OFFERS.lock().unwrap().clone(); if offers.is_some() { break; } }
    let Some(offers) = offers else {
        if let Ok(o) = bot.get_container() && o.id() != 0 { o.send_close(); }
        return Err("他沒有要換東西".into());
    };
    let open = ContainerHandle::new(bot.get_container()?.id(), bot.clone());
    let mut deals: Vec<Deal> = offers.iter().map(Deal::new).collect();
    // 付的東西是伺服器自己從背包拿的，同一種裡有伺服器的特殊東西就不換，才不會被拿走
    let named: Vec<String> = { let m = bot.menu()?; m.slots().iter().filter(|i| i.is_present() && crate::menu::title(i).is_some()).map(|i| boxes::name(i.kind())).collect() };
    deals.iter_mut().filter(|d| named.contains(&d.give.0)).for_each(|d| d.left = 0);
    let mut did = vec![];
    let mut short = short.clone();
    let end = async {
        if open.kind()? != Some(MenuKind::Merchant) { return Err("打開的不是交易".into()); }
        for _ in 0..30 {
            let Some((i, n)) = choose(&deals, &stock::bag(bot)?, &short) else { break };
            let got = swap(bot, &open, i, n, &deals[i]).await?;
            // 一次都沒換成的就不再試
            deals[i].left = if got > 0 { deals[i].left - got } else { 0 };
            if got == 0 { continue; }
            let d = &deals[i];
            if let Some(s) = short.get_mut(&d.get.0) { *s -= got * d.get.1; }
            did.push(format!("{} 個 {} 換 {} 個 {}", got * d.give.1, d.give.0, got * d.get.1, d.get.0));
        }
        Try::Ok(())
    }.await;
    open.close();
    bot.wait_ticks(5).await;
    println!("        跟村民換：{}", if did.is_empty() { "沒有想換的".into() } else { did.join("、") });
    if !did.is_empty() { crate::trace::mark(&format!("跟村民換了 {} 樣東西", did.len())); }
    end
}
/// 選第 i 筆，按 n 次，換到的放進背包。回傳真的換了幾次
async fn swap(bot: &Client, open: &ContainerHandle, i: usize, n: i32, d: &Deal) -> Try<i32> {
    let k: ItemKind = d.get.0.parse().map_err(|_| "沒有這種東西")?;
    let count = || act::count(bot, &k.into());
    let had = count()?;
    bot.write_packet(ServerboundSelectTrade { item: i as u32 });
    for _ in 0..20 { bot.wait_ticks(1).await; if open.menu()?.slot(Menu::MERCHANT_RESULT_SLOT).is_some_and(|s| s.kind() == k) { break; } }
    if !open.menu()?.slot(Menu::MERCHANT_RESULT_SLOT).is_some_and(|s| s.kind() == k) { return Ok(0); }
    let free = { let m = open.menu()?; m.player_slots_range().rev().find(|&n| m.slot(n).is_none_or(|s| s.is_empty())).ok_or("背包滿了")? };
    // 一次一筆拿在手上，才不會把要留的也換掉
    for _ in 0..n { open.left_click(Menu::MERCHANT_RESULT_SLOT); bot.wait_ticks(2).await; }
    open.left_click(free);
    bot.wait_ticks(10).await;
    // 沒付完的拿回背包，下一筆才數得到
    for n in Menu::MERCHANT_PAYMENTS_SLOTS { if open.menu()?.slot(n).is_some_and(|s| s.is_present()) { open.shift_click(n); bot.wait_ticks(3).await; } }
    Ok((count()? - had) / d.get.1.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pile(all: &[(&str, i32)]) -> Pile { all.iter().map(|&(k, n)| (k.to_string(), n)).collect() }
    fn deal(give: (&str, i32), get: (&str, i32), left: i32) -> Deal { Deal { give: (give.0.into(), give.1), get: (get.0.into(), get.1), left } }
    /// 只換多的；缺的才買；買不起先去換綠寶石；賣完了就不換
    #[test]
    fn swaps_only_what_helps() {
        let deals = [deal(("wheat", 20), ("emerald", 1), 16), deal(("emerald", 1), ("bread", 6), 16), deal(("emerald", 9), ("bookshelf", 1), 12), deal(("rotten_flesh", 32), ("emerald", 1), 16)];
        let none = pile(&[]);
        assert_eq!(choose(&deals, &pile(&[("wheat", 83)]), &none), None, "留 64 個小麥");
        assert_eq!(choose(&deals, &pile(&[("wheat", 124)]), &none), Some((0, 3)));
        assert_eq!(choose(&deals, &pile(&[("rotten_flesh", 64)]), &none), Some((3, 2)));
        assert_eq!(choose(&deals, &pile(&[("emerald", 20)]), &none), None, "麵包不用買");
        let short = pile(&[("bookshelf", 15)]);
        assert_eq!(choose(&deals, &pile(&[("emerald", 20)]), &short), Some((2, 2)));
        assert_eq!(choose(&deals, &pile(&[("emerald", 8), ("wheat", 84)]), &short), Some((0, 1)), "差一個，先換綠寶石");
        assert_eq!(choose(&deals, &pile(&[("emerald", RICH), ("wheat", 999)]), &none), None, "綠寶石夠了");
        assert_eq!(choose(&[deal(("wheat", 20), ("emerald", 1), 0)], &pile(&[("wheat", 999)]), &none), None, "賣完了");
    }
    /// 付錢那格放不下超過一疊：100 個小麥分兩次換完；珍珠買到 16 個；一次拿好幾個的，算到夠就好
    #[test]
    fn pays_at_most_one_stack() {
        assert_eq!(choose(&[deal(("wheat", 20), ("emerald", 1), 16)], &pile(&[("wheat", 164)]), &pile(&[])), Some((0, 3)));
        assert_eq!(choose(&[deal(("wheat", 20), ("emerald", 1), 13)], &pile(&[("wheat", 104)]), &pile(&[])), Some((0, 2)));
        assert_eq!(choose(&[deal(("emerald", 1), ("glass", 4), 12)], &pile(&[("emerald", 60)]), &pile(&[("glass", 10)])), Some((0, 3)), "10 個玻璃要買 3 次");
        assert_eq!(choose(&[deal(("emerald", 1), ("glass", 4), 99)], &pile(&[("emerald", 60)]), &pile(&[("glass", 999)])), Some((0, 16)), "手上一疊 64 個");
        assert_eq!(choose(&[deal(("wheat", 20), ("emerald", 1), 9), deal(("emerald", 9), ("glass", 1), 9)], &pile(&[("emerald", 9), ("wheat", 999)]), &pile(&[("glass", 1)])), Some((1, 1)), "先買缺的");
        let pearl = deal(("emerald", 5), ("ender_pearl", 1), 12);
        assert_eq!(choose(&[pearl], &pile(&[("emerald", 64), ("ender_pearl", 10)]), &pile(&[])), Some((0, 6)));
    }
    /// 價錢照原版：搶手變貴，打折最少一個
    #[test]
    fn prices_follow_the_game() {
        assert_eq!([price(20, 0, 0.05, 0, 64), price(20, 4, 0.05, 0, 64), price(20, -8, 0.05, 0, 64), price(5, 0, 0.2, -9, 64), price(40, 40, 0.2, 0, 64), price(3, 3, 0.05, 0, 64)], [20, 24, 20, 1, 64, 3]);
    }
    /// 伺服器送來的一筆讀得懂；賣完的和要給兩樣東西的不做
    #[test]
    fn reads_an_offer() {
        use azalea::protocol::packets::game::c_merchant_offers::{DataComponentExactPredicate, ItemCost};
        use azalea::registry::item::ItemStack;
        let cost = |item, count| ItemCost { item, count, components: DataComponentExactPredicate { expected: vec![] } };
        let offer = MerchantOffer { base_cost_a: cost(ItemKind::Wheat, 20), result: ItemStack::from(ItemKind::Emerald), cost_b: None, out_of_stock: false, uses: 3, max_uses: 16, xp: 2, special_price_diff: 0, price_multiplier: 0.05, demand: 4 };
        assert_eq!(Deal::new(&offer), deal(("wheat", 24), ("emerald", 1), 13));
        assert_eq!(Deal::new(&MerchantOffer { out_of_stock: true, ..offer.clone() }).left, 0);
        assert_eq!(Deal::new(&MerchantOffer { cost_b: Some(cost(ItemKind::Book, 1)), ..offer }).left, 0);
    }
    /// 成品扣掉已經有的，原料照缺的，同一種取多的
    #[test]
    fn knows_what_the_build_still_needs() {
        let need: Vec<String> = ["bookshelf", "bookshelf", "glass", "torch"].map(String::from).into();
        assert_eq!(shorts(&pile(&[("glass", 5), ("sugar_cane", 9)]), &need, &pile(&[("torch", 3), ("bookshelf", 1)])), pile(&[("bookshelf", 1), ("glass", 5), ("sugar_cane", 9)]));
    }
    #[test]
    fn names_are_real() { for k in SPARE.iter().map(|s| s.0).chain(GOODS.iter().map(|g| g.0)) { assert!(k.parse::<ItemKind>().is_ok(), "{k}"); } }
}
