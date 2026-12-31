//! 她自己決定要不要出遠門：進地獄看一眼、拿烈焰棒、拿終界珍珠、找終界傳送門、打終界龍。
//! 什麼時候去是 AI 選的：她選了「探險」，這裡看現在該去哪裡，都不用去就照常在附近探險。
//! 去過的時間和結果記在 runs/will.txt。哪一種不想讓她自己去，從 wants 刪掉那一行就好，用 menu 還是叫得動
use crate::{act::{self, Try}, blaze::{self, Goal}, boxes, build, dragon, end, hell, home, nether, stock};
use azalea::prelude::*;
use azalea::registry::builtin::{BlockKind, ItemKind};
use std::sync::atomic::Ordering::Relaxed;
use std::time::SystemTime;

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/will.txt");
/// 成功以後隔幾秒再去；失敗一次隔兩倍，連續失敗每次再加倍，最多 LONG
const REST: u64 = 1800;
const LONG: u64 = 4 * 3600;
/// 一趟多看這麼多區塊就算有進展，大約是走 200 格
const NEW: usize = 80;
/// 終界之眼要備幾顆的材料：12 個框，路上再丟壞幾顆。傳送門開過以後會一直開著，只要 3 顆防身
const EYES: (i32, i32) = (16, 3);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trip { Look, Debris, Loot, Rods, Pearls, Gate, Dragon, Wings }
use Trip::*;
impl Trip {
    /// 記在檔案裡的名字、畫面上寫什麼、最多去幾分鐘
    fn info(self) -> (&'static str, &'static str, u64) {
        match self { Look => ("peek", "進地獄看一眼", 2), Debris => ("debris", "去地獄挖遠古遺骸", 20), Loot => ("loot", "去堡壘遺跡找升級模板", 60), Rods => ("rods", "去地獄找要塞", 60), Pearls => ("pearls", "去地獄找終界珍珠", 60), Gate => ("end", "找終界傳送門", 90), Dragon => ("dragon", "去打終界龍", 120), Wings => ("wings", "去終界城找鞘翅", 120) }
    }
    pub fn label(self) -> &'static str { self.info().1 }
}

/// 決定要知道的。都是身上加箱子裡的
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Know {
    /** 地獄門蓋好了 */ gate: bool, /** 進過地獄 */ been: bool, /** 進過終界 */ end: bool, /** 龍已經倒了 */ won: bool,
    eyes: i32, /** 烈焰粉，一根烈焰棒算兩個 */ power: i32, pearls: i32,
    /** 有弓，箭也夠打龍 */ armed: bool, /** 吃的和搭橋的方塊夠 */ packed: bool, /** 有鑽石鎬，還缺遠古遺骸 */ debris: bool, /** 有鑽石裝，還沒有升級模板 */ loot: bool, /** 拿過鞘翅了 */ wings: bool,
}
/// 現在有理由去的，先去的在前
fn wants(k: &Know) -> Vec<Trip> {
    if !k.packed { return vec![]; }
    let (dig, loot) = (k.gate && k.been && k.debris, k.gate && k.been && k.loot);
    // 龍倒了才有折躍門。眼睛還是要 3 顆找路，珍珠要多 3 顆丟。不夠的先去拿，打龍那趟會把珍珠都做成眼睛
    let (fire, throw) = (k.eyes + k.power >= EYES.1, k.pearls >= 3 && k.eyes + k.pearls - 3 >= EYES.1);
    let hell = !k.wings && k.gate && k.been;
    if k.won { return [(Debris, dig), (Loot, loot), (Wings, !k.wings && fire && throw), (Rods, hell && !fire), (Pearls, hell && !throw)].into_iter().filter(|a| a.1).map(|a| a.0).collect(); }
    let need = if k.end { EYES.1 } else { EYES.0 };
    let (rods, pearls) = (k.eyes + k.power >= need, k.eyes + k.pearls >= need);
    [
        (Look, k.gate && !k.been),
        (Debris, dig),
        (Loot, loot),
        (Rods, k.gate && k.been && !rods),
        (Pearls, k.gate && k.been && !pearls),
        (Dragon, rods && pearls && k.eyes + k.power.min(k.pearls) >= need && k.armed),
        // 還沒有弓就先去看一眼，看過就等有弓再說
        (Gate, rods && pearls && k.eyes + k.power.min(k.pearls) >= need && !k.armed && !k.end),
    ].into_iter().filter(|a| a.1).map(|a| a.0).collect()
}
/// 去過的：什麼時候以後才能再去、連續失敗幾次，還有發生過的大事
#[derive(Clone, Default, Debug, PartialEq)]
struct Past { rest: Vec<(String, u64, u32)>, did: Vec<String> }
impl Past {
    fn load() -> Self { Self::read(&std::fs::read_to_string(FILE).unwrap_or_default()) }
    fn read(s: &str) -> Self {
        let mut p = Past::default();
        for l in s.lines() { match l.split_whitespace().collect::<Vec<_>>()[..] { [name, next, fails] => if let (Ok(t), Ok(n)) = (next.parse(), fails.parse()) { p.rest.push((name.into(), t, n)); }, [what] => p.did.push(what.into()), _ => {} } }
        p
    }
    fn text(&self) -> String { self.did.iter().map(|d| format!("{d}\n")).chain(self.rest.iter().map(|(k, t, n)| format!("{k} {t} {n}\n"))).collect() }
    fn save(&self) { if let Err(e) = crate::trial::save(FILE, self.text()) { println!("        記不下來：{e}"); } }
    fn due(&self, what: &str, now: u64) -> bool { self.rest.iter().find(|r| r.0 == what).is_none_or(|r| now >= r.1) }
    /// 記下這趟的結果，回傳什麼時候以後再去
    fn went(&mut self, what: &str, ok: bool, now: u64) -> u64 {
        let fails = if ok { 0 } else { self.rest.iter().find(|r| r.0 == what).map_or(0, |r| r.2) + 1 };
        let next = now + if ok { REST } else { (REST << fails.min(8)).min(LONG) };
        self.rest.retain(|r| r.0 != what);
        self.rest.push((what.into(), next, fails));
        next
    }
}
fn now() -> u64 { SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }
/// 記一件大事：end 是進過終界，won 是龍倒了
pub fn mark(what: &str) { let mut p = Past::load(); if !p.did.iter().any(|d| d == what) { p.did.push(what.into()); p.save(); } }
/// 別的事也用這一套：做成了隔半小時，白跑一趟就一次比一次晚，重開程式也記得
pub fn due(what: &str) -> bool { Past::load().due(what, now()) }
/// 記下結果，回傳幾分鐘後再去
pub fn went(what: &str, ok: bool) -> u64 {
    let (mut p, now) = (Past::load(), now());
    let next = p.went(what, ok, now);
    p.save();
    (next - now) / 60
}

