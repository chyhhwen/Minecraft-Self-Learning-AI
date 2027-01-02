//! 把很多塊領地併成一個。每一塊先選好新的範圍，再把 estate 底下的一個舊區域直接換大；
//! 換不了才先拿掉舊的再加。一次換一塊，不會整片都沒有保護。沒換成就把拿掉的補回去。
//! 伺服器上真的領地記在 runs/deeds.txt。runs/claim.txt 是她平常種田、砍樹、蓋東西的範圍，不跟著變大，不然會跑到外城去種田
use crate::{act::Try, claim::{self, Area, MAIN, PRICE, SIDE, cut_by, meet, size, sized}};
use azalea::{ecs::query::Without, entity::LocalEntity, player::GameProfileComponent, prelude::*, registry::builtin::EntityKind};

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/deeds.txt");
/// 伺服器規定一個領地最多幾個區域
const PARTS: usize = 6;
/// 舊家的領地，站在 runs/home.txt 那一格選 2 3 2 畫的
const HUT: &str = "chome";

/// 伺服器上的一塊地。part 是 estate 底下的一個區域，不然就是自己一個領地
#[derive(Clone, Debug, PartialEq)]
struct Deed { name: String, part: bool, area: Area }
fn write(all: &[Deed]) -> String { all.iter().map(|d| format!("{} {} {}\n", if d.part { "part" } else { "own" }, d.name, d.area.map(|n| n.to_string()).join(" "))).collect() }
fn read(s: &str) -> Vec<Deed> {
    s.lines().filter_map(|l| { let w: Vec<&str> = l.split_whitespace().collect(); let area = w.get(2..)?.iter().filter_map(|n| n.parse().ok()).collect::<Vec<i32>>().try_into().ok()?; Some(Deed { name: w[1].into(), part: w[0] == "part", area }) }).collect()
}
fn load() -> Vec<Deed> { read(&std::fs::read_to_string(FILE).unwrap_or_default()) }
/// 伺服器上真的領地。還沒併過就是空的
pub fn town() -> Vec<Area> { load().into_iter().map(|d| d.area).collect() }
/// 給畫面看：有幾個領地
pub fn count() -> usize { let all = load(); if all.is_empty() { claim::load().len() } else { all.iter().filter(|d| !d.part).count() + 1 } }

/// 跟伺服器打交道的事。測試的時候換成假的
trait Desk {
    /// 選好 a。座標、價錢和身上的錢都要對，只選不花錢
    async fn pick(&mut self, a: &Area) -> Try;
    /// 下指令，回傳伺服器說了什麼
    async fn tell(&mut self, what: &str) -> Vec<String>;
    /// 等到附近沒有別人也沒有怪物
    async fn calm(&mut self) -> Try;
    fn save(&mut self, all: &[Deed]) -> Try;
}

/// 切成每邊最多 64 格的幾塊，從北到南，一排往東一排往西。接著畫旁邊的，舊的拿掉以後很快就補上
fn tiles(a: &Area) -> Vec<Area> {
    let cut = |k: usize| (a[k]..=a[k + 3]).step_by(SIDE as usize).map(move |n| (n, (n + SIDE - 1).min(a[k + 3]))).collect::<Vec<_>>();
    cut(2).into_iter().enumerate().flat_map(|(n, z)| { let mut row = cut(0); if n % 2 == 1 { row.reverse(); } row.into_iter().map(move |x| [x.0, a[1], z.0, x.1, a[4], z.1]) }).collect()
}
/// 兩塊重疊幾格
fn shared(a: &Area, b: &Area) -> i32 { if meet(a, b) { (0..3).map(|k| a[k + 3].min(b[k + 3]) - a[k].max(b[k]) + 1).product() } else { 0 } }
/// a 扣掉 all 以後剩下的
fn rest(a: &Area, all: &[Deed]) -> Vec<Area> { all.iter().fold(vec![*a], |left, d| left.into_iter().flat_map(|p| cut_by(p, &d.area, [2, 0, 1])).collect()) }
fn parts(all: &[Deed]) -> usize { all.iter().filter(|d| d.part).count() }
fn sum(all: &[Deed]) -> i32 { all.iter().filter(|d| d.part).map(|d| size(&d.area)).sum() }
/// 伺服器這幾句話裡有沒有提到這個名字
fn says(said: &[String], name: &str) -> bool { said.iter().any(|l| l.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == name)) }
/// 換哪一個舊的區域：換了以後少保護最少的，一樣的話挑大的，差額比較少
fn victim(all: &[Deed], tiles: &[Area], t: &Area) -> Option<usize> {
    let bare = |a: &Area| size(a) - shared(a, t) - all.iter().filter(|d| d.part && tiles.contains(&d.area)).map(|d| shared(a, &d.area)).sum::<i32>();
    (0..all.len()).filter(|&i| all[i].part && !tiles.contains(&all[i].area)).min_by_key(|&i| (bare(&all[i].area), -size(&all[i].area)))
}

