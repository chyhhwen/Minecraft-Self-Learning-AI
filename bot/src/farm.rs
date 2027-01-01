//! 種小麥：採種子、做鋤頭、在水邊開一小塊田，熟了回來收，做成麵包。有胡蘿蔔和馬鈴薯的話，各種一排。
//! 這是 bot 自己的規則，模型不知道。離別人蓋的東西 5 格內不碰。
use crate::{act::{self, Try}, build::{self, Land}, go, see::{self, Fence}};
use azalea::physics::collision::BlockWithShape;
use azalea::block::{BlockState, fluid_state::{FluidKind, FluidState}};
use azalea::prelude::*;
use azalea::registry::{HolderSet, builtin::ItemKind};
use azalea::{BlockPos, ecs::query::With, entity::metadata::{Item, ItemItem}};
use mc_self_learn::{task::{self, Near}, world::*};
use std::{collections::HashSet, sync::Mutex, time::Instant};

/// 種過的田記在這裡，下一場還找得到
const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/farms.txt");
/// 一場最多花幾步去準備種田，找不到草或水就算了
const STEPS: u32 = 400;
/// 種好之後至少留幾步，回來收成和做麵包用
const LATER: u32 = 150;
/// 有幾顆種子才開始開田，剛好種走道兩邊的 6 株。走道上的 3 株有多的種子再補
const SEEDS: i32 = 6;
/// 身上有幾份食物，就不特地去找種子和開第一塊田
const ENOUGH: i32 = 6;
/// 身上有幾份食物，就連熟的也先不收
const PLENTY: i32 = 16;
/// 種子有剩就在旁邊再開一塊，直到種了這麼多株。一株平均三四十分鐘才熟，一塊田不夠吃
const CROPS: usize = 36;
/// 幾格以內的田才回去收，再遠找路太慢
const FAR: i32 = 48;
/// 幾格內的水邊看得到
const LOOK: i32 = 12;
/// 伺服器不給挖的地方，附近幾格內也不要試，多半是同一塊保護區
const CLOSED: i32 = 16;
/// 一場最多自己挖幾個水坑
const WELLS: u32 = 3;
/// 做一個麵包要幾個小麥
const BREAD: i32 = 3;
/// 乾草塊存到幾塊，大田就先不收，留時間蓋帝國。賣掉一些就會再收
const PILE: i32 = 1024;
/// 小麥剩不到幾個，存再多乾草塊也要收，麵包和動物要吃
const FLOUR: i32 = 64;
/// 種得了的：拿什麼種、長在田裡叫什麼、收到什麼
const KINDS: [(ItemKind, BlockKind, ItemKind); 3] = [(ItemKind::WheatSeeds, BlockKind::Wheat, ItemKind::Wheat), (ItemKind::Carrot, BlockKind::Carrots, ItemKind::Carrot), (ItemKind::Potato, BlockKind::Potatoes, ItemKind::Potato)];
/// 胡蘿蔔和馬鈴薯留幾個當種的，多的才燒來吃和賣
pub const STOCK: i32 = 32;
/// 田裡長的東西
pub fn crop(s: BlockState) -> bool { let b = BlockKind::from(s); KINDS.iter().any(|k| k.1 == b) }
/// 這一格種什麼。九排裡一排胡蘿蔔、一排馬鈴薯，沒有就種小麥
fn sows(p: BlockPos, has: impl Fn(ItemKind) -> bool) -> Option<(ItemKind, BlockKind)> {
    let first = match p.x.rem_euclid(9) { 0 => 1, 1 => 2, _ => 0 };
    [KINDS[first], KINDS[0]].into_iter().find(|k| has(k.0)).map(|k| (k.0, k.1))
}
/// 身上有的話，這一格種什麼
fn seed(bot: &Client, p: BlockPos) -> Option<(ItemKind, BlockKind)> { sows(p, |k| act::count(bot, &k.into()).is_ok_and(|n| n > 0)) }
/// 不用木鋤：真伺服器的外掛拿它來畫領地，點了不會翻土
pub const HOES: [ItemKind; 3] = [ItemKind::StoneHoe, ItemKind::IronHoe, ItemKind::DiamondHoe];
/// 鋤頭還能用 left 次，要再做幾把石鋤。翻一塊大田要 80 次，帶兩塊田的份。
/// 真的發生過：只會從箱子拿，不會做，翻到第二塊就用壞了，後面的都不能種
pub fn hoes(left: u32) -> i32 { (2 * BIG as u32).saturating_sub(left).div_ceil(131) as i32 }

/// 一塊 3×3 的田：站在正中間，九格都點得到，掉的東西也撿得到。九格全部種，腳下的也是（使用者要的）。
/// 中間一排是走道：也種小麥，但是走得過去，不然出不來
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Farm {
    /// 站的地方，腳那格
    pub spot: BlockPos,
    /// 走道是東西向
    pub east: bool,
    pub rows: Rows,
}
/// 哪幾格種小麥
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rows {
    /// 小田，中間一排是走道
    Lane,
    /// 大田，九格都種
    Full,
    /// 大田正中間那塊，只有中間那格是水
    Ring,
}
impl Farm {
    /// 沿著走道 a 格、往旁邊 b 格
    fn at(&self, a: i32, b: i32) -> BlockPos { self.spot + if self.east { BlockPos::new(a, 0, b) } else { BlockPos::new(b, 0, a) } }
    /// 種小麥的格子，不算小田的走道
    pub fn plots(&self) -> Vec<BlockPos> { [(-1, -1), (1, -1), (-1, 1), (1, 1), (0, -1), (0, 1), (-1, 0), (1, 0), (0, 0)].into_iter().map(|(a, b)| self.at(a, b)).filter(|&p| self.grows(p)).collect() }
    /// 全部要種的格子，走道和腳下的排在最後
    pub fn all(&self) -> Vec<BlockPos> { let mut all = self.plots(); if !self.big() { all.extend(self.lane()); } all }
    /// 這一格是不能踩的小麥嗎。走道上的不算
    pub fn grows(&self, p: BlockPos) -> bool {
        let d = p - self.spot;
        d.y == 0 && d.x.abs() <= 1 && d.z.abs() <= 1 && match self.rows { Rows::Lane => (if self.east { d.z } else { d.x }) != 0, Rows::Full => true, Rows::Ring => (d.x, d.z) != (0, 0) }
    }
    /// 是大田的一塊
    pub fn big(&self) -> bool { self.rows != Rows::Lane }
    fn lane(&self) -> [BlockPos; 3] { [-1, 0, 1].map(|a| self.at(a, 0)) }
    /// 在這塊田上，或是田的泥土
    pub fn has(&self, p: BlockPos) -> bool {
        let d = p - self.spot;
        d.x.abs() <= 1 && d.z.abs() <= 1 && (-1..=0).contains(&d.y)
    }
    /// 走道兩頭的外面，被小麥擋住就走不進去
    fn ends(&self) -> [BlockPos; 2] { [self.at(-2, 0), self.at(2, 0)] }
    /// 兩塊田不重疊，也不會擋住對方的走道
    fn fits(&self, o: &Farm) -> bool {
        !self.plots().iter().chain(&self.lane()).any(|&p| o.has(p)) && !self.ends().iter().any(|p| o.plots().contains(p)) && !o.ends().iter().any(|p| self.plots().contains(p))
    }
    fn far(&self, p: BlockPos) -> i32 { (self.spot.x - p.x).abs().max((self.spot.z - p.z).abs()) }
}

/// 後來蓋了房子的地方不算。真的發生過：蓋房子時從檔案拿掉了，種田的又把舊的整份存回來
pub fn load() -> Vec<Farm> { let mut all: Vec<Farm> = std::fs::read_to_string(FILE).unwrap_or_default().lines().filter_map(parse).collect(); crate::build::unbury(&mut all); all }
fn parse(line: &str) -> Option<Farm> {
    let n: Vec<i32> = line.split(' ').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    // 以前的檔案沒有第五個數字，都是小田的種法
    let (x, y, z, east, rows) = match n[..] { [x, y, z, e] => (x, y, z, e, 0), [x, y, z, e, r] => (x, y, z, e, r), _ => return None };
    let rows = match rows { 0 => Rows::Lane, 1 => Rows::Full, 2 => Rows::Ring, _ => return None };
    Some(Farm { spot: BlockPos::new(x, y, z), east: east == 1, rows })
}
fn line(f: &Farm) -> String { format!("{} {} {} {} {}", f.spot.x, f.spot.y, f.spot.z, f.east as i32, f.rows as i32) }
pub fn save(farms: &[Farm]) {
    let text: String = farms.iter().map(|f| line(f) + "\n").collect();
    if let Err(e) = crate::trial::save(FILE, text) { println!("        田的位置存不起來：{e}"); }
}

/// 收成、翻土、種下去，整理完一輪
pub const DONE: &str = "整理田";
/// 種田的下一步
pub enum Next {
    /// 沒有要做的，照 AI 選的玩
    Rest,
    /// 做完一小步了，重新看四周
    Did(&'static str),
    /// 做這個動作
    Act(usize),
}

/// 這一場種田的進度
pub struct Farmer {
    pub farms: Vec<Farm>,
    /// 還可以花幾步
    left: u32,
    /// 試過不行的地方
    bad: Vec<BlockPos>,
    /// 伺服器不給挖的地方
    closed: Vec<BlockPos>,
    /// 連續幾塊地一格都翻不動
    hard: u32,
    quit: bool,
    /// 田旁邊還有地方可以再開
    wide: bool,
    /// 自己的領地。有的話新的田只開在裡面
    land: Option<Land>,
    /// 這場挖了幾個水坑
    wells: u32,
}
impl Farmer {
    pub fn new() -> Self { Farmer { farms: load(), left: STEPS, bad: vec![], closed: vec![], hard: 0, quit: false, wide: true, land: build::land(), wells: 0 } }

    /// 新的田開在哪裡
    fn site(&self, bot: &Client, fence: &Fence, me: BlockPos) -> azalea::Result<Option<Farm>> {
        let world = bot.world()?;
        let world = world.read();
        let at = |p| world.get_block_state(p);
        Ok(match &self.land { Some(l) => inside(at, fence, l, &self.bad, &self.closed), None => site(at, fence, me, &self.bad, &self.closed) })
    }

    fn near(&self, me: BlockPos) -> impl Iterator<Item = Farm> { self.farms.iter().copied().filter(move |f| f.far(me) <= FAR && !self.bad.contains(&f.spot)) }

    /// 全部的田一共種了幾株。還沒載入的不算
    fn crops(&self, bot: &Client) -> azalea::Result<usize> {
        let mut n = 0;
        for &f in &self.farms { n += ages(bot, f)?.len(); }
        Ok(n)
    }