fn know(bot: &Client) -> azalea::Result<Know> {
    let (have, did) = (stock::with(&stock::bag(bot)?, &boxes::all()), Past::load().did);
    let of = |k: &str| have.get(k).copied().unwrap_or(0);
    let done = |k: &str| did.iter().any(|d| d == k);
    Ok(Know {
        gate: build::portal().is_some(), been: hell::gate().is_some(), end: done("end"), won: done("won"),
        eyes: of("ender_eye"), power: of("blaze_rod") * 2 + of("blaze_powder"), pearls: of("ender_pearl"),
        armed: of("bow") > 0 && act::count(bot, &vec![ItemKind::Arrow, ItemKind::SpectralArrow].into())? + boxes::holds("arrow") >= dragon::ARROWS,
        wings: done("wings") || of("elytra") > 0,
        debris: crate::smith::wants(bot)? > 0, loot: crate::smith::seeks(bot)?,
        packed: act::count(bot, &act::food())? + boxes::holds("bread") >= 16 && ["dirt", "cobblestone", "netherrack", "cobbled_deepslate"].map(of).iter().sum::<i32>() >= 120,
    })
}
/// 現在該去哪裡，沒有就是 None。left 是這場還剩幾分鐘，不夠去一趟就不去；家還在拆或壞了，先顧家
pub fn pick(bot: &Client, left: u64) -> azalea::Result<Option<Trip>> {
    if !build::settled(bot)? { return Ok(None); }
    let (past, now) = (Past::load(), now());
    Ok(wants(&know(bot)?).into_iter().find(|&t| past.due(t.info().0, now) && t.info().2 + 10 <= left))
}
/// 回家準備好就去，做完會傳送回家。一出發就先記成失敗，中途斷線或死了，下一場才不會馬上又去
pub async fn go(bot: &Client, t: Trip) -> Try {
    if !home::warp(bot).await? { return Err("現在回不了家，先不去".into()); }
    let mut past = Past::load();
    let mut dead = past.clone();
    dead.went(t.info().0, false, now());
    dead.save();
    let looked = || match t { Rods => blaze::looked(Goal::Rods), Pearls => blaze::looked(Goal::Pearls), Loot => blaze::looked(Goal::Loot), _ => 0 };
    let before = looked();
    let did = async {
        // 門熄了就再點著
        if matches!(t, Look | Debris | Loot | Rods | Pearls) && let Some(p) = build::portal() && BlockKind::from(act::block(bot, p)?) != BlockKind::NetherPortal { nether::kindle(bot).await?; println!("        傳送門點著了"); }
        end::FIGHT.store(t == Dragon, Relaxed);
        end::WINGS.store(t == Wings, Relaxed);
        hell::trip(bot, match t { Look => None, Debris => Some((Goal::Debris, t.info().2)), Loot => Some((Goal::Loot, t.info().2)), Rods => Some((Goal::Rods, t.info().2)), Pearls => Some((Goal::Pearls, t.info().2)), Gate | Dragon | Wings => Some((Goal::Gate, t.info().2)) }).await
    }.await;
    // 路上可能記了大事，重新讀
    past.did = Past::load().did;
    // 沒拿到，但是看了很多新的地方、活著回來，就不算失敗，半小時後接著找
    let new = looked().saturating_sub(before);
    if new >= NEW { println!("        多看了 {new} 個區塊，下次接著找"); }
    past.went(t.info().0, did.is_ok() || new >= NEW && bot.health()? > 0., now());
    past.save();
    if let Some(r) = past.rest.last() { println!("        下次最快 {} 分鐘後再去", r.1.saturating_sub(now()) / 60); }
    did
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 一步一步來：先看一眼，拿烈焰棒和珍珠，有弓就打龍，沒有弓只去看一眼
    #[test]
    fn goes_one_step_at_a_time() {
        let mut k = Know { packed: true, ..Default::default() };
        assert_eq!(wants(&k), []);
        k.gate = true;
        assert_eq!(wants(&k), [Look]);
        k.been = true;
        assert_eq!(wants(&k), [Rods, Pearls]);
        k.power = 12;
        assert_eq!(wants(&k), [Rods, Pearls], "12 份粉還不夠路上丟壞的");
        k.power = 16;
        assert_eq!(wants(&k), [Pearls]);
        k.pearls = 16;
        assert_eq!(wants(&k), [Gate]);
        assert_eq!(wants(&Know { armed: true, ..k }), [Dragon]);
        assert_eq!(wants(&Know { packed: false, ..k }), [], "吃的和方塊不夠就不去");
        // 缺遺骸就先去挖，在休息的話才輪到下一個；龍倒了也還是會去
        assert_eq!(wants(&Know { debris: true, been: true, gate: true, packed: true, ..Default::default() })[0], Debris);
        assert_eq!(wants(&Know { debris: true, won: true, ..k }), [Debris, Wings]);
        assert_eq!(wants(&Know { debris: true, loot: true, won: true, ..k }), [Debris, Loot, Wings]);
        assert_eq!(wants(&Know { loot: true, been: true, gate: true, packed: true, ..Default::default() }), [Loot, Rods, Pearls], "沒有模板就去找");
        assert_eq!(wants(&Know { debris: true, been: false, ..k })[0], Look, "還沒進過地獄先看一眼");
        // 進過終界，眼睛都放在框裡了：沒有弓就等，有弓只要再湊 3 顆
        k = Know { end: true, power: 2, pearls: 3, ..k };
        assert_eq!(wants(&k), [Rods]);
        k.power = 4;
        assert_eq!(wants(&k), []);
        assert_eq!(wants(&Know { armed: true, ..k }), [Dragon]);
        assert_eq!(wants(&Know { armed: true, won: true, ..k }), [Pearls], "打倒了就不再打，改成去拿鞘翅要的");
        // 龍倒了去拿鞘翅，拿到就不用再去。珍珠要留 3 顆丟折躍門
        assert_eq!(wants(&Know { won: true, pearls: 6, ..k }), [Wings]);
        assert_eq!(wants(&Know { won: true, pearls: 5, ..k }), [Pearls], "打龍那趟用掉了，再去拿");
        assert_eq!(wants(&Know { won: true, pearls: 9, power: 2, ..k }), [Rods]);
        assert_eq!(wants(&Know { won: true, eyes: 3, pearls: 2, ..k }), [Pearls], "折躍門要丟的 3 顆另外算");
        assert_eq!(wants(&Know { won: true, eyes: 3, pearls: 3, ..k }), [Wings]);
        assert_eq!(wants(&Know { won: true, pearls: 6, wings: true, ..k }), []);
    }
    /// 眼睛加粉夠、眼睛加珍珠夠，但是湊起來不夠的話，不能卡住
    #[test]
    fn never_gets_stuck_between_steps() {
        for (eyes, power, pearls, end) in (0..20).flat_map(|a| (0..20).flat_map(move |b| (0..20).flat_map(move |c| [false, true].map(|e| (a, b, c, e))))) {
            let k = Know { packed: true, gate: true, been: true, armed: true, eyes, power, pearls, end, ..Default::default() };
            assert!(!wants(&k).is_empty() && !wants(&Know { won: true, ..k }).is_empty(), "{k:?}");
            assert!(wants(&Know { won: true, wings: true, ..k }).is_empty());
        }
    }
    /// 成功隔半小時；連續失敗 1、2、4 小時，不會再長。存起來再讀回來一樣，每一種分開算
    #[test]
    fn waits_longer_after_each_failure() {
        let mut p = Past::default();
        assert!(p.due("rods", 0));
        let waits: Vec<u64> = (0..5).map(|_| p.went("rods", false, 1000) - 1000).collect();
        assert_eq!(waits, [3600, 7200, 14400, 14400, 14400]);
        assert!(!p.due("rods", 1000 + LONG - 1) && p.due("rods", 1000 + LONG) && p.due("pearls", 1000) && p.due("hunt", 1000));
        p.went("rods", true, 1000);
        assert_eq!(p.rest, [("rods".to_string(), 1000 + REST, 0)]);
        p.did.push("end".into());
        assert_eq!(Past::read(&p.text()), p);
        assert_eq!([Look, Debris, Loot, Rods, Pearls, Gate, Dragon, Wings].map(|t| t.info().0), ["peek", "debris", "loot", "rods", "pearls", "end", "dragon", "wings"]);
    }
}