/// 這個領地多大，沒有這個領地就是 None。沒聽到回答就再問，不能當成沒有
async fn info(d: &mut impl Desk, name: &str) -> Try<Option<i32>> {
    for _ in 0..4 {
        let said = d.tell(&format!("/res info {name}")).await;
        if let Some(n) = sized(&said, name) { return Ok(Some(n)); }
        if said.iter().any(|l| l.contains("無效的領地")) { return Ok(None); }
    }
    Err(format!("問不到 {name} 有多大").into())
}
async fn total(d: &mut impl Desk) -> Try<i32> { Ok(info(d, MAIN).await?.ok_or("沒有 estate 這個領地")?) }
/// 下完指令，看 estate 的大小變成 want 了沒有。不看它怎麼說，看真的大小。變成別的大小就停
async fn became(d: &mut impl Desk, all: &[Deed], want: i32) -> Try<bool> {
    let now = total(d).await?;
    if now == want { return Ok(true); }
    if now == sum(all) { return Ok(false); }
    Err(format!("estate 應該是 {want} 或 {} 格，伺服器說 {now} 格，先停", sum(all)).into())
}
/// 拿掉第 i 塊
async fn drop(d: &mut impl Desk, all: &mut Vec<Deed>, i: usize) -> Try {
    let a = all[i].clone();
    if a.part {
        d.tell(&format!("/res area remove {MAIN} {}", a.name)).await;
        if !became(d, all, sum(all) - size(&a.area)).await? { return Err(format!("{MAIN} 的 {} 拿不掉", a.name).into()); }
    } else {
        d.tell(&format!("/res remove {}", a.name)).await;
        if info(d, &a.name).await?.is_some() { d.tell("/res confirm").await; }
        if info(d, &a.name).await?.is_some() { return Err(format!("{} 刪不掉", a.name).into()); }
    }
    println!("        拿掉 {}：{:?}", a.name, a.area);
    all.remove(i);
    d.save(all)
}
/// 照選好的範圍加一個區域。沒成就回傳伺服器說了什麼
async fn add(d: &mut impl Desk, all: &mut Vec<Deed>, a: &Area, name: &str) -> Try<Option<Vec<String>>> {
    let said = d.tell(&format!("/res area add {MAIN} {name}")).await;
    if !became(d, all, sum(all) + size(a)).await? { return Ok(Some(said)); }
    all.push(Deed { name: name.into(), part: true, area: *a });
    d.save(all)?;
    Ok(None)
}
/// 這台伺服器的脾氣，試過才知道：能不能直接換大，撞到的時候會不會說是跟誰
struct Ways { swap: bool, names: bool }
/// 畫好 t 這一塊，已經選好了
async fn lay(d: &mut impl Desk, all: &mut Vec<Deed>, tiles: &[Area], t: &Area, name: &str, ways: &mut Ways) -> Try {
    for _ in 0..24 {
        let old = victim(all, tiles, t);
        let said = match old {
            Some(i) if ways.swap => {
                let was = all[i].clone();
                let said = d.tell(&format!("/res area replace {MAIN} {}", was.name)).await;
                if became(d, all, sum(all) - size(&was.area) + size(t)).await? {
                    println!("        {} 換大了：{t:?}", was.name);
                    all[i].area = *t;
                    return d.save(all);
                }
                said
            }
            Some(i) if parts(all) >= PARTS => { drop(d, all, i).await?; continue; }
            _ => { let Some(said) = add(d, all, t, name).await? else { println!("        加了 {name}：{t:?}"); return Ok(()) }; said }
        };
        // 會說名字的伺服器，說的又不是自己的：那是別人的地，不要再拿掉自己的
        if all.iter().any(|a| !a.part && says(&said, &a.name)) { ways.names = true; }
        else if ways.names && !says(&said, MAIN) { return Err(format!("伺服器不給畫 {t:?}：{}", said.join("／")).into()); }
        // 撞到自己的：說了名字的先讓開，沒說就把疊到的獨立領地和區域一塊一塊讓開
        let mine = |a: &Deed| meet(&a.area, t) && !tiles.contains(&a.area);
        let way = all.iter().position(|a| !a.part && mine(a) && says(&said, &a.name)).or_else(|| all.iter().position(|a| !a.part && mine(a)))
            .or_else(|| (0..all.len()).find(|&i| all[i].part && mine(&all[i]) && (!ways.swap || Some(i) != old)));
        if let Some(i) = way { drop(d, all, i).await?; continue; }
        // 這台伺服器不認得換大的指令。撞到別人的話不算
        if ways.swap && said.iter().any(|l| ["用法", "未知", "無效"].iter().any(|w| l.contains(w))) { println!("        不能直接換大，改成先拿掉再加"); ways.swap = false; continue; }
        return Err(format!("伺服器不給畫 {t:?}：{}", said.join("／")).into());
    }
    Err("試了很多次都畫不成".into())
}
/// 舊的地現在沒有保護的，一塊一塊補回去
async fn mend(d: &mut impl Desk, all: &mut Vec<Deed>, old: &[Area]) -> Try {
    for p in old.iter().flat_map(|a| rest(a, all)).collect::<Vec<_>>() {
        let name = (2..).map(|n| format!("{MAIN}{n}")).find(|n| all.iter().all(|d| d.name != *n)).unwrap();
        d.pick(&p).await?;
        if parts(all) < PARTS && add(d, all, &p, &name).await?.is_none() { continue; }
        d.tell(&format!("/res create {name}")).await;
        if info(d, &name).await? != Some(size(&p)) { return Err(format!("{p:?} 補不回去，現在沒有保護").into()); }
        all.push(Deed { name, part: false, area: p });
        d.save(all)?;
    }
    Ok(())
}
/// 伺服器上現在有哪些。had 是上次記的；跟伺服器對一次，斷線的時候做到一半的也接得上
async fn book(d: &mut impl Desk, mut had: Vec<Deed>, tiles: &[Area]) -> Try<Vec<Deed>> {
    let listed = d.tell(&format!("/res area list {MAIN}")).await;
    if !says(&listed, "main") && !had.iter().any(|a| a.part && says(&listed, &a.name)) { return Err("看不到 estate 有哪些區域".into()); }
    let mut all = vec![];
    for mut a in had.drain(..) {
        a.part = says(&listed, &a.name);
        if !a.part { match info(d, &a.name).await? { Some(n) if n == size(&a.area) => {} None => continue, Some(n) => return Err(format!("{} 是 {n} 格，跟紀錄不一樣，不動", a.name).into()) } }
        all.push(a);
    }
    for (n, t) in tiles.iter().enumerate() { let name = format!("t{}", n + 1); if says(&listed, &name) && all.iter().all(|a| a.name != name) { all.push(Deed { name, part: true, area: *t }); } }
    let off = total(d).await? - sum(&all);
    if off != 0 {
        // 換大了，還沒記下來就斷線：差多少剛好是哪一塊
        let t = tiles.iter().find(|t| all.iter().all(|a| a.area != **t)).ok_or("大小對不上")?;
        let i = all.iter().position(|a| a.part && size(t) - size(&a.area) == off).ok_or(format!("estate 比紀錄多 {off} 格，先停"))?;
        all[i].area = *t;
    }
    Ok(all)
}
/// 全部併成 to 這一塊。old 是舊的地，had 是上次記的，first 是第一次做、還沒動過
async fn unite(d: &mut impl Desk, old: &[Area], had: Vec<Deed>, to: &Area, first: bool) -> Try {
    let tiles = tiles(to);
    if tiles.len() > PARTS { return Err(format!("要 {} 個區域，一個領地最多 {PARTS} 個", tiles.len()).into()); }
    let mut all = book(d, had, &tiles).await?;
    let bare = |all: &[Deed]| old.iter().flat_map(|a| rest(a, all)).map(|a| size(&a)).sum::<i32>();
    println!("  現在有 {} 個區域、{} 個另外的領地，沒保護到 {} 格", parts(&all), all.len() - parts(&all), bare(&all));
    if first && bare(&all) > 0 { return Err("伺服器上的領地跟紀錄不一樣，不動".into()); }
    d.save(&all)?;
    let mut ways = Ways { swap: true, names: false };
    for (n, t) in tiles.iter().enumerate() {
        if all.iter().any(|a| a.area == *t) { continue; }
        // 有別人或怪物就先停，下次接著做。已經有地方沒保護就不能停
        if let Err(e) = d.calm().await { if bare(&all) == 0 { return Err(e); } println!("        {e}，可是有地方沒保護，接著做"); }
        let did = async { d.pick(t).await?; lay(d, &mut all, &tiles, t, &format!("t{}", n + 1), &mut ways).await }.await;
        if let Err(e) = did {
            println!("  沒畫成：{e}。把舊的地補回去");
            mend(d, &mut all, old).await?;
            return Err(e);
        }
        println!("  第 {} 塊好了，剩 {:?} 金幣，還有 {} 格暫時沒保護", n + 1, crate::coin::have(), bare(&all));
    }
    while let Some(i) = all.iter().position(|a| !tiles.contains(&a.area)) { drop(d, &mut all, i).await?; }
    if total(d).await? != size(to) { return Err("大小跟要的不一樣".into()); }
    Ok(())
}