    /// 熟了幾株、一共種了幾株。看得到的才算
    pub fn tally(&self, bot: &Client) -> azalea::Result<(u32, u32)> {
        let mut all = vec![];
        for &f in &self.farms { all.extend(ages(bot, f)?); }
        Ok((all.iter().filter(|&&a| a == 7).count() as u32, all.len() as u32))
    }

    /// 附近有種好的田，正在長。這時不用跑去找動物，走太遠小麥就不長了
    pub fn growing(&self, bot: &Client, me: BlockPos) -> azalea::Result<bool> {
        for f in self.near(me) { if ages(bot, f)?.len() >= BREAD as usize { return Ok(true); } }
        Ok(false)
    }

    /// 沒有怪物、不在水裡的時候才呼叫
    pub async fn next(&mut self, bot: &Client, fence: &Fence, w: &World, me: BlockPos, can: u32) -> Try<Next> {
        let (food, seeds) = (act::count(bot, &act::food())?, act::count(bot, &ItemKind::WheatSeeds.into())?);
        let roam = || task::next(w, &Near::of(w, task::COW), can, task::COW).map_or(Next::Rest, |n| Next::Act(n.0));
        // 有小麥就做麵包。在自己的領地裡和籬笆旁邊不亂放工作台，回家再做
        if self.left > 0 && act::count(bot, &ItemKind::Wheat.into())? >= BREAD && !self.land.as_ref().is_some_and(|l| l.close(me)) { return self.make(bot, w, me, can, ItemKind::Bread, false, 0).await; }
        if food >= PLENTY || self.quit { return Ok(Next::Rest); }
        // 在地底就不為了種田爬上來，路上常常有怪物。真的發生過，爬到一半被打死
        if w.mouth.is_some() { return Ok(Next::Rest); }
        // 熟的夠做麵包就回去收；還有空位又有種子就補種
        let mut grows = false;
        // 大田整片一起看，一趟收完種完。以前當成八塊小田，收一塊就走出來一次，一直繞圈
        for water in build::fields() {
            if self.left == 0 || self.bad.contains(&water) || (water.x - me.x).abs().max((water.z - me.z).abs()) > FAR { continue; }
            let todo = chores(bot, water, seeds > 0 && self.hoe(bot))?;
            if todo.ripe < BREAD as usize && todo.gaps == 0 { grows |= todo.grown >= BREAD as usize; continue; }
            self.left -= 1;
            act::halt(bot, me).await?;
            println!("        大田有 {} 株熟了，{} 格空著", todo.ripe, todo.gaps);
            let did = sow(bot, water, 180).await;
            self.farms = load();
            if let Err(e) = did { if safe(bot).is_ok() { self.bad.push(water); } return Err(e); }
            return Ok(Next::Did(DONE));
        }
        let mut near: Vec<Farm> = self.near(me).filter(|f| !f.big()).collect();
        near.sort_by_key(|f| f.far(me));
        for f in near {
            let ages = ages(bot, f)?;
            let ripe = ages.iter().filter(|&&a| a == 7).count() as i32;
            let gaps = f.far(me) <= 16 && seeds > 0 && self.hoe(bot) && empty(bot, f)? > 0;
            if (ripe >= BREAD || gaps) && self.left > 0 {
                self.left -= 1;
                return self.visit(bot, fence, me, f).await;
            }
            grows |= ages.len() >= BREAD as usize;
        }
        // 種子有剩，就去最近的那塊田旁邊再開一塊。有領地的話，回到領地附近才開。
        // 真的發生過：只算離自己近的田，走遠一點就以為不夠，走回來又夠了，在家旁邊來回走了 1 分半
        let home = self.land.as_ref().is_none_or(|l| l.far(me) <= FAR);
        let here = self.land.as_ref().is_none_or(|l| l.far(me) <= LOOK);
        if grows && here && self.wide && self.left > 0 && seeds >= SEEDS && self.hoe(bot) && self.crops(bot)? < CROPS && let Some(f) = self.near(me).min_by_key(|f| f.far(me)) {
            self.left -= 1;
            if self.land.is_none() && f.far(me) > 4 {
                act::halt(bot, me).await?;
                if let Err(e) = go::hop(bot, fence, f.spot, 3).await { self.left = self.left.saturating_sub(20); return Err(format!("走不到田：{e}").into()); }
                return Ok(Next::Did("走去田裡"));
            }
            match self.site(bot, fence, me)? { Some(f) => return self.visit(bot, fence, me, f).await, None => {
                if let Some(n) = self.water(bot, fence, me).await? { return Ok(n); }
                println!("        田旁邊沒有地方可以再開了");
                self.wide = false;
            } }
        }
        if food >= ENOUGH { return Ok(Next::Rest); }
        // 步數用完就不特地去找了，但種子和鋤頭都有的話，路過水邊還是順手種
        let ready = seeds >= SEEDS && self.hoe(bot);
        if grows || self.left == 0 && !ready { return Ok(Next::Rest); }
        let spare = self.left > 0;
        self.left = self.left.saturating_sub(1);
        if seeds < SEEDS {
            let Some(grass) = grass(bot, fence, me, &self.bad, &self.closed)? else { return Ok(roam()) };
            if let Err(e) = pick(bot, fence, grass).await {
                // 同一叢不要一直試。被怪物打斷的不算
                match e.to_string().as_str() { act::DISTURBED => {} act::DENIED => self.closed.push(grass), _ => self.bad.push(grass) }
                return Err(e);
            }
            return Ok(Next::Did("採種子"));
        }
        if !self.hoe(bot) {
            // 石鋤要 2 個鵝卵石和 2 根木棒
            if w.inv[COBBLE] < 2 { return Ok(task::next(w, &Near::of(w, 1), can, 1).map_or(Next::Rest, |n| Next::Act(n.0))); }
            return self.make(bot, w, me, can, ItemKind::StoneHoe, w.inv[STICK] < 2, 0).await;
        }
        if !home { return Ok(Next::Rest); }
        match self.site(bot, fence, me)? {
            Some(f) => self.visit(bot, fence, me, f).await,
            None if self.land.is_some() => {
                if let Some(n) = self.water(bot, fence, me).await? { return Ok(n); }
                println!("        領地裡沒有地方可以種田，這場不種了"); self.quit = true;
                Ok(Next::Rest)
            }
            None if spare => Ok(roam()),
            None => Ok(Next::Rest),
        }
    }

    /// 領地裡沒有水邊的地了，就用水桶引水：先去打水，再挑一塊平地挖一格倒進去。沒有水桶或沒有地方就是 None
    async fn water(&mut self, bot: &Client, fence: &Fence, me: BlockPos) -> Try<Option<Next>> {
        let Some(land) = self.land.as_ref().filter(|_| self.wells < WELLS && self.left > 0) else { return Ok(None) };
        let full = act::count(bot, &ItemKind::WaterBucket.into())? > 0;
        if !full && act::count(bot, &ItemKind::Bucket.into())? == 0 { return Ok(None); }
        let (stand, spot) = {
            let world = bot.world()?;
            let world = world.read();
            let at = |p| world.get_block_state(p);
            let Some(well) = well(at, fence, land, &self.bad) else { return Ok(None) };
            if full { (beside(at, well), well) } else {
                let Some(&dip) = dip(at, land, &self.bad).first() else { return Ok(None) };
                dip
            }
        };
        act::halt(bot, me).await?;
        if me != stand {
            if let Err(e) = go::hop(bot, fence, stand, 3).await { self.bad.push(spot); return Err(format!("走不到要用水桶的地方：{e}").into()); }
            return Ok(Some(Next::Did(if full { "走去倒水" } else { "走去打水" })));
        }
        safe(bot)?;
        let did = if full { pour(bot, spot).await } else { scoop(bot, spot).await };
        println!("        {} {} {} {}：{}", if full { "倒水在" } else { "打水在" }, spot.x, spot.y, spot.z, did.as_ref().map_or_else(|e| e.to_string(), |_| "成功".into()));
        if full { self.wells += 1; }
        if let Err(e) = did { self.bad.push(spot); return Err(e); }
        Ok(Some(Next::Did(if full { "倒水" } else { "打水" })))
    }

    fn hoe(&self, bot: &Client) -> bool { act::count(bot, &HOES.to_vec().into()).is_ok_and(|n| n > 0) }

    /// 做麵包或鋤頭，要先有工作台
    async fn make(&mut self, bot: &Client, w: &World, me: BlockPos, can: u32, what: ItemKind, stick: bool, wood: u32) -> Try<Next> {
        self.left = self.left.saturating_sub(1);
        if !stick && w.inv[PLANK] >= wood && w.near(Block::Table) && act::cannot(bot, w)? >> 8 & 1 == 0 {
            if let Err(e) = act::forge(bot, w, me, what).await { self.left = self.left.saturating_sub(20); return Err(e); }
            println!("        做好 {}", what.to_str());
            return Ok(Next::Did(if what == ItemKind::Bread { "做麵包" } else { "做鋤頭" }));
        }
        Ok(task::bench(w, &Near::new(w), can, stick, wood).map_or(Next::Rest, Next::Act))
    }

    /// 走去那塊田，一次走幾格，路上還能看怪物。到了就整理一遍
    async fn visit(&mut self, bot: &Client, fence: &Fence, me: BlockPos, f: Farm) -> Try<Next> {
        act::halt(bot, me).await?;
        if me != f.spot {
            if let Err(e) = go::hop(bot, fence, f.spot, 3).await { self.bad.push(f.spot); return Err(format!("走不到田：{e}").into()); }
            return Ok(Next::Did("走去田裡"));
        }
        let did = tokio::time::timeout(std::time::Duration::from_secs(60), tidy(bot, f)).await.unwrap_or_else(|_| Err("60 秒內沒做完".into()));
        bot.set_crouching(false); // 翻到一半被打斷的話，不能一直蹲著
        if bot.is_mining() { bot.ecs.write().write_message(azalea::mining::StopMiningBlockEvent { entity: bot.entity }); }
        let grown = ages(bot, f)?.len();
        println!("        田在 {} {} {}，現在有 {grown} 株", f.spot.x, f.spot.y, f.spot.z);
        // 就算沒種成也記住翻過的土是自己的，才不會當成別人家。一格都沒翻成的不算
        let tilled = grown > 0 || empty(bot, f)? > 0;
        self.hard = if tilled { 0 } else { self.hard + 1 };
        if !self.farms.contains(&f) && tilled { self.farms.push(f); save(&self.farms); }
        // 旁邊還有要整理的田就直接過去，不用先走出來再走進去
        let mut more = false;
        for o in self.near(me).filter(|o| *o != f && !o.big() && o.far(f.spot) <= 8).collect::<Vec<_>>() { more |= ages(bot, o)?.iter().filter(|&&a| a == 7).count() >= BREAD as usize; }
        // 走出去，才不會把工作台放在田裡。兩頭都走不出去也沒關係，走道本來就走得過去
        if !more { for (a, y) in [(2, 0), (-2, 0), (2, 1), (-2, 1), (2, -1), (-2, -1)] {
            if go::hop(bot, fence, f.at(a, 0).up(y), 3).await.is_ok() { break; }
        } }
        if grown >= BREAD as usize || matches!(did, Ok(1..)) { self.left = self.left.max(LATER); }
        if self.hard >= 2 && safe(bot).is_ok() {
            println!("        連續兩塊地都翻不動，這場不種田了");
            self.left = 0;
            self.quit = true;
        }
        match did {
            Ok(_) => {}
            Err(e) if safe(bot).is_err() => return Err(e), // 等怪物走了再來
            Err(e) => { self.bad.push(f.spot); self.left = self.left.saturating_sub(50); return Err(e); }
        }
        if grown < BREAD as usize { self.bad.push(f.spot); }
        Ok(Next::Did(DONE))
    }
}

/// 田裡每一株長到幾了，0 到 7。還沒載入的不算
fn ages(bot: &Client, f: Farm) -> azalea::Result<Vec<u8>> {
    let world = bot.world()?;
    let world = world.read();
    Ok(f.all().into_iter().filter_map(|p| world.get_block_state(p).and_then(age)).collect())
}
fn age(s: BlockState) -> Option<u8> {
    if !crop(s) { return None; }
    s.to_trait().property_map().get("age")?.parse().ok()
}
/// 翻好了但沒種東西的有幾格
fn empty(bot: &Client, f: Farm) -> azalea::Result<usize> {
    let mut n = 0;
    for p in f.all() { n += (is(bot, p.down(1), BlockKind::Farmland)? && act::block(bot, p)?.is_air()) as usize; }
    Ok(n)
}
fn is(bot: &Client, p: BlockPos, k: BlockKind) -> azalea::Result<bool> { Ok(BlockKind::from(act::block(bot, p)?) == k) }

/// 怪物靠近就先停手
fn safe(bot: &Client) -> Try {
    if see::look(bot, &Fence::default())?.foes.is_empty() { Ok(()) } else { Err("有怪物，先不種田".into()) }
}

/// 整理一塊小田：先站在中間做，被長高的小麥擋住、種不到的角落再走過去種，最後回到中間
pub async fn tidy(bot: &Client, f: Farm) -> Try<u32> {
    let all = f.all();
    let mut got = tend(bot, &all, &all).await?;
    for &p in &all {
        if !due(bot, p)? || seed(bot, p).is_none() { continue; }
        for q in [BlockPos::new(p.x, f.spot.y, f.spot.z), p] { safe(bot)?; act::walk(bot, q).await?; }
        got += tend(bot, &all, &all).await?;
        for q in [BlockPos::new(p.x, f.spot.y, f.spot.z), f.spot] { act::walk(bot, q).await?; }
    }
    Ok(got)
}
/// 站著不動：收成熟的、翻土、種下去。cells 是要翻土的，plots 是要種的。看不到的先跳過。回傳收了幾株
async fn tend(bot: &Client, cells: &[BlockPos], plots: &[BlockPos]) -> Try<u32> {
    let (mut got, mut miss) = (0, 0);
    for &p in plots {
        let s = act::block(bot, p)?;
        if age(s) != Some(7) || act::aim(bot, p, false)?.is_none() { continue; }
        safe(bot)?;
        let what = KINDS.iter().find(|k| k.1 == BlockKind::from(s)).map_or(ItemKind::Wheat, |k| k.2);
        let had = act::count(bot, &what.into())?;
        act::break_block(bot, p).await?;
        for _ in 0..30 {
            if act::count(bot, &what.into())? > had || bot.position()?.distance_to(p.center()) > 2.4 { break; }
            bot.wait_ticks(1).await;
        }
        got += 1;
    }
    for &p in cells {
        let (soil, here) = (act::block(bot, p.down(1))?, act::block(bot, p)?);
        if !tillable(soil) || !bare(here) { continue; }
        safe(bot)?;
        if !here.is_air() { act::break_block(bot, p).await?; }
        if act::aim(bot, p.down(1), true)?.is_none() { continue; }
        if act::count(bot, &HOES.to_vec().into())? == 0 { return Err("鋤頭用壞了，下次再翻".into()); }
        bot.hold(HolderSet::from(HOES.to_vec()))?;
        // 真伺服器上站著點鋤頭會被攔掉，蹲著才翻得動
        bot.set_crouching(true);
        bot.wait_ticks(3).await;
        let did = press(bot, p.down(1), p.down(1), BlockKind::Farmland).await;
        bot.set_crouching(false);
        if let Err(e) = did {
            return Err(format!("{e}：{} {} {} 是 {}，上面是 {}，手上 {}", p.x, p.y - 1, p.z, BlockKind::from(soil).to_str(), BlockKind::from(act::block(bot, p)?).to_str(), bot.get_held_item()?.kind().to_str()).into());
        }
    }
    for &p in plots {
        if !is(bot, p.down(1), BlockKind::Farmland)? || !act::block(bot, p)?.is_air() || act::aim(bot, p.down(1), true)?.is_none() { continue; }
        let Some((what, grown)) = seed(bot, p) else { continue };
        safe(bot)?;
        bot.hold(what)?;
        // 一格種不下去就跳過，連續三格才停。真的發生過：一格沒種成，整片都不種了
        match press(bot, p.down(1), p, grown).await { Ok(()) => miss = 0, Err(e) if miss >= 2 => return Err(e), Err(_) => miss += 1 }
    }
    Ok(got)
}
/// 看得到的話，at 那格水要看哪一點
fn glint(bot: &Client, at: BlockPos) -> azalea::Result<azalea::Vec3> {
    let eye = bot.eye_position()?;
    let world = bot.world()?;
    let world = world.read();
    Ok(build::dips(|p| world.get_block_state(p), eye, at).unwrap_or(at.center()))
}
/// 用空桶子撈 at 的水
async fn scoop(bot: &Client, at: BlockPos) -> Try {
    bot.hold(ItemKind::Bucket)?;
    act::face(bot, glint(bot, at)?).await?;
    act::use_held(bot)?;
    for _ in 0..30 {
        bot.wait_ticks(1).await;
        if act::count(bot, &ItemKind::WaterBucket.into())? > 0 { return Ok(()); }
    }
    Err("沒撈到水".into())
}
/// 大田總共種幾株：9×9 只有正中間那格是水
pub const BIG: i32 = 80;
/// 大田分成九塊 3×3 記著
pub fn big(water: BlockPos) -> Vec<Farm> {
    (-1..=1).flat_map(|z| (-1..=1).map(move |x| (x, z))).map(|(x, z)| Farm { spot: water.up(1) + BlockPos::new(x * 3, 0, z * 3), east: true, rows: if (x, z) == (0, 0) { Rows::Ring } else { Rows::Full } }).collect()
}
/// 整理大田時站的四個地方，照這個順序走一圈。站在一個地方，那一角的都點得到
const STANDS: [(i32, i32); 4] = [(-2, -2), (2, -2), (2, 2), (-2, 2)];
/// 在大田上從 a 走到 b 經過哪幾格，不踩中間那格水。座標從水算起，木框也走得
fn stroll(a: (i32, i32), b: (i32, i32)) -> Vec<(i32, i32)> {
    let mut from = std::collections::HashMap::from([(a, a)]);
    let mut todo = std::collections::VecDeque::from([a]);
    while let Some(c) = todo.pop_front() {
        if c == b { break; }
        for (x, z) in DIRS { let to = (c.0 + x, c.1 + z); if to != (0, 0) && to.0.abs() <= 5 && to.1.abs() <= 5 && !from.contains_key(&to) { from.insert(to, c); todo.push_back(to); } }
    }
    let (mut way, mut c) = (vec![], b);
    while c != a { way.push(c); let Some(&p) = from.get(&c) else { return vec![] }; c = p; }
    way.reverse();
    way
}
/// 在大田裡走到 to，座標從水算起。被擋住就從現在的位置重新走，最多三次。
/// 真的發生過：有一格走不動就整塊不種了，一塊田回家兩次才種了 24 株
async fn cross(bot: &Client, water: BlockPos, to: (i32, i32)) -> Try {
    let mut why = Ok(());
    for _ in 0..3 {
        let d = see::block_at(bot.position()?) - water;
        why = async { for (x, z) in stroll((d.x, d.z), to) { safe(bot)?; act::walk(bot, water.up(1) + BlockPos::new(x, 0, z)).await?; } Ok(()) }.await;
        let Err(e) = &why else { return Ok(()) };
        safe(bot)?;
        let (at, body) = (bot.position()?, bot.physics()?);
        println!("        大田裡走到 {} {} 時{e}，人在 {:.2} {:.2} {:.2}，踩在地上 {}，再試一次", to.0, to.1, at.x, at.y, at.z, body.on_ground());
        bot.wait_ticks(20).await;
    }
    why
}
/// 大田裡哪幾格還沒鋪好土。正中間是水，不算。
/// 真的發生過：連中間那格水也要是土，倒了水以後就每次都直接結束，一直沒有種滿
fn unpaved(at: impl Fn(BlockPos) -> Option<BlockState>, water: BlockPos) -> Vec<BlockPos> {
    big(water).iter().flat_map(|f| f.plots()).map(|p| p.down(1)).filter(|&p| !at(p).is_some_and(|s| tillable(s) || BlockKind::from(s) == BlockKind::Farmland)).collect()
}
/// 乾草塊存夠了，小麥也還夠吃
fn piled(hay: i32, wheat: i32) -> bool { hay >= PILE && wheat >= FLOUR }
/// 大田還有什麼要做：熟了幾株、幾格空著可以翻土或種、一共幾株
struct Chores { ripe: usize, gaps: usize, grown: usize }
fn chores(bot: &Client, water: BlockPos, can: bool) -> azalea::Result<Chores> {
    let world = bot.world()?;
    let world = world.read();
    let at = |p| world.get_block_state(p);
    let mut c = Chores { ripe: 0, gaps: 0, grown: 0 };
    // 木框裡還有沒鋪好的，或還沒倒水，就先不算空格，免得一直白跑
    let ready = at(water).is_some_and(wet);
    for p in big(water).iter().flat_map(|f| f.plots()) {
        if let Some(a) = at(p).and_then(age) { c.grown += 1; c.ripe += (a == 7) as usize; continue; }
        c.gaps += (can && ready && at(p).is_some_and(bare) && at(p.down(1)).is_some_and(|s| tillable(s) || BlockKind::from(s) == BlockKind::Farmland)) as usize;
    }
    Ok(c)
}
/// 哪一塊田先做：空很多格的先種，其他照原來的順序。
/// 真的發生過：每趟都從第一塊開始收，時間用完就回家，最後一塊一直只有 24 株
fn turns(gaps: &[usize]) -> Vec<usize> {
    let mut all: Vec<usize> = (0..gaps.len()).collect();
    all.sort_by_key(|&i| std::cmp::Reverse(if gaps[i] >= 20 { gaps[i] } else { 0 }));
    all
}
/// 大田的木框和土鋪好了，就倒水、翻土、種下去；熟了就收。以前開的小田被大田蓋掉的就不再記。最多做 secs 秒
pub async fn plough(bot: &Client, secs: u64) -> Try {
    let begin = std::time::Instant::now();
    let have = |k: ItemKind| act::count(bot, &k.into()).map(|n| n + crate::boxes::holds(&crate::boxes::name(k)));
    let (hay, seeds) = (have(ItemKind::HayBlock)?, act::count(bot, &ItemKind::WheatSeeds.into())?);
    let full = piled(hay, have(ItemKind::Wheat)?);
    let fields = build::fields();
    let gaps = fields.iter().map(|&w| chores(bot, w, seeds > 0).map(|c| c.gaps)).collect::<azalea::Result<Vec<_>>>()?;
    for water in turns(&gaps).into_iter().map(|i| fields[i]) {
        let left = secs.saturating_sub(begin.elapsed().as_secs());
        if left == 0 { return Ok(()); }
        // 真的發生過：商店整天不收乾草塊，她還是一直收，三分之一的時間都在田裡，一千多塊堆著。種滿了就先放著
        if full && let Ok(c) = chores(bot, water, seeds > 0) && c.grown > 0 && c.gaps == 0 {
            if c.ripe > 0 { println!("        大田 {} {} 熟了 {} 株，乾草塊已經存了 {hay} 塊，先不收", water.x, water.z, c.ripe); }
            continue;
        }
        if let Err(e) = sow(bot, water, left).await { println!("        大田 {} {}：{e}", water.x, water.z); }
    }
    // 被怪物打斷的，怪物走了就回去撿完
    if safe(bot).is_ok() && let Err(e) = gather(bot).await { println!("        沒撿完：{e}"); }
    // 噴水池蓋好了就倒水
    if let Some(at) = build::fountain(bot)? {
        let fence = Fence { farms: load(), lit: crate::light::load(), ..Default::default() };
        fill(bot, &fence).await?;
        reach(bot, &fence, at.west(1)).await?;
        safe(bot)?;
        pour(bot, at.up(1)).await?;
        println!("        噴水池有水了");
    }
    // 倒掉的那桶是著火時救命用的，再去裝滿
    if !build::fields().is_empty() && act::count(bot, &ItemKind::WaterBucket.into())? == 0 {
        let fence = Fence { farms: load(), lit: crate::light::load(), ..Default::default() };
        if let Err(e) = fill(bot, &fence).await { println!("        水桶沒裝滿：{e}"); }
    }
    Ok(())
}
/// 木框四邊的中間，座標從水算起
const EDGES: [(i32, i32); 4] = [(-5, 0), (5, 0), (0, -5), (0, 5)];
/// 走進大田，回傳從哪一邊進來的，出去也走那一邊。人在田外面的時候，田裡整片都不能走，所以先走到木框邊。
/// 真的發生過：直接走到中間那格旁邊，永遠找不到路，三塊田一直沒有水
async fn board(bot: &Client, fence: &Fence, water: BlockPos) -> Try<(i32, i32)> {
    let d = see::block_at(bot.position()?) - water;
    if d.x.abs() <= 5 && d.z.abs() <= 5 { return Ok(EDGES[0]); }
    let all = EDGES.map(|c| water.up(1) + BlockPos::new(c.0, 0, c.1));
    let to = go::nearest(bot, fence, &all)?.unwrap_or(all[0]);
    reach(bot, fence, to).await?;
    Ok(EDGES[all.iter().position(|&p| p == to).unwrap_or(0)])
}
async fn sow(bot: &Client, water: BlockPos, secs: u64) -> Try {
    let all = big(water);
    let odd = { let world = bot.world()?; let world = world.read(); unpaved(|p| world.get_block_state(p), water) };
    if !odd.is_empty() { println!("        大田 {} {} 還有 {} 格不是土，先不種（{} {} {}）", water.x, water.z, odd.len(), odd[0].x, odd[0].y, odd[0].z); return Ok(()); }
    let mut farms = load();
    let over = |f: &Farm| f.far(water) <= 6 && !all.contains(f);
    if farms.iter().any(over) || all.iter().any(|f| !farms.contains(f)) {
        farms.retain(|f| !over(f));
        for &f in &all { if !farms.contains(&f) { farms.push(f); } }
        save(&farms);
    }
    let fence = Fence { farms, lit: crate::light::load(), ..Default::default() };
    let begin = std::time::Instant::now();
    let spot = |c: (i32, i32)| water.up(1) + BlockPos::new(c.0, 0, c.1);
    let here = |bot: &Client| -> azalea::Result<(i32, i32)> { let d = see::block_at(bot.position()?) - water; Ok((d.x, d.z)) };
    let mut edge = None;
    if !wet(act::block(bot, water)?) {
        // 四邊和底下都是實心的，水才不會流掉
        for (x, y, z) in [(1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, -1, 0)] { if see::solid(act::block(bot, water + BlockPos::new(x, y, z))?).is_none() { return Err("放水的地方旁邊還有洞，先不倒水".into()); } }
        fill(bot, &fence).await?;
        edge = Some(board(bot, &fence, water).await?);
        cross(bot, water, (-1, 0)).await?;
        act::halt(bot, spot((-1, 0))).await?;
        safe(bot)?;
        pour(bot, water.up(1)).await?;
        println!("        大田倒好水了");
    }
    let can = act::count(bot, &ItemKind::WheatSeeds.into())? > 0;
    let todo = chores(bot, water, can)?;
    if todo.gaps == 0 && todo.ripe < BREAD as usize { return Ok(()); }
    if act::count(bot, &HOES.to_vec().into())? == 0 { return Err("沒有鋤頭，大田先不整理".into()); }
    let edge = match edge { Some(e) => e, None => board(bot, &fence, water).await? };
    let cells: Vec<BlockPos> = big(water).iter().flat_map(|f| f.plots()).collect();
    let mut got = 0;
    // 從最近的那一角開始繞一圈，沒事做的角落不去
    let me = here(bot)?;
    let first = (0..4).min_by_key(|&i| (STANDS[i].0 - me.0).abs() + (STANDS[i].1 - me.1).abs()).unwrap_or(0);
    let did = async {
        for i in 0..4 {
            if begin.elapsed().as_secs() >= secs { println!("        時間到，大田剩下的下次再弄"); break; }
            let c = STANDS[(first + i) % 4];
            // 留在田裡不會壞，割下來撿不起來，五分鐘就不見了
            if !act::takes(bot, ItemKind::Wheat)? { println!("        背包滿了，大田剩下的下次再收"); return Ok(()); }
            crate::mood::topic("收成大田", 0);
            // 這一角負責的格子，中間那排兩邊都算
            let mine: Vec<BlockPos> = cells.iter().copied().filter(|p| { let d = *p - water; d.x * c.0.signum() >= 0 && d.z * c.1.signum() >= 0 }).collect();
            if !mine.iter().any(|&p| due(bot, p).unwrap_or(false)) { continue; }
            cross(bot, water, c).await?;
            spill(water);
            let cut = tend(bot, &mine, &mine).await?;
            got += cut;
            if cut > 0 { glean(bot, water).await?; }
        }
        // 被旁邊長高的擋住、剛剛看不到的，走過去站在上面種
        let mut tried = HashSet::new();
        while begin.elapsed().as_secs() < secs {
            let me = see::block_at(bot.position()?);
            let Some(p) = cells.iter().copied().filter(|p| !tried.contains(p) && due(bot, *p).unwrap_or(false)).min_by_key(|p| (p.x - me.x).abs() + (p.z - me.z).abs()) else { break };
            tried.insert(p);
            if seed(bot, p).is_none() { continue; }
            cross(bot, water, (p.x - water.x, p.z - water.z)).await?;
            let near: Vec<BlockPos> = cells.iter().copied().filter(|q| (q.x - p.x).abs() <= 1 && (q.z - p.z).abs() <= 1).collect();
            spill(water);
            got += tend(bot, &near, &near).await?;
        }
        // 出去以前再看一次，走路踢到別的角落的也撿
        if got > 0 { glean(bot, water).await?; }
        Try::Ok(())
    }.await;
    bot.set_crouching(false);
    // 不是怪物打斷的，就先撿完再回報。真的發生過：有一格種不下去，整塊田割下來的都沒撿
    if did.is_err() && safe(bot).is_ok() && let Err(e) = glean(bot, water).await { println!("        沒撿完：{e}"); }
    did?;
    // 走出去，才不會站在田裡
    for s in stroll(here(bot)?, edge) { if act::walk(bot, spot(s)).await.is_err() { break; } }
    let left = chores(bot, water, can)?;
    println!("        大田收了 {got} 株，現在有 {} 株，{} 格空著", left.grown, left.gaps);
    Ok(())
}
/// 收大田以前，背包至少要空幾格：小麥、種子、胡蘿蔔、馬鈴薯各一格，再多兩格
pub const HARVEST: usize = 6;
/// 割了還沒撿完的田：哪一塊、最後一次割是什麼時候、回去過幾次
static SPILT: Mutex<Vec<(BlockPos, Instant, u32)>> = Mutex::new(vec![]);
/// 還值得回去撿嗎：掉在地上的五分鐘就不見了，走過去也要時間；太遠或去過三次的算了
fn worth(secs: u64, tries: u32, far: i32) -> bool { secs < 240 && tries < 3 && far <= 96 }
/// 開始割這塊田，在撿完以前都記著
fn spill(water: BlockPos) {
    let mut all = SPILT.lock().unwrap();
    match all.iter_mut().find(|s| s.0 == water) { Some(s) => s.1 = Instant::now(), None => all.push((water, Instant::now(), 0)) }
}
/// 割了還沒撿完、還值得回去的田
pub fn spilt(bot: &Client) -> azalea::Result<Option<BlockPos>> {
    let me = see::block_at(bot.position()?);
    let mut all = SPILT.lock().unwrap();
    all.retain(|s| worth(s.1.elapsed().as_secs(), s.2, 0));
    Ok(all.iter().filter(|s| worth(s.1.elapsed().as_secs(), s.2, (s.0.x - me.x).abs().max((s.0.z - me.z).abs()))).min_by_key(|s| s.0.distance_squared_to(me)).map(|s| s.0))
}
/// 身上有幾個收成和種子
fn crops(bot: &Client) -> azalea::Result<i32> { act::count(bot, &KINDS.iter().flat_map(|k| [k.0, k.2]).collect::<HashSet<_>>().into_iter().collect::<Vec<_>>().into()) }
/// 回到割了一半的田，把掉在地上的撿完。真的發生過：怪物一來就停手，打完也沒回去，一塊田掉了 10 堆
pub async fn gather(bot: &Client) -> Try {
    let Some(water) = spilt(bot)? else { return Ok(()) };
    if let Some(s) = SPILT.lock().unwrap().iter_mut().find(|s| s.0 == water) { s.2 += 1; }
    println!("        回大田 {} {}，把沒撿完的撿起來", water.x, water.z);
    let fence = Fence { farms: load(), lit: crate::light::load(), ..Default::default() };
    let had = crops(bot)?;
    let edge = board(bot, &fence, water).await?;
    glean(bot, water).await?;
    println!("        撿回 {} 個", crops(bot)? - had);
    let d = see::block_at(bot.position()?) - water;
    for s in stroll((d.x, d.z), edge) { if act::walk(bot, water.up(1) + BlockPos::new(s.0, 0, s.1)).await.is_err() { break; } }
    Ok(())
}
/// 接下來去哪一格撿：最近的先，去過還撿不起來的不再去，中間那格水不去
fn dropped(me: (i32, i32), all: &[(i32, i32)], tried: &HashSet<(i32, i32)>) -> Option<(i32, i32)> {
    all.iter().copied().filter(|c| *c != (0, 0) && !tried.contains(c)).min_by_key(|c| ((c.0 - me.0).abs() + (c.1 - me.1).abs(), *c))
}
/// 把掉在大田和木框上的收成和種子撿起來，近的先。
/// 真的發生過：種子疊滿了撿不起來，她在兩堆種子中間來回走到 40 步用完，旁邊的小麥都沒撿
async fn glean(bot: &Client, water: BlockPos) -> Try {
    let mut tried = HashSet::new();
    for _ in 0..160 {
        // 放不下的不用去撿。要在看四周的東西之前先數
        let mut want = vec![];
        for k in KINDS.iter().flat_map(|k| [k.0, k.2]) { if !want.contains(&k) && act::takes(bot, k)? { want.push(k); } }
        let d = see::block_at(bot.position()?) - water;
        let me = (d.x, d.z);
        let all: Vec<(i32, i32)> = see::near::<With<Item>>(bot)?.into_iter().filter(|e| e.get_component::<ItemItem>().is_some_and(|i| want.contains(&i.0.kind())))
            .filter_map(|e| e.position().ok()).map(|p| BlockPos::from(p) - water).filter(|d| d.x.abs() <= 5 && d.z.abs() <= 5 && (0..=1).contains(&d.y)).map(|d| (d.x, d.z)).collect();
        let Some(to) = dropped(me, &all, &tried) else { break };
        safe(bot)?;
        // 剛掉下來的要等半秒才撿得起來。等了還在，就是撿不到，不再來
        if to == me {
            tried.insert(me);
            bot.wait_ticks(12).await;
            continue;
        }
        // 一次走一格，路上會順便撿到別的，重新看比較快
        let Some(&(x, z)) = stroll(me, to).first() else { tried.insert(to); continue };
        if act::walk(bot, water.up(1) + BlockPos::new(x, 0, z)).await.is_err() { safe(bot)?; tried.insert(to); }
    }
    SPILT.lock().unwrap().retain(|s| s.0 != water);
    Ok(())
}
/// 這格熟了、可以翻土，或可以種
fn due(bot: &Client, p: BlockPos) -> azalea::Result<bool> {
    let (soil, s) = (act::block(bot, p.down(1))?, act::block(bot, p)?);
    Ok(age(s) == Some(7) || bare(s) && (tillable(soil) || BlockKind::from(soil) == BlockKind::Farmland))
}
/// 走到 to，一次幾步，看到怪物就停
async fn reach(bot: &Client, fence: &Fence, to: BlockPos) -> Try {
    for _ in 0..40 {
        // 停不穩也算到了，只要還在那一格
        if see::block_at(bot.position()?) == to && (act::halt(bot, to).await.is_ok() || see::block_at(bot.position()?) == to) { return Ok(()); }
        safe(bot)?;
        crate::ranch::toward(bot, fence, to, 8, 0).await?;
    }
    Err("走不到田裡".into())
}
/// 這場去過但是走不到或撈不到的水，下次換一格
static DRY: std::sync::Mutex<Vec<BlockPos>> = std::sync::Mutex::new(vec![]);
/// 走到水邊，回傳要撈哪一格
async fn shore(bot: &Client, fence: &Fence) -> Try<BlockPos> {
    let land = build::land().ok_or("沒有領地")?;
    let dry = DRY.lock().unwrap().clone();
    let all = { let world = bot.world()?; let world = world.read(); dip(|p| world.get_block_state(p), &land, &dry) };
    if all.is_empty() { return Err("看不到湖或河".into()); }
    // 走過去最近的那個。真的發生過：離家最近的河隔著東城牆，走不到，換的下一個還是在牆外面
    let near = crate::go::nearest(bot, fence, &all.iter().map(|a| a.0).collect::<Vec<_>>())?.ok_or("沒有一處水邊走得到")?;
    let (stand, spot) = *all.iter().find(|a| a.0 == near).unwrap();
    let went = async {
        for _ in 0..60 {
            if see::block_at(bot.position()?) == stand { return act::halt(bot, stand).await; }
            safe(bot)?;
            crate::ranch::toward(bot, fence, stand, 6, 0).await?;
        }
        Err("走不到水邊".into())
    }.await;
    // 有怪物的話是等一下再來，不是這格水不行
    if went.is_err() && safe(bot).is_ok() { DRY.lock().unwrap().push(spot); }
    went.map(|_| spot)
}
/// 去領地裡或旁邊的湖和河把水桶裝滿
pub async fn fill(bot: &Client, fence: &Fence) -> Try {
    if act::count(bot, &ItemKind::WaterBucket.into())? > 0 { return Ok(()); }
    if act::count(bot, &ItemKind::Bucket.into())? == 0 { return Err("沒有水桶".into()); }
    let spot = shore(bot, fence).await?;
    let did = scoop(bot, spot).await;
    if did.is_err() { DRY.lock().unwrap().push(spot); }
    did
}
/// 去水邊把 n 個玻璃瓶裝滿水
pub async fn bottle(bot: &Client, fence: &Fence, n: usize) -> Try {
    let spot = shore(bot, fence).await?;
    for _ in 0..n {
        let had = act::count(bot, &ItemKind::GlassBottle.into())?;
        bot.hold(ItemKind::GlassBottle)?;
        act::face(bot, glint(bot, spot)?).await?;
        act::use_held(bot)?;
        for _ in 0..20 { bot.wait_ticks(1).await; if act::count(bot, &ItemKind::GlassBottle.into())? < had { break; } }
        if act::count(bot, &ItemKind::GlassBottle.into())? == had { return Err("瓶子裝不到水".into()); }
    }
    Ok(())
}
/// 把 at 腳下那格挖掉，倒水進去，水就跟地面一樣高
pub async fn pour(bot: &Client, at: BlockPos) -> Try {
    if !act::block(bot, at)?.is_air() { act::break_block(bot, at).await?; }
    if !act::block(bot, at.down(1))?.is_air() { act::break_block(bot, at.down(1)).await?; }
    bot.hold(ItemKind::WaterBucket)?;
    act::face(bot, act::aim(bot, at.down(2), true)?.ok_or("看不到坑底")?).await?;
    act::use_held(bot)?;
    for _ in 0..30 {
        bot.wait_ticks(1).await;
        if wet(act::block(bot, at.down(1))?) { return Ok(()); }
    }
    Err("水沒倒進去".into())
}
/// 對著 on 的頂面按右鍵，等 at 變成 want
async fn press(bot: &Client, on: BlockPos, at: BlockPos, want: BlockKind) -> Try {
    act::face(bot, act::aim(bot, on, true)?.ok_or("看不到那塊地")?).await?;
    bot.block_interact(on);
    for _ in 0..30 {
        bot.wait_ticks(1).await;
        if is(bot, at, want)? { return Ok(()); }
    }
    Err(format!("伺服器沒讓它變成 {want:?}").into())
}

/// 鋤頭翻得動的土
fn tillable(s: BlockState) -> bool { matches!(s.into(), BlockKind::GrassBlock | BlockKind::Dirt) }
/// 空的，或只有雜草
fn bare(s: BlockState) -> bool { s.is_air() || act::replaceable(s) && see::solid(s).is_none() && FluidState::from(s).kind == FluidKind::Empty }
fn wet(s: BlockState) -> bool { FluidState::from(s).kind == FluidKind::Water }

/// 站得上去、頭上也沒東西的土地。p 是腳那格
fn ground(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos) -> bool { at(p.down(1)).is_some_and(tillable) && at(p).is_some_and(bare) && at(p.up(1)).is_some_and(bare) }
/// 露天的
fn sunny(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos) -> bool { (2..=12).all(|n| at(p.up(n)).is_some_and(|s| see::solid(s).is_none())) }
/// 從哪一邊靠近那格
fn beside(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos) -> BlockPos { DIRS.map(|(a, b)| p + BlockPos::new(a, 0, b)).into_iter().find(|&q| ground(&at, q)).unwrap_or(p.north(1)) }

/// 在哪裡挖水坑最好：四周 4 格內能種的平地最多。四邊和底下都要是實心的，水才不會流掉
fn well(at: impl Fn(BlockPos) -> Option<BlockState>, fence: &Fence, land: &Land, bad: &[BlockPos]) -> Option<BlockPos> {
    let ok = |p: BlockPos| land.free(p) && ground(&at, p) && !fence.farms.iter().any(|f| f.has(p));
    let c = land.spots(1);
    let flat: HashSet<BlockPos> = c.iter().flat_map(|&p| (-3..=3).map(move |y| p.up(y))).filter(|&p| ok(p)).collect();
    let near = |p: BlockPos| (-4..=4).flat_map(move |a| (-4..=4).map(move |b| p + BlockPos::new(a, 0, b)));
    let mut all: Vec<_> = flat.iter().copied().filter(|p| !bad.contains(p) && DIRS.iter().all(|&(a, b)| flat.contains(&(*p + BlockPos::new(a, 0, b)))) && at(p.down(2)).is_some_and(|s| s.is_collision_shape_full()))
        .map(|p| (near(p).filter(|q| flat.contains(q) && sunny(&at, *q)).count() as i32, -land.far(p), p)).filter(|w| w.0 >= 24).collect();
    all.sort_by_key(|&(n, d, p)| (-n, -d, p.x, p.z));
    all.into_iter().map(|w| w.2).find(|&p| !see::close(p, &near_built(&at, p, land, fence)))
}
/// 那格附近別人蓋的東西
fn near_built(at: impl Fn(BlockPos) -> Option<BlockState>, p: BlockPos, land: &Land, fence: &Fence) -> Vec<BlockPos> {
    let mut built = see::theirs(see::buildings(at, p, 0, &fence.farms), fence);
    built.retain(|p| !land.mine.contains(p));
    built
}
/// 可以去哪些地方打水：站的地方，和要撈的那格水。一段岸只挑一個，離領地中間近的先。
/// 地面旁邊沒有湖的話，領地和外面 6 格內高一點、低一點的水也算，站在旁邊看得到就好。
/// 真的發生過：領地整平以後湖都鋪掉了，外面的河比地面低一格，水桶空了一百多趟都說看不到湖
fn dip(at: impl Fn(BlockPos) -> Option<BlockState>, land: &Land, bad: &[BlockPos]) -> Vec<(BlockPos, BlockPos)> {
    let at = &at;
    let source = |q: BlockPos| at(q).is_some_and(|s| BlockKind::from(s) == BlockKind::Water && s.to_trait().property_map().get("level").is_some_and(|l| *l == "0")) && at(q.up(1)).is_some_and(|s| s.is_air());
    // 自己挖的水坑只有一格，撈了就沒了。旁邊至少還有兩格水的才撈
    let lake = |q: BlockPos| source(q) && DIRS.iter().filter(|&&(a, b)| source(q + BlockPos::new(a, 0, b))).count() >= 2;
    let mut found: Vec<(BlockPos, BlockPos)> = vec![];
    let new = |found: &[(BlockPos, BlockPos)], q: BlockPos| found.iter().all(|f| (f.1.x - q.x).abs().max((f.1.z - q.z).abs()) > 6);
    let mut lakes: Vec<(BlockPos, BlockPos)> = land.spots(1).into_iter().flat_map(|p| (-3..=3).map(move |y| p.up(y))).filter(|&p| ground(&at, p))
        .flat_map(|p| DIRS.map(|(a, b)| (p, p + BlockPos::new(a, -1, b)))).filter(|&(_, q)| !bad.contains(&q) && lake(q)).collect();
    lakes.sort_by_key(|&(p, q)| (land.far(p), p.x, p.z, q.x, q.z));
    for (p, q) in lakes { if new(&found, q) { found.push((p, q)); } }
    let Some(base) = land.spots(LOOK).first().map(|p| p.y) else { return found };
    let mut all: Vec<BlockPos> = land.around(6).into_iter().filter_map(|(x, z)| (base - 3..=base + 1).rev().map(|y| BlockPos::new(x, y, z)).find(|&q| lake(q))).filter(|q| bad.iter().all(|b| (b.x - q.x).abs().max((b.z - q.z).abs()) > 6)).collect();
    all.sort_by_key(|q| (land.far(*q), q.x, q.z));
    let open = |p: BlockPos| at(p).is_some_and(|s| see::solid(s).is_none() && FluidState::from(s).kind == FluidKind::Empty);
    for q in all {
        if !new(&found, q) { continue; }
        let mut by: Vec<BlockPos> = (-3..=3).flat_map(|x| (-3..=3).flat_map(move |z| (0..=2).map(move |y| q + BlockPos::new(x, y, z)))).filter(|&p| open(p) && open(p.up(1)) && at(p.down(1)).is_some_and(|s| s.is_collision_shape_full())).collect();
        by.sort_by_key(|p| (!land.holds(*p), p.distance_squared_to(q), p.x, p.z));
        found.extend(by.into_iter().find(|p| build::dips(at, p.center_bottom().up(1.62), q).is_some()).map(|p| (p, q)));
    }
    found
}

/// 領地裡最適合開田的地方，離中間近的先
fn inside(at: impl Fn(BlockPos) -> Option<BlockState>, fence: &Fence, land: &Land, bad: &[BlockPos], closed: &[BlockPos]) -> Option<Farm> {
    land.spots(LOOK * 2).into_iter().filter_map(|s| best(&at, fence, s, bad, closed, Some(land))).max_by_key(|&((n, joined, _), f)| (n, joined, -land.far(f.spot))).map(|b| b.1)
}
fn site(at: impl Fn(BlockPos) -> Option<BlockState>, fence: &Fence, me: BlockPos, bad: &[BlockPos], closed: &[BlockPos]) -> Option<Farm> { best(at, fence, me, bad, closed, None).map(|b| b.1) }

/// 附近最適合開田的地方：露天的草地或泥土，4 格內有水，離別人蓋的東西夠遠
fn best(at: impl Fn(BlockPos) -> Option<BlockState>, fence: &Fence, me: BlockPos, bad: &[BlockPos], closed: &[BlockPos], land: Option<&Land>) -> Option<((i32, bool, i32), Farm)> {
    let mut built = see::theirs(see::buildings(&at, me, LOOK + 1, &fence.farms), fence);
    if let Some(l) = land { built.retain(|p| !l.mine.contains(p)); }
    let good = |p: BlockPos| at(p.down(1)).is_some_and(tillable) && at(p).is_some_and(bare) && at(p.up(1)).is_some_and(bare);
    // 水要跟泥土一樣高，或高一格
    let mut damp = HashSet::new();
    let r = LOOK + 5;
    for x in -r..=r { for z in -r..=r { for y in -4..=3 {
        let p = me + BlockPos::new(x, y, z);
        if !at(p).is_some_and(wet) { continue; }
        for a in -4..=4 { for b in -4..=4 { for up in 0..=1 { damp.insert(p + BlockPos::new(a, up, b)); } } }
    } } }
    if damp.is_empty() { return None; }
    let damp = |p: BlockPos| damp.contains(&p);
    let mut best = None;
    for x in -LOOK..=LOOK { for z in -LOOK..=LOOK { for y in -3..=3 { for east in [true, false] {
        let f = Farm { spot: me + BlockPos::new(x, y, z), east, rows: Rows::Lane };
        let sky = (2..=12).all(|n| at(f.spot.up(n)).is_some_and(|s| see::solid(s).is_none()));
        if !sky || bad.contains(&f.spot) || shut(f.spot, closed) || !f.lane().into_iter().all(good) { continue; }
        let cells = f.plots();
        if land.is_some_and(|l| !cells.iter().chain(&f.lane()).all(|&p| l.free(p))) { continue; }
        if cells.iter().chain(&f.lane()).any(|&p| fence.out(p) || see::close(p, &built) || fence.farms.iter().any(|o| o.has(p))) || fence.farms.iter().any(|o| !f.fits(o)) { continue; }
        let n = cells.iter().filter(|&&p| good(p) && damp(p)).count() as i32;
        // 每一株都要有水，不然翻好的土會變回去
        if n < 4 || cells.iter().any(|&p| good(p) && !damp(p)) { continue; }
        // 接著以前的田開，才不用跑來跑去
        let joined = cells.iter().chain(&f.lane()).any(|&p| [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(a, b)| fence.farms.iter().any(|o| o.has(p + BlockPos::new(a, 0, b)))));
        let score = (n, joined, -(x.abs() + z.abs()));
        if best.is_none_or(|(s, _)| score > s) { best = Some((score, f)); }
    } } } }
    best
}

/// 在伺服器不給挖的地方附近
fn shut(p: BlockPos, closed: &[BlockPos]) -> bool { closed.iter().any(|c| (c.x - p.x).abs().max((c.z - p.z).abs()) <= CLOSED) }

/// 點得到的雜草，近的先
fn grass(bot: &Client, fence: &Fence, me: BlockPos, bad: &[BlockPos], closed: &[BlockPos]) -> azalea::Result<Option<BlockPos>> {
    use BlockKind::*;
    let mut all: Vec<BlockPos> = {
        let world = bot.world()?;
        let world = world.read();
        let at = |p| world.get_block_state(p);
        let built = see::theirs(see::buildings(at, me, RADIUS, &fence.farms), fence);
        (-RADIUS..=RADIUS).flat_map(|x| (-2..=2).flat_map(move |y| (-RADIUS..=RADIUS).map(move |z| me + BlockPos::new(x, y, z))))
            .filter(|&p| at(p).is_some_and(|s| matches!(s.into(), ShortGrass | TallGrass | Fern | LargeFern)) && !bad.contains(&p) && !shut(p, closed) && !fence.out(p) && !see::close(p, &built)).collect()
    };
    all.sort_by_key(|&p| { let d = p - me; d.x * d.x + d.y * d.y + d.z * d.z });
    for p in all { if act::aim(bot, p, false)?.is_some() { return Ok(Some(p)); } }
    Ok(None)
}
/// 打掉一株草，有掉種子就撿起來
async fn pick(bot: &Client, fence: &Fence, grass: BlockPos) -> Try {
    let seeds = ItemKind::WheatSeeds;
    act::halt(bot, see::block_at(bot.position()?)).await?;
    let had = act::count(bot, &seeds.into())?;
    act::break_block(bot, grass).await?;
    for _ in 0..60 {
        let me = bot.position()?;
        let dropped = see::near::<With<Item>>(bot)?.into_iter().any(|e| e.get_component::<ItemItem>().is_some_and(|i| i.0.kind() == seeds) && e.position().is_ok_and(|p| p.distance_to(me) < 6.));
        if !dropped || act::count(bot, &seeds.into())? > had { break; }
        act::fetch(bot, fence, |k| k == seeds)?;
        bot.wait_ticks(1).await;
    }
    bot.walk(azalea::WalkDirection::None);
    bot.set_jumping(false);
    act::halt(bot, see::block_at(bot.position()?)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::act::{sight, tests::flat};
    use azalea::Vec3;
    use azalea::registry::holder::{default::{VANILLA_REGISTRY_CONTENTS, VANILLA_TAGS}, recipe::RecipeData};
    use std::collections::HashMap;

    /// 腳站的那格是 0 0 0 的平坦草地，再擺上這些方塊
    fn world(put: &[(i32, i32, i32, BlockKind)]) -> impl Fn(BlockPos) -> Option<BlockState> + use<> {
        let put: HashMap<_, _> = put.iter().map(|&(x, y, z, k)| (BlockPos::new(x, y, z), k)).collect();
        move |p| Some(put.get(&p).copied().unwrap_or(match p.y { 0.. => BlockKind::Air, -1 => BlockKind::GrassBlock, _ => BlockKind::Dirt }).into())
    }
    const ME: BlockPos = BlockPos { x: 0, y: 0, z: 0 };

    /// 乾草塊存夠了就先不收，小麥快吃完了還是要收
    #[test]
    fn rests_the_big_fields_when_hay_piles_up() {
        assert_eq!((piled(PILE, FLOUR), piled(PILE - 1, 256), piled(1190, FLOUR - 1)), (true, false, false));
    }
    /// 四周的小麥不管多高，站在中間每一株都收得到；空的站在中間或走到那格上面，都種得到
    #[test]
    fn reaches_every_plot_from_the_middle() {
        let eye = Vec3::new(8.5, 71.5575, 8.5); // 農地矮一點
        let states: Vec<BlockState> = (0..=BlockState::MAX_ID).filter_map(|i| BlockState::try_from(i).ok()).filter(|&s| age(s).is_some()).collect();
        // 小麥、胡蘿蔔、馬鈴薯都是 8 個階段
        assert_eq!(states.iter().filter(|&&s| age(s) == Some(7)).count(), KINDS.len());
        assert_eq!(states.len(), 8 * KINDS.len());
        for east in [true, false] {
            let f = Farm { spot: BlockPos::new(8, 70, 8), east, rows: Rows::Lane };
            for &tall in &states { for target in f.all() {
                let world = flat(&[]);
                for p in f.plots().into_iter().chain(f.lane()) { world.1.set_block_state(p.down(1), BlockKind::Farmland.into()); }
                for p in f.all() { world.1.set_block_state(p, tall); }
                assert!(sight(&world.1, eye, 4.5, target, false).is_some(), "收不到 {target:?}，{tall:?}");
                world.1.set_block_state(target, BlockState::AIR);
                let over = target.center_bottom().up(1.5575);
                assert!([eye, over].iter().any(|&e| sight(&world.1, e, 4.5, target.down(1), true).is_some()), "種不到 {target:?}，旁邊是 {tall:?}");
            } }
        }
    }

    /// 大田裡胡蘿蔔和馬鈴薯各一排，其他都是小麥；沒有的那排就種小麥，什麼都沒有就不種
    #[test]
    fn plants_a_row_of_each() {
        for water in [BlockPos::new(0, 64, 0), BlockPos::new(-731, 64, 1202)] {
            let cells: Vec<BlockPos> = big(water).iter().flat_map(|f| f.plots()).collect();
            let count = |has: fn(ItemKind) -> bool, b: BlockKind| cells.iter().filter(|&&p| sows(p, has).is_some_and(|k| k.1 == b)).count() as i32;
            let all = [BlockKind::Carrots, BlockKind::Potatoes].map(|b| count(|_| true, b));
            assert!(all.iter().all(|&n| n == 9 || n == 8), "{all:?}");
            assert_eq!(count(|_| true, BlockKind::Wheat) + all[0] + all[1], BIG);
            assert_eq!(count(|k| k == ItemKind::WheatSeeds, BlockKind::Wheat), BIG);
            assert_eq!(count(|k| k == ItemKind::Potato, BlockKind::Potatoes), all[1], "只有馬鈴薯就只種那一排");
            assert!(STOCK >= 9, "留的要夠再種一排");
        }
        assert_eq!(sows(ME, |_| false), None);
        assert!(crop(BlockKind::Carrots.into()) && !crop(BlockKind::Beetroots.into()));
    }
    /// 有水才開田；別人家 5 格內、樹下、沒有水的地方都不行
    #[test]
    fn picks_a_wet_open_place() {
        let fence = Fence::default();
        let lake: Vec<_> = (3..=9).flat_map(|x| (-9..=9).map(move |z| (x, -1, z, BlockKind::Water))).collect();
        let f = site(world(&lake), &fence, ME, &[], &[]).expect("湖邊可以種");
        assert!(f.plots().iter().chain(&f.lane()).all(|p| p.x < 3));
        assert!(site(world(&[]), &fence, ME, &[], &[]).is_none(), "沒有水");
        assert_ne!(site(world(&lake), &fence, ME, &[f.spot], &[]).unwrap().spot, f.spot, "試過不行就換地方");
        assert!(site(world(&lake), &fence, ME, &[], &[ME]).is_none(), "伺服器不給挖的地方附近");
        let mut house = lake.clone();
        house.push((0, 0, 0, BlockKind::OakPlanks));
        if let Some(f) = site(world(&house), &fence, ME, &[], &[]) { assert!(f.plots().iter().chain(&f.lane()).all(|p| p.x.abs().max(p.z.abs()) > 5), "離房子太近：{f:?}"); }
        // 水在 11 格外也看得到
        let pond = [(11, -1, 0, BlockKind::Water)];
        assert!(site(world(&pond), &fence, ME, &[], &[]).is_some());
        let mut roof = lake.clone();
        for x in -20..=20 { for z in -20..=20 { roof.push((x, 4, z, BlockKind::OakLeaves)); } }
        assert!(site(world(&roof), &fence, ME, &[], &[]).is_none(), "樹下");
        // 不跟以前的田重疊
        let old = Fence { farms: vec![f], ..Default::default() };
        if let Some(g) = site(world(&lake), &old, ME, &[], &[]) { assert!(!g.plots().iter().chain(&g.lane()).any(|&p| f.has(p))); }
    }

    /// 領地裡沒有水邊的地，就挖一格倒水，四周至少能開四塊田。打水去湖邊，不撈自己的水坑
    #[test]
    fn digs_its_own_well() {
        let land = Land::plain([-12, -8, -12, 12, 8, 12]);
        let mut put: Vec<_> = (10..=14).flat_map(|x| (8..=14).map(move |z| (x, -1, z, BlockKind::Water))).collect();
        let mut fence = Fence::default();
        while let Some(f) = inside(world(&put), &fence, &land, &[], &[]) {
            assert!(f.plots().iter().chain(&f.lane()).all(|&p| land.free(p)), "開到領地外面 {f:?}");
            for p in f.plots() { put.push((p.x, -1, p.z, BlockKind::Farmland)); put.push((p.x, 0, p.z, BlockKind::Wheat)); }
            for p in f.lane() { put.push((p.x, -1, p.z, BlockKind::Farmland)); }
            fence.farms.push(f);
        }
        let had = fence.farms.len();
        let w = well(world(&put), &fence, &land, &[]).expect("平地可以挖水坑");
        for (a, b) in DIRS { assert!(world(&put)(w + BlockPos::new(a, -1, b)).is_some_and(tillable), "水會流掉"); }
        assert_ne!(well(world(&put), &fence, &land, &[w]), Some(w), "試過不行就換地方");
        assert_ne!(beside(world(&put), w), w);
        put.push((w.x, -1, w.z, BlockKind::Water));
        while let Some(f) = inside(world(&put), &fence, &land, &[], &[]) {
            for p in f.plots() { put.push((p.x, -1, p.z, BlockKind::Farmland)); put.push((p.x, 0, p.z, BlockKind::Wheat)); }
            for p in f.lane() { put.push((p.x, -1, p.z, BlockKind::Farmland)); }
            fence.farms.push(f);
        }
        assert!(fence.farms.len() >= had + 4, "只多開了 {} 塊", fence.farms.len() - had);
        let (stand, q) = dip(world(&put), &land, &[])[0];
        assert!(q.x >= 10 && q.z >= 8 && stand.down(1).y == q.y, "撈到 {q:?}");
        assert!(dip(world(&[(0, -1, 0, BlockKind::Water)]), &land, &[]).is_empty(), "一格的水坑不能撈");
    }
    /// 領地整平以後，外面的河比地面低一格，也撈得到；四面都是牆的水池看不到就不去
    #[test]
    fn dips_into_the_river_outside() {
        let land = Land::plain([-6, -9, -6, 6, 7, 6]);
        let river: Vec<_> = (7..=9).flat_map(|x| (-9..=9).flat_map(move |z| [(x, -1, z, BlockKind::Air), (x, -2, z, BlockKind::Water)])).collect();
        let all = dip(world(&river), &land, &[]);
        let (stand, q) = all[0];
        assert!(all.len() >= 2, "一段岸挑一個，不能只有一個可以選：{all:?}");
        assert!(q.y == -2 && land.holds(stand) && stand.y == 0, "站 {stand:?} 撈 {q:?}");
        let next = dip(world(&river), &land, &[q])[0].1;
        assert!((next.z - q.z).abs() > 6, "撈不到的換遠一點，不要在旁邊一格一格試：{q:?} {next:?}");
        let roofed: Vec<_> = river.iter().copied().chain((7..=9).flat_map(|x| (-9..=9).map(move |z| (x, 0, z, BlockKind::Stone)))).chain((-9..=9).map(|z| (7, -1, z, BlockKind::Stone))).collect();
        assert!(dip(world(&roofed), &land, &[]).is_empty(), "蓋住的看不到");
    }
    /// 現在的領地去哪裡打水：NOW=網頁 /blocks 存下來的檔 cargo test recorded_land
    #[test]
    fn recorded_land_has_water() {
        let Some((_near, chunks, by)) = build::recorded() else { return };
        let all = dip(|p| chunks.get_block_state(p), &Land::moved(by).unwrap(), &[]);
        println!("打水：{:?}", all.iter().map(|&(p, q)| (p + by, q + by)).collect::<Vec<_>>());
        assert!(!all.is_empty());
        // 從家門口和東城牆裡面走過去，要多少步、找多久
        for from in [BlockPos::new(-294, 64, -38), BlockPos::new(-256, 64, -5), BlockPos::new(-266, 64, -40)] {
            let begin = std::time::Instant::now();
            let path = go::tour(|p| chunks.get_block_state(p), &Fence::default(), &[], from - by, from - by, |p| all.iter().any(|a| a.0 == p));
            println!("從 {from:?}：{:?} 步，到 {:?}，找了 {:?}", path.as_ref().map(Vec::len), path.as_ref().and_then(|p| p.last()).map(|m| m.to + by), begin.elapsed());
        }
        // 西邊三塊大田：從外面直接走到中間沒有路，走到木框邊才有
        for w in [-62, -48, -34].map(|z| BlockPos::new(-326, 63, z) - by) {
            let (fence, from) = (Fence { farms: big(w), ..Default::default() }, BlockPos::new(-316, 64, -55) - by);
            let walk = |all: &[(i32, i32)]| go::tour(|p| chunks.get_block_state(p), &fence, &[], from, from, |p| all.iter().any(|c| w.up(1) + BlockPos::new(c.0, 0, c.1) == p)).map(|p| p.len());
            println!("大田 {:?}：走到中間 {:?} 步，走到木框 {:?} 步", w + by, walk(&[(-1, 0)]), walk(&EDGES));
        }
    }
    /// 種子夠多就一塊接一塊開，每一塊都走得進去，也都澆得到水
    #[test]
    fn grows_a_bigger_field() {
        let lake: Vec<_> = (3..=9).flat_map(|x| (-9..=9).map(move |z| (x, -1, z, BlockKind::Water))).collect();
        let (mut put, mut fence) = (lake, Fence::default());
        for n in 0..CROPS / 6 {
            let f = site(world(&put), &fence, ME, &[], &[]).unwrap_or_else(|| panic!("第 {n} 塊沒地方開"));
            assert!(n == 0 || fence.farms.iter().any(|o| o.far(f.spot) <= 4), "第 {n} 塊離太遠");
            for p in f.plots() { put.push((p.x, -1, p.z, BlockKind::Farmland)); put.push((p.x, 0, p.z, BlockKind::Wheat)); }
            for p in f.lane() { put.push((p.x, -1, p.z, BlockKind::Farmland)); }
            fence.farms.push(f);
        }
        let all: Vec<_> = fence.farms.iter().flat_map(|f| f.plots()).collect();
        assert_eq!(all.iter().map(|p| (p.x, p.z)).collect::<HashSet<_>>().len(), CROPS);
        // 從外面走得到每一塊的正中間，不踩小麥也不下水
        let (mut been, mut todo) = (HashSet::from([(-15i32, 0i32)]), vec![(-15i32, 0i32)]);
        while let Some((x, z)) = todo.pop() {
            for (a, b) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (x, z) = (x + a, z + b);
                if x.abs() < 20 && z.abs() < 20 && !all.contains(&BlockPos::new(x, 0, z)) && !((3..=9).contains(&x) && z.abs() <= 9) && been.insert((x, z)) { todo.push((x, z)); }
            }
        }
        for f in &fence.farms { assert!(been.contains(&(f.spot.x, f.spot.z)), "走不進 {f:?}"); }
    }

    /// 自己的田不算別人家，別人的田算
    #[test]
    fn knows_its_own_field() {
        let f = Farm { spot: BlockPos::new(2, 0, 0), east: true, rows: Rows::Lane };
        let mut put = vec![];
        for p in f.plots() { put.push((p.x, -1, p.z, BlockKind::Farmland)); put.push((p.x, 0, p.z, BlockKind::Wheat)); }
        assert!(see::buildings(world(&put), ME, RADIUS, &[f]).is_empty());
        assert_eq!(see::buildings(world(&put), ME, RADIUS, &[]).len(), 12);
    }

    #[test]
    fn remembers_where_it_is() {
        for f in [Farm { spot: BlockPos::new(-283, 64, 7), east: true, rows: Rows::Lane }, Farm { spot: BlockPos::new(1, -5, -9), east: false, rows: Rows::Lane }].into_iter().chain(big(ME)) { assert_eq!(parse(&line(&f)), Some(f)); }
        assert_eq!(parse("-283 64 7 1"), Some(Farm { spot: BlockPos::new(-283, 64, 7), east: true, rows: Rows::Lane }), "以前的檔案");
        for bad in ["", "1 2 3", "1 2 x 1", "1 2 3 1 9"] { assert_eq!(parse(bad), None); }
    }

    /// 麵包要 3 個小麥，石鋤要 2 個鵝卵石和 2 根木棒
    #[test]
    fn recipes_match_the_game() {
        for (what, item, want) in [(ItemKind::Bread, ItemKind::Wheat, BREAD), (ItemKind::StoneHoe, ItemKind::Cobblestone, 2), (ItemKind::StoneHoe, ItemKind::Stick, 2)] {
            let n = match VANILLA_REGISTRY_CONTENTS.recipe.get(what.into()) {
                Some(RecipeData::CraftingShaped { pattern, .. }) => pattern.pattern.iter().flat_map(|r| r.chars()).filter(|c| pattern.key.iter().any(|(k, i)| k.to_string() == c.to_string() && i.allowed.contains(item, &VANILLA_TAGS))).count(),
                Some(RecipeData::CraftingShapeless { ingredients, .. }) => ingredients.iter().filter(|i| i.allowed.contains(item, &VANILLA_TAGS)).count(),
                _ => panic!("{what:?}"),
            };
            assert_eq!(n as i32, want, "{what:?} 的 {item:?}");
        }
    }

    /// 大田連腳下的也種：80 株都有人種，四個地方走一圈，不管旁邊的長多高，熟的都收得到、空的都種得到
    #[test]
    fn one_lap_does_the_whole_big_field() {
        let water = BlockPos::new(8, 69, 8);
        let cells: Vec<BlockPos> = big(water).iter().flat_map(|f| f.plots()).collect();
        assert_eq!((cells.len(), cells.iter().collect::<HashSet<_>>().len()), (BIG as usize, BIG as usize));
        assert!(cells.contains(&(water.up(1) + BlockPos::new(-2, 0, -2))), "站的地方也要種");
        let states: Vec<BlockState> = (0..8).map(|a| (0..=BlockState::MAX_ID).filter_map(|i| BlockState::try_from(i).ok()).find(|&s| age(s) == Some(a)).unwrap()).collect();
        let mut rng = mc_self_learn::rng::Rng::new(7);
        let (mut missed, mut visits) = (0, 0);
        for _ in 0..40 {
            let world = flat(&[]);
            for &p in &cells { world.1.set_block_state(p.down(1), BlockKind::Farmland.into()); world.1.set_block_state(p, if rng.below(6) == 0 { BlockState::AIR } else { states[rng.below(8)] }); }
            world.1.set_block_state(water, BlockKind::Water.into());
            let pass = |eye: Vec3, near: &dyn Fn(BlockPos) -> bool| {
                for &p in cells.iter().filter(|p| near(**p)) { if world.1.get_block_state(p).and_then(age) == Some(7) && sight(&world.1, eye, 4.5, p, false).is_some() { world.1.set_block_state(p, BlockState::AIR); } }
                for &p in cells.iter().filter(|p| near(**p)) { if world.1.get_block_state(p).is_some_and(|s| s.is_air()) && sight(&world.1, eye, 4.5, p.down(1), true).is_some() { world.1.set_block_state(p, states[0]); } }
            };
            let left = || cells.iter().copied().filter(|&p| world.1.get_block_state(p).is_some_and(|s| s.is_air() || age(s) == Some(7))).collect::<Vec<_>>();
            for (x, z) in STANDS { pass(Vec3::new(8.5 + x as f64, 69.9375 + 1.62, 8.5 + z as f64), &|_| true); }
            missed += left().len();
            // 剩下的走過去，站在那格上面一定種得到
            while let Some(&p) = left().first() {
                pass(p.center_bottom().up(1.5575), &|q| (q.x - p.x).abs() <= 1 && (q.z - p.z).abs() <= 1);
                visits += 1;
                assert!(!left().contains(&p), "站在上面也做不到 {p:?}");
            }
        }
        println!("40 片田，四個角落走完平均還剩 {:.1} 格，要再走 {:.1} 個地方", missed as f64 / 40., visits as f64 / 40.);
        assert!(visits < 40 * 8, "比以前一塊一塊走還多");
    }
    /// 倒了水以後也要認得是鋪好的田；少一格土就先不種
    #[test]
    fn a_watered_big_field_is_ready() {
        let water = BlockPos::new(0, -1, 0);
        assert!(unpaved(world(&[(0, -1, 0, BlockKind::Water)]), water).is_empty());
        assert_eq!(unpaved(world(&[(0, -1, 0, BlockKind::Water), (3, -1, 2, BlockKind::Stone)]), water), [BlockPos::new(3, -1, 2)]);
    }
    /// 小田九格都種，走道上的走得過去
    #[test]
    fn plants_under_its_own_feet() {
        for east in [true, false] {
            let f = Farm { spot: ME, east, rows: Rows::Lane };
            assert_eq!(f.all().into_iter().collect::<HashSet<_>>().len(), 9);
            assert!(f.all().contains(&ME) && !f.lane().iter().any(|&p| f.grows(p)));
        }
        for f in big(ME.down(1)) { assert_eq!(f.all(), f.plots()); }
    }
    /// 剛割的才回去撿，快不見的、太遠的、去過三次的都算了
    #[test]
    fn goes_back_only_while_it_lasts() {
        assert!(worth(0, 0, 0) && worth(239, 2, 96));
        assert!(!worth(240, 0, 0) && !worth(0, 3, 0) && !worth(0, 0, 97));
    }
    /// 在田裡走不會踩到水，也不會走出木框
    #[test]
    fn picks_up_every_drop_once() {
        // 兩堆撿不起來的種子在旁邊，遠一點還有小麥：不會一直來回走，小麥都去過
        let all = [(1, 1), (1, 2), (4, 4), (-5, 3), (0, 0)];
        let (mut me, mut tried, mut steps) = ((1, 1), HashSet::new(), 0);
        while let Some(to) = dropped(me, &all, &tried) {
            steps += 1;
            assert!(steps < 60, "一直走不完");
            if to == me { tried.insert(me); continue; }
            me = stroll(me, to)[0];
        }
        assert_eq!(tried, HashSet::from([(1, 1), (1, 2), (4, 4), (-5, 3)]), "每一堆都去過，水不去");
        assert_eq!(dropped((0, 1), &[], &HashSet::new()), None);
        assert!(HARVEST >= KINDS.len() + 1);
    }
    #[test]
    fn strolls_around_the_water() {
        assert_eq!([0, 29, 100, 160, 500].map(hoes), [2, 1, 1, 0, 0]);
        assert_eq!((turns(&[0, 0, 5, 3, 56]), turns(&[0, 30, 80]), turns(&[])), (vec![4, 0, 1, 2, 3], vec![2, 1, 0], vec![]));
        // 人在田外面，田裡整片都不能走：直接走到中間沒有路，走到木框邊才有，再從裡面走過去
        let water = BlockPos::new(0, 63, 0);
        let fence = Fence { farms: big(water), ..Default::default() };
        let flat = |p: BlockPos| Some(if p.y < 64 { BlockKind::GrassBlock } else { BlockKind::Air }.into());
        let to = |c: (i32, i32)| go::route(flat, &fence, &[], BlockPos::new(20, 64, 3), water.up(1) + BlockPos::new(c.0, 0, c.1), 0);
        assert!(to((-1, 0)).is_none());
        for c in EDGES { assert!(to(c).is_some(), "{c:?}"); let way = stroll(c, (-1, 0)); assert!(way.last() == Some(&(-1, 0)) && !way.contains(&(0, 0)), "{c:?} {way:?}"); }
        for a in STANDS.into_iter().chain([(-5, 0), (3, 0)]) { for b in STANDS.into_iter().chain([(-5, 0)]) {
            let way = stroll(a, b);
            assert!(a == b || way.last() == Some(&b));
            assert!(std::iter::once(&a).chain(&way).zip(&way).all(|(p, q)| (p.0 - q.0).abs() + (p.1 - q.1).abs() == 1 && *q != (0, 0)));
        } }
    }
    /// 站在大田裡的時候，大田不算擋路，不然被怪物打斷就走不出來
    #[test]
    fn never_trapped_in_its_own_wheat() {
        let fence = Fence { farms: big(ME.down(1)), ..Default::default() };
        let (inside, outside, crop) = (BlockPos::new(2, 0, 2), BlockPos::new(9, 0, 0), BlockPos::new(3, 0, 2));
        assert!(fence.crop(crop, outside) && !fence.crop(crop, inside));
    }
}