struct Server<'a>(&'a Client);
impl Desk for Server<'_> {
    async fn pick(&mut self, a: &Area) -> Try { claim::ready(self.0, a).await }
    async fn tell(&mut self, what: &str) -> Vec<String> { claim::ask(self.0, what).await }
    async fn calm(&mut self) -> Try {
        for _ in 0..90 {
            if !others(self.0)? && crate::act::menace(self.0, 12.)?.is_empty() { return Ok(()); }
            self.0.wait_ticks(20).await;
        }
        Err("附近一直有別人或怪物".into())
    }
    fn save(&mut self, all: &[Deed]) -> Try { Ok(crate::trial::save(FILE, write(all))?) }
}
/// 這個玩家信得過嗎：環境變數 FRIENDS 裡有名字的，用逗號隔開。名字要完全一樣
fn friend(all: &str, who: &str) -> bool { all.split(',').any(|n| !who.is_empty() && n.trim() == who) }
/// 看得到信不過的玩家嗎。外掛的假人不在玩家名單裡，不算
fn others(bot: &Client) -> azalea::Result<bool> {
    let known = std::env::var("FRIENDS").unwrap_or_default();
    for e in crate::see::near::<Without<LocalEntity>>(bot)? {
        if e.kind()? == EntityKind::Player && e.query_self::<&GameProfileComponent, _>(|p| p.0.name.clone()).is_ok_and(|n| crate::talk::real(bot, &n) && !friend(&known, &n)) { return Ok(true); }
    }
    Ok(false)
}
/// 把全部的領地併成 to 這一塊，只收差額的話會比整塊的價錢少。中途斷線的話再下一次會接著做
pub async fn whole(bot: &Client, to: &Area) -> Try {
    let mut old = claim::load();
    if old.is_empty() || !old.iter().all(|a| rest(a, &[Deed { name: String::new(), part: true, area: *to }]).is_empty()) { return Err("新的範圍沒有包住全部的舊領地，不動".into()); }
    let mut had = load();
    if had.is_empty() {
        had = old.iter().enumerate().map(|(i, a)| Deed { name: if i == 0 { "main".into() } else { format!("{MAIN}{}", i + 1) }, part: true, area: *a }).collect();
        if let Some(h) = crate::home::load() { let h = h.0; had.push(Deed { name: HUT.into(), part: false, area: [h.x - 2, h.y - 3, h.z - 2, h.x + 2, h.y + 3, h.z + 2] }); }
    }
    old.extend(had.iter().filter(|d| d.name == HUT).map(|d| d.area));
    let cost = size(to) as f64 * PRICE;
    let coins = crate::coin::have();
    println!("  要併成 {to:?}，最多 {cost:.2} 金幣，現在有 {coins:?}");
    let first = load().is_empty();
    if first && coins.is_none_or(|n| n < cost + 1.) { return Err("金幣不夠".into()); }
    unite(&mut Server(bot), &old, had, to, first).await?;
    println!("  併好了，只剩 {MAIN} 一個領地，剩 {:?} 金幣", crate::coin::have());
    crate::trace::mark("全部的領地併成一個");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    const TO: Area = [-374, 57, -176, -247, 100, 15];
    const OLD: [Area; 10] = [[-314, 57, -55, -274, 75, -15], [-301, 76, -46, -287, 80, -42], [-273, 63, -79, -248, 100, -52], [-314, 63, -14, -274, 77, 15], [-273, 63, -51, -250, 73, 3], [-339, 63, -57, -315, 86, 5], [-341, 63, 6, -315, 86, 14], [-341, 63, -79, -315, 90, -58], [-314, 63, -77, -274, 100, -56], [-273, 63, 4, -248, 86, 14]];
    const HOME: Area = [-275, 60, -85, -271, 66, -81];
    /// 哪幾塊是 estate 底下的區域
    const INNER: [usize; 6] = [0, 1, 2, 3, 4, 6];
    /// 照 Residence 的規矩回話的假伺服器
    struct Fake { lands: BTreeMap<String, Vec<(String, Area)>>, at: Option<Area>, paid: f64, kept: Vec<Deed>, swap: bool, overlap: bool, named: bool, left: usize, worst: i32, ruined: usize }
    impl Fake {
        fn new(swap: bool, overlap: bool, named: bool) -> Fake {
            let name = |i: usize| if i == 0 { "main".into() } else { format!("estate{}", i + 1) };
            let mut lands = BTreeMap::from([(MAIN.to_string(), INNER.map(|i| (name(i), OLD[i])).to_vec()), (HUT.into(), vec![("main".into(), HOME)])]);
            for i in (0..10).filter(|i| !INNER.contains(i)) { lands.insert(name(i), vec![("main".into(), OLD[i])]); }
            Fake { lands, at: None, paid: 0., kept: vec![], swap, overlap, named, left: usize::MAX, worst: 0, ruined: 0 }
        }
        fn had() -> Vec<Deed> { OLD.iter().enumerate().map(|(i, a)| Deed { name: if i == 0 { "main".into() } else { format!("estate{}", i + 1) }, part: true, area: *a }).chain([Deed { name: HUT.into(), part: false, area: HOME }]).collect() }
        fn old() -> Vec<Area> { OLD.into_iter().chain([HOME]).collect() }
        fn all(&self) -> Vec<Deed> { self.lands.iter().filter(|l| l.0 != "other").flat_map(|(_, v)| v.iter().map(|(n, a)| Deed { name: n.clone(), part: true, area: *a })).collect() }
        fn bare(&self) -> i32 { Fake::old().iter().flat_map(|a| rest(a, &self.all())).map(|a| size(&a)).sum() }
        /// 撞到誰。but 是要換掉的那個區域
        fn hit(&self, res: &str, but: &str) -> Option<String> {
            let a = self.at?;
            self.lands.iter().find(|(n, v)| (*n != res || !self.overlap) && v.iter().any(|(id, b)| !(*n == res && id == but) && meet(&a, b))).map(|(n, _)| if self.named { format!("這個範圍跟領地 {n} 重疊") } else { "這個範圍跟別的領地重疊".into() })
        }
        fn answer(&mut self, what: &str) -> Vec<String> {
            let w: Vec<&str> = what.split_whitespace().collect();
            let one = |s: &str| vec![s.to_string()];
            match w[1..] {
                ["info", n] => match self.lands.get(n) { Some(v) => vec![format!("領地：{n} 擁有者：x"), format!("總計尺寸：{} 立方格（1 平方格）", v.iter().map(|a| size(&a.1)).sum::<i32>())], None => one("無效的領地...") },
                ["area", "list", n] => self.lands[n].iter().map(|a| a.0.clone()).collect(),
                ["area", "remove", n, id] => { let v = self.lands.get_mut(n).unwrap(); if v.len() > 1 { v.retain(|a| a.0 != id); } vec![] }
                ["area", "replace", n, id] => {
                    if !self.swap { return one("用法：/res area ?"); }
                    if let Some(no) = self.hit(n, id) { return vec![no]; }
                    let a = self.at.unwrap();
                    let old = self.lands.get_mut(n).unwrap().iter_mut().find(|v| v.0 == id).unwrap();
                    self.paid += (size(&a) - size(&old.1)).max(0) as f64 * PRICE;
                    old.1 = a;
                    one("好了")
                }
                ["area", "add", n, id] => {
                    if self.lands[n].len() >= PARTS { return one("你已達到了領地最大允許尺寸。"); }
                    if let Some(no) = self.hit(n, "") { return vec![no]; }
                    self.paid += size(&self.at.unwrap()) as f64 * PRICE;
                    self.lands.get_mut(n).unwrap().push((id.into(), self.at.unwrap()));
                    one("已建立領地區域")
                }
                ["create", n] => { if self.hit("", "").is_none() && !self.lands.contains_key(n) { self.paid += size(&self.at.unwrap()) as f64 * PRICE; self.lands.insert(n.into(), vec![("main".into(), self.at.unwrap())]); } vec![] }
                ["remove", n] => { self.ruined += 1; self.lands.remove(n); vec![] }
                _ => vec![],
            }
        }
    }
    impl Desk for Fake {
        async fn pick(&mut self, a: &Area) -> Try { if self.left == 0 { return Err("斷線".into()); } assert!((0..3).all(|k| a[k + 3] - a[k] < SIDE)); self.at = Some(*a); Ok(()) }
        async fn tell(&mut self, what: &str) -> Vec<String> {
            if self.left == 0 { return vec![]; }
            self.left -= 1;
            let said = self.answer(what);
            self.worst = self.worst.max(self.bare());
            // 最後一句做了，可是沒聽到回答就斷線
            if self.left == 0 { vec![] } else { said }
        }
        async fn calm(&mut self) -> Try { Ok(()) }
        fn save(&mut self, all: &[Deed]) -> Try { if self.left > 0 { self.kept = all.to_vec(); } Ok(()) }
    }
    fn run<T>(f: impl Future<Output = T>) -> T { tokio::runtime::Runtime::new().unwrap().block_on(f) }
    fn done(f: &Fake) { assert_eq!(f.lands.keys().filter(|n| *n != "other").collect::<Vec<_>>(), [MAIN]); let mut a: Vec<Area> = f.lands[MAIN].iter().map(|a| a.1).collect(); a.sort(); let mut b = tiles(&TO); b.sort(); assert_eq!(a, b); assert_eq!(f.bare(), 0); }

    #[test]
    fn cuts_the_town_in_six() {
        let t = tiles(&TO);
        assert_eq!((t.len(), t[0], t[5]), (6, [-374, 57, -176, -311, 100, -113], [-310, 57, -48, -247, 100, 15]));
        assert!(t.windows(2).all(|w| (0..3).filter(|&k| w[0][k] != w[1][k]).count() == 1), "每一塊都接著上一塊");
        assert!(t.iter().all(|a| size(a) == 64 * 64 * 44) && t.iter().map(size).sum::<i32>() == size(&TO));
        assert_eq!(read(&write(&Fake::had())), Fake::had());
    }
    #[test]
    fn trusts_only_the_named_ones() {
        assert!(friend("Aa, Bb", "Bb") && friend("Aa", "Aa"));
        assert!(!friend("", "Aa") && !friend("Aa,", "") && !friend("Aab", "Aa") && !friend("aa", "Aa"));
    }
    /// 伺服器的規矩有幾種可能，都要併得成，付的錢不超過整塊的價錢
    #[test]
    fn ends_up_with_one_claim() {
        for swap in [true, false] { for overlap in [true, false] { for named in [true, false] {
            let mut f = Fake::new(swap, overlap, named);
            run(unite(&mut f, &Fake::old(), Fake::had(), &TO, true)).unwrap();
            done(&f);
            println!("能換大 {swap}、自己可以疊 {overlap}、說名字 {named}：付 {:.2}，最多 {} 格暫時沒保護", f.paid, f.worst);
            assert!(f.paid <= size(&TO) as f64 * PRICE + 0.01);
            // 舊的六個區域 98,780 格已經付過。最糟是第 4 塊剛要換的那幾秒：estate2、estate7、estate6、estate8 和 estate9 剩下的 3,344 格
            assert!(!swap || !overlap || (f.paid - (10_813.44 - 987.80)).abs() < 0.01 && f.worst <= 375 + 5_832 + 37_800 + 16_632 + 3_344, "換大只付差額");
        } } }
    }
    /// 最北邊就有別人的地：什麼都不刪，不花錢
    #[test]
    fn stops_before_it_loses_anything() {
        for (swap, overlap) in [(true, true), (true, false)] {
            let mut f = Fake::new(swap, overlap, true);
            f.lands.insert("other".into(), vec![("main".into(), [-350, 60, -150, -340, 70, -140])]);
            assert!(run(unite(&mut f, &Fake::old(), Fake::had(), &TO, true)).is_err());
            assert_eq!((f.ruined, f.paid, f.worst), (0, 0., 0));
        }
    }
    /// 做到一半才撞到別人的：舊的地都要補回去
    #[test]
    fn puts_the_old_land_back() {
        for swap in [true, false] { for overlap in [true, false] { for named in [true, false] { for at in [[-370, 60, -100, -360, 70, -90], [-370, 60, 0, -360, 70, 9], [-246 - 64, 90, 0, -300, 99, 9]] {
            let mut f = Fake::new(swap, overlap, named);
            f.lands.insert("other".into(), vec![("main".into(), at)]);
            assert!(run(unite(&mut f, &Fake::old(), Fake::had(), &TO, true)).is_err());
            assert_eq!(f.bare(), 0, "{swap} {overlap} {at:?}");
            assert!(f.paid <= size(&TO) as f64 * PRICE);
        } } } }
    }
    /// 不管斷在哪一句，再下一次都接得上，也不會多付錢
    #[test]
    fn goes_on_after_a_lost_connection() {
        for swap in [true, false] { for cut in 1..140 {
            let mut f = Fake::new(swap, true, true);
            f.left = cut;
            if run(unite(&mut f, &Fake::old(), Fake::had(), &TO, true)).is_ok() { break; }
            f.left = usize::MAX;
            let had = if f.kept.is_empty() { Fake::had() } else { f.kept.clone() };
            run(unite(&mut f, &Fake::old(), had, &TO, false)).unwrap_or_else(|e| panic!("斷在第 {cut} 句：{e}"));
            done(&f);
            assert!(f.paid <= size(&TO) as f64 * PRICE + 0.01, "第 {cut} 句多付了 {}", f.paid);
        } }
    }
}
