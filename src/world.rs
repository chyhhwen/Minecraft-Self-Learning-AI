//! 迷你世界：48×48 格、有高度的方塊世界，合成配方和礦的深度照 Java 版。
//! `World` 是 AI 知道的事，`bot/` 也用它；`Sim` 是訓練時真正的世界。
//! 刻意簡化：沒有洞穴、岩漿、怪物和日夜，工具不會壞，挖一下就掉，燒製不用等。
use crate::task::Near;
use crate::rng::Rng;
use std::collections::HashMap;

pub const SIZE: usize = 48;
pub const RADIUS: i32 = 4;
const VIEW: i32 = 2 * RADIUS + 1;
pub const MAX_STEPS: u32 = 1500;
/// 一個世界最多幾隻牛。也可能一隻都沒有，AI 要學會找不到就先做別的
const COWS: usize = 14;

/// 一個方塊，或是 AI 眼中的一根柱子。
/// 當方塊用：Wall 站得上去但不要挖（人蓋的、不認得的），Water 是碰到會出事的；沒有 Grass 和 Path。
/// 當柱子用：Grass 和 Path（石頭地）走得過去，Dirt 是擋路但可以挖開的土，Water 是過不去；沒有 Wall。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Block { Grass, Tree, Water, Stone, Coal, Iron, Diamond, Table, Furnace, Path, Dirt, Wall }
pub const COW: u8 = 11;

pub const ACTIONS: usize = 15;
pub const ACTION_NAMES: [&str; ACTIONS] = [
    "往上", "往下", "往左", "往右", "挖／攻擊", "合成木板", "合成木棒", "放工作台",
    "合成木鎬", "合成石鎬", "放熔爐", "燒鐵錠", "合成鐵鎬", "往腳下挖", "墊高",
];
pub const DOWN: usize = 13; pub const UP: usize = 14;
/// 上下左右各走一步的位移
pub const DIRS: [(i32, i32); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];

pub const GOALS: usize = 14;
pub const GOAL_NAMES: [&str; GOALS] = [
    "拿到原木", "合成木板", "合成木棒", "放工作台", "合成木鎬", "挖到鵝卵石", "合成石鎬",
    "挖到煤", "放熔爐", "挖到鐵礦", "燒出鐵錠", "合成鐵鎬", "挖到鑽石", "吃到食物",
];

pub const ITEMS: usize = 11;
pub const ITEM_NAMES: [&str; ITEMS] = [
    "原木", "木板", "木棒", "鵝卵石", "煤", "鐵礦", "鐵錠", "鑽石", "木鎬", "石鎬", "鐵鎬",
];
pub const LOG: usize = 0; pub const PLANK: usize = 1; pub const STICK: usize = 2;
pub const COBBLE: usize = 3; pub const COAL: usize = 4; pub const ORE: usize = 5;
pub const INGOT: usize = 6; pub const DIAMOND: usize = 7;
pub const WOOD_PICK: usize = 8; pub const STONE_PICK: usize = 9; pub const IRON_PICK: usize = 10;

/// 走進一根柱子會踩在哪個高度的方塊上：平走 -1、往下走一格 -2、往上跳一格 0。走不進去就沒有。
/// at(0) 是腳的高度，at(1) 是頭，at(-1) 是地板；None 是身體可以穿過去
pub fn ground(at: impl Fn(i32) -> Option<Block>) -> Option<i32> {
    let y = if at(0).is_none() && at(1).is_none() {
        [-1, -2].into_iter().find(|&y| at(y).is_some())
    } else {
        Some(0).filter(|_| at(1).is_none() && at(2).is_none())
    };
    y.filter(|&y| at(y) != Some(Block::Water))
}

/// 一根柱子在 AI 眼中是什麼，和走進去腳會高多少。roof 是自己頭頂有東西，跳不起來
fn column(at: impl Fn(i32) -> Option<Block>, roof: bool) -> (Block, i32) {
    use Block::*;
    // 擋在前面的兩格裡有認得的東西就是它。礦排前面，才不會被同一柱的石頭蓋掉
    let front = [at(0), at(1)];
    if let Some(b) = [Diamond, Iron, Coal, Table, Furnace, Tree, Stone].into_iter().find(|&b| front.contains(&Some(b))) { return (b, 0); }
    match ground(&at).filter(|&y| y != 0 || !roof) {
        Some(y) => (if at(y) == Some(Stone) { Path } else { Grass }, y + 1),
        None if front != [None; 2] && front.iter().all(|&b| matches!(b, None | Some(Dirt))) => (Dirt, 0),
        None => (Water, 0), // 不認得又擋路的也算在這裡，AI 才不會去挖別人蓋的東西
    }
}

/// AI 知道的事：自己的狀況、四周 9×9，還有以前看過的地方
#[derive(Clone)]
pub struct World {
    pub x: i32, pub y: i32,
    /// 腳的高度
    pub z: i32,
    pub dir: usize,
    pub hp: i32, pub food: i32, pub steps: u32,
    pub inv: [u32; ITEMS],
    pub goals: [bool; GOALS],
    /// 現在視野裡的牛。真遊戲裡豬、羊、雞也算
    pub cows: Vec<(i32, i32)>,
    /// 往腳下挖可以挖掉的方塊，不能挖就沒有
    floor: Option<Block>,
    /// 頭頂那格，沒東西就是 None
    roof: Option<Block>,
    /// 從哪個高度開始往下挖的。回到這裡就是回到地面
    pub mouth: Option<i32>,
    /// 自己墊的鵝卵石在哪裡。只有這些可以挖回來，別的可能是別人蓋的
    mine: Vec<(i32, i32, i32)>,
    /// 最近走過的格子，看有沒有在來回走
    trail: Vec<(i32, i32)>,
    cells: Vec<Cell>,
}
/// 看過的一根柱子
#[derive(Clone, Copy)]
struct Cell {
    /// 從高度 z 看過去是什麼
    block: Block, z: i32,
    /// 站在這根柱子上，腳會在哪個高度。不知道就沒有
    stand: Option<i32>,
    /// 第幾步看到的 + 1，0 是沒看過
    seen: u32,
    /// 在洞裡從這裡往上墊過，被水或牆擋住
    lid: bool,
    /// 到第幾步以前都不要去探索這裡
    skip: u32,
}
/// 牆頂和崖底，上下幾格以內看得到
const SCAN: i32 = 5;

impl World {
    /// 什麼都還沒看過，站在正中間
    pub fn blank() -> Self {
        let c = SIZE as i32 / 2;
        World {
            x: c, y: c, z: 0, dir: 1, hp: 20, food: 20, steps: 0, inv: [0; ITEMS], goals: [false; GOALS], cows: vec![],
            floor: None, roof: None, mouth: None, mine: vec![], trail: vec![],
            cells: vec![Cell { block: Block::Water, z: 0, stand: None, seen: 0, lid: false, skip: 0 }; SIZE * SIZE],
        }
    }
    pub fn inside(x: i32, y: i32) -> bool { (0..SIZE as i32).contains(&x) && (0..SIZE as i32).contains(&y) }
    fn cell(&self, x: i32, y: i32) -> Option<&Cell> {
        Self::inside(x, y).then(|| &self.cells[y as usize * SIZE + x as usize]).filter(|c| c.seen > 0)
    }
    /// 最後一次看到的樣子。沒看過和世界外面都當成過不去
    pub fn at(&self, x: i32, y: i32) -> Block { self.cell(x, y).map_or(Block::Water, |c| c.block) }
    /// 幾步以前看過
    pub fn age(&self, x: i32, y: i32) -> Option<u32> { self.cell(x, y).map(|c| self.steps + 1 - c.seen) }
    /// 從高度 z 往這一格走：（那裡是什麼, 走進去腳會在哪個高度）。不知道就沒有
    pub fn from(&self, x: i32, y: i32, z: i32) -> Option<(Block, i32)> {
        let c = self.cell(x, y)?;
        match c.stand {
            Some(s) if (s - z).abs() <= 1 => Some((if c.block == Block::Path { Block::Path } else { Block::Grass }, s)),
            _ if (c.z - z).abs() <= 1 && !matches!(c.block, Block::Grass | Block::Path) => Some((c.block, z)),
            Some(_) => Some((Block::Water, z)), // 知道差太多，過不去
            None => None,
        }
    }
    /// 走得進去，也放得下東西
    pub fn free(&self, x: i32, y: i32) -> bool {
        matches!(self.at(x, y), Block::Grass | Block::Path) && !self.cows.contains(&(x, y))
    }
    pub fn front(&self) -> (i32, i32) { (self.x + DIRS[self.dir].0, self.y + DIRS[self.dir].1) }
    pub fn near(&self, b: Block) -> bool {
        (-RADIUS..=RADIUS).any(|dy| (-RADIUS..=RADIUS).any(|dx| self.at(self.x + dx, self.y + dy) == b))
    }
    pub fn can_mine(&self, b: Block) -> bool {
        let tier = if self.inv[IRON_PICK] > 0 { 3 } else if self.inv[STONE_PICK] > 0 { 2 }
            else if self.inv[WOOD_PICK] > 0 { 1 } else { 0 };
        match b {
            Block::Tree | Block::Dirt => true,
            Block::Stone | Block::Coal => tier >= 1,
            Block::Iron => tier >= 2,
            Block::Diamond => tier >= 3,
            _ => false,
        }
    }

    /// 看四周 9×9。at 是（東, 南, 上）那格的方塊，以腳站的那格為準，None 是身體可以穿過去。
    /// 訓練和真遊戲都走這裡，所以看到的規則一樣
    pub fn look(&mut self, at: impl Fn(i32, i32, i32) -> Option<Block>) {
        // 先把會用到的方塊抄出來，每一格要看好幾次
        const W: i32 = VIEW + 2;
        const LOW: i32 = -3;
        const TALL: i32 = 7;
        let mut near = [None; (W * W * TALL) as usize];
        let id = |x: i32, y: i32, z: i32| (((z - LOW) * W + y + RADIUS + 1) * W + x + RADIUS + 1) as usize;
        for z in LOW..LOW + TALL { for y in -RADIUS - 1..=RADIUS + 1 { for x in -RADIUS - 1..=RADIUS + 1 {
            near[id(x, y, z)] = at(x, y, z);
        } } }
        let far = &at;
        let at = |x, y, z| near[id(x, y, z)];
        // 旁邊有水或岩漿的不要挖，挖開會流進來
        let wet = |x: i32, y: i32, z: i32| at(x, y, z).is_some()
            && [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)].iter().any(|d| at(x + d.0, y + d.1, z + d.2) == Some(Block::Water));
        self.roof = at(0, 0, 2).map(|b| if wet(0, 0, 2) { Block::Water } else { b });
        self.floor = at(0, 0, -1).filter(|_| !wet(0, 0, -1) && at(0, 0, -2).is_some());
        if self.floor == Some(Block::Wall) && self.mine.contains(&(self.x, self.y, self.z - 1)) { self.floor = Some(Block::Stone); }
        for y in -RADIUS..=RADIUS { for x in -RADIUS..=RADIUS {
            if !Self::inside(self.x + x, self.y + y) { continue; }
            let (mut block, up) = column(|z| at(x, y, z), self.roof.is_some() && x.abs() + y.abs() == 1);
            if matches!(block, Block::Dirt | Block::Stone | Block::Coal | Block::Iron | Block::Diamond) && (wet(x, y, 0) || wet(x, y, 1)) { block = Block::Water; }
            let cell = &mut self.cells[(self.y + y) as usize * SIZE + (self.x + x) as usize];
            // 過不去的話，看看牆頂或崖底站不站得住，之後繞路才知道
            let stand = if matches!(block, Block::Grass | Block::Path) { Some(up) } else {
                (2..=SCAN).flat_map(|n| [n, -n]).find(|&n| far(x, y, n).is_none() && far(x, y, n + 1).is_none() && far(x, y, n - 1).is_some_and(|b| b != Block::Water))
            };
            // 太遠看不到的，之前記的還算數
            let old = cell.stand.filter(|s| (s - self.z).abs() > SCAN);
            *cell = Cell { block, z: self.z, stand: stand.map(|n| self.z + n).or(old), seen: self.steps + 1, lid: cell.lid, skip: cell.skip };
        } }
        // 自己和旁邊走得過去的地方，上面都沒有東西，也是回到地面了。山坡上不一定要墊到原來那麼高
        let sky = |x: i32, y: i32| (1..=SCAN).all(|z| far(x, y, z).is_none());
        let out = sky(0, 0) && DIRS.iter().any(|&(x, y)| self.free(self.x + x, self.y + y) && sky(x, y));
        if out || self.mouth.is_some_and(|m| self.z >= m) { self.mouth = None; }
        if self.mouth.is_some() && matches!(self.roof, Some(Block::Water | Block::Wall | Block::Table | Block::Furnace)) {
            self.cells[self.y as usize * SIZE + self.x as usize].lid = true;
        }
        // 一直回到同一格，就是換個高度看，想去的地方又變了。放棄那個地方，去別的
        if self.trail.last() != Some(&(self.x, self.y)) {
            self.trail.push((self.x, self.y));
            if self.trail.len() > 40 { self.trail.remove(0); }
            if self.trail.iter().filter(|&&p| p == (self.x, self.y)).count() >= 4 {
                if let Some((x, y)) = Near::new(self).target(self) { self.cells[y as usize * SIZE + x as usize].skip = self.steps + 200; }
            }
        }
    }
    pub fn skip(&self, x: i32, y: i32) -> bool { Self::inside(x, y) && self.cells[y as usize * SIZE + x as usize].skip > self.steps }
    /// 往上墊之前呼叫：頭頂是空的，才會在現在站的地方放一塊
    pub fn pillar(&mut self) { if self.roof.is_none() { self.mine.push((self.x, self.y, self.z)); } }
    /// 從這裡一直往上墊會被擋住，要換個地方
    pub fn lid(&self) -> bool { self.cell(self.x, self.y).is_some_and(|c| c.lid) }

    /// 現在能做的動作，等同西洋棋的「合法走法」。移動永遠可以（撞牆就只轉向）。
    pub fn legal(&self) -> u16 {
        let i = &self.inv;
        let (fx, fy) = self.front();
        let table = self.near(Block::Table);
        // 前面比較低的話，放下去會變成地板，看不到
        let put = self.free(fx, fy) && self.from(fx, fy, self.z).is_some_and(|f| f.1 >= self.z);
        let ok = [
            true, true, true, true,
            self.cows.contains(&(fx, fy)) || self.can_mine(self.at(fx, fy)),
            i[LOG] >= 1,
            i[PLANK] >= 2,
            i[PLANK] >= 4 && put,
            table && i[PLANK] >= 3 && i[STICK] >= 2 && i[WOOD_PICK] == 0,
            table && i[COBBLE] >= 3 && i[STICK] >= 2 && i[STONE_PICK] == 0,
            table && i[COBBLE] >= 8 && put,
            self.near(Block::Furnace) && i[ORE] >= 1 && i[COAL] >= 1,
            table && i[INGOT] >= 3 && i[STICK] >= 2 && i[IRON_PICK] == 0,
            self.floor.is_some_and(|b| self.can_mine(b)),
            self.roof.map_or(i[COBBLE] >= 1, |b| self.can_mine(b)),
        ];
        ok.iter().enumerate().fold(0, |m, (k, &b)| m | (b as u16) << k)
    }

    /// 四周 9×9 每一格是哪一種，牛是 COW。給人看的
    pub fn view(&self) -> Vec<u8> {
        let mut v = vec![];
        for y in self.y - RADIUS..=self.y + RADIUS { for x in self.x - RADIUS..=self.x + RADIUS {
            v.push(if self.cows.contains(&(x, y)) { COW } else { self.at(x, y) as u8 });
        } }
        v
    }
}

/// 真正的世界。方塊是用公式算的，只記挖掉和放上去的
#[derive(Clone)]
pub struct Sim {
    pub w: World,
    pub done: bool,
    /// 所有的牛
    pub cows: Vec<(i32, i32)>,
    land: Land,
    rng: Rng,
}
#[derive(Clone)]
struct Land {
    changed: HashMap<(i32, i32, i32), Option<Block>>,
    /// 每根柱子原本的地面高度，和上面有沒有樹或水
    top: Vec<(i32, Option<Block>)>,
    seed: u64,
}

/// 0 到 1 的平滑雜訊，cell 是起伏的大小
fn noise(rng: &mut Rng, cell: usize) -> Vec<f32> {
    let n = SIZE / cell + 2;
    let g: Vec<f32> = (0..n * n).map(|_| rng.f32()).collect();
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    (0..SIZE * SIZE).map(|i| {
        let (fx, fy) = ((i % SIZE) as f32 / cell as f32, (i / SIZE) as f32 / cell as f32);
        let (cx, cy) = (fx as usize, fy as usize);
        let (tx, ty) = (s(fx.fract()), s(fy.fract()));
        let a = g[cy * n + cx] * (1.0 - tx) + g[cy * n + cx + 1] * tx;
        let b = g[(cy + 1) * n + cx] * (1.0 - tx) + g[(cy + 1) * n + cx + 1] * tx;
        a * (1.0 - ty) + b * ty
    }).collect()
}

/// 樹幹多高
const TRUNK: i32 = 5;
/// 土有幾層，再下去是石頭
const SOIL: i32 = 3;
const BEDROCK: i32 = -60;

impl Land {
    fn top(&self, x: i32, y: i32) -> (i32, Option<Block>) { self.top[y as usize * SIZE + x as usize] }
    /// 牛站得住的地方
    fn meadow(&self, x: i32, y: i32) -> bool {
        World::inside(x, y) && {
            let (z, on) = self.top(x, y);
            on.is_none() && self.at(x, y, z).is_none() && self.at(x, y, z - 1).is_some()
        }
    }

    /// 真正的方塊。世界外面是不能碰的牆
    fn at(&self, x: i32, y: i32, z: i32) -> Option<Block> {
        if !World::inside(x, y) || z <= BEDROCK { return Some(Block::Wall); }
        if let Some(&b) = self.changed.get(&(x, y, z)) { return b; }
        let (top, on) = self.top(x, y);
        if z >= top { return on.filter(|&b| b == Block::Tree && z < top + TRUNK); }
        if z == top - 1 && on == Some(Block::Water) { return on; }
        if z >= top - SOIL { return Some(Block::Dirt); }
        // 礦一團是 2×2×2。比例是概算：煤越高越多，鐵在 16 最多，鑽石越深越多
        let place = ((x / 2) as u64) << 32 | ((y / 2) as u64) << 16 | (z + 512) as u64 / 2;
        let r = Rng::new(self.seed ^ place.wrapping_mul(0x9E37_79B9_7F4A_7C15)).f32();
        let h = z as f32;
        let coal = 0.01 * (1.0 - (h - 96.0).abs() / 96.0).max(0.0);
        let iron = 0.001 + 0.005 * (1.0 - (h - 16.0).abs() / 40.0).max(0.0);
        let diamond = 0.0009 * (1.0 - (h + 60.0) / 76.0).max(0.0);
        Some(if r < diamond { Block::Diamond } else if r < diamond + iron { Block::Iron } else if r < diamond + iron + coal { Block::Coal } else { Block::Stone })
    }
}

impl Sim {
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        loop {
            let (big, small, wet, wood) = (noise(&mut rng, 14), noise(&mut rng, 5), noise(&mut rng, 8), noise(&mut rng, 6));
            let steep = rng.f32() * 24.0; // 從平地到很陡的山
            let top: Vec<_> = (0..SIZE * SIZE).map(|i| {
                let r = rng.f32();
                let on = if wet[i] > 0.8 { Some(Block::Water) } else if r < if wood[i] > 0.55 { 0.08 } else { 0.01 } { Some(Block::Tree) } else { None };
                (64 + (steep * (big[i] + small[i] * 0.35)) as i32, on)
            }).collect();
            if top.iter().filter(|t| t.1 == Some(Block::Tree)).count() < 15 { continue; }
            let mut s = Sim { w: World::blank(), done: false, cows: vec![], land: Land { changed: HashMap::new(), top, seed }, rng: rng.clone() };
            (s.w.x, s.w.y) = s.random_grass();
            s.w.z = s.land.top(s.w.x, s.w.y).0;
            for _ in 0..s.rng.below(COWS + 1) { let p = s.random_grass(); s.cows.push(p); }
            s.look();
            return s;
        }
    }

    fn random_grass(&mut self) -> (i32, i32) {
        loop {
            let (x, y) = (self.rng.below(SIZE) as i32, self.rng.below(SIZE) as i32);
            if self.land.meadow(x, y) && (x, y) != (self.w.x, self.w.y) && !self.cows.contains(&(x, y)) { return (x, y); }
        }
    }

    fn look(&mut self) {
        let (x, y, z, land) = (self.w.x, self.w.y, self.w.z, &self.land);
        self.w.look(|dx, dy, dz| land.at(x + dx, y + dy, z + dz));
        self.w.cows = self.cows.iter().copied()
            .filter(|c| (c.0 - x).abs() <= RADIUS && (c.1 - y).abs() <= RADIUS && (land.top(c.0, c.1).0 - z).abs() <= 1).collect();
    }

    fn reach(&mut self, g: usize) -> f32 {
        if self.w.goals[g] { 0.0 } else { self.w.goals[g] = true; 1.0 }
    }

    /// 拿到方塊掉的東西
    fn take(&mut self, b: Block) -> f32 {
        let (item, goal) = match b {
            Block::Tree => (LOG, 0), Block::Stone => (COBBLE, 5), Block::Coal => (COAL, 7),
            Block::Iron => (ORE, 9), Block::Diamond => (DIAMOND, 12), _ => return 0.0,
        };
        self.w.inv[item] += 1;
        self.reach(goal)
    }

    /// 走一步，回傳獎勵：每個里程碑第一次達成 +1，血量每增減 1 點 ±0.1。
    pub fn step(&mut self, a: usize) -> f32 {
        debug_assert!(!self.done && self.w.legal() >> a & 1 == 1);
        let hp0 = self.w.hp;
        let (fx, fy) = self.w.front();
        let (x, y, z) = (self.w.x, self.w.y, self.w.z);
        let i = &mut self.w.inv;
        let r = match a {
            0..=3 => {
                self.w.dir = a;
                let (nx, ny) = self.w.front();
                if self.w.free(nx, ny) { (self.w.x, self.w.y, self.w.z) = (nx, ny, self.w.from(nx, ny, z).unwrap().1); }
                0.0
            }
            4 => if let Some(c) = self.cows.iter().position(|&c| c == (fx, fy) && self.w.cows.contains(&c)) {
                self.w.food = (self.w.food + 6).min(20);
                let p = self.random_grass();
                self.cows[c] = p;
                self.reach(13)
            } else {
                let b = self.w.at(fx, fy);
                let up = if self.land.at(fx, fy, z + 1) == Some(b) { 1 } else { 0 }; // 先挖頭的高度
                self.land.changed.insert((fx, fy, z + up), None);
                self.take(b)
            },
            5 => { i[LOG] -= 1; i[PLANK] += 4; self.reach(1) }
            6 => { i[PLANK] -= 2; i[STICK] += 4; self.reach(2) }
            8 => { i[PLANK] -= 3; i[STICK] -= 2; i[WOOD_PICK] = 1; self.reach(4) }
            9 => { i[COBBLE] -= 3; i[STICK] -= 2; i[STONE_PICK] = 1; self.reach(6) }
            7 | 10 => {
                let (n, item, b, goal) = if a == 7 { (4, PLANK, Block::Table, 3) } else { (8, COBBLE, Block::Furnace, 8) };
                i[item] -= n;
                self.land.changed.insert((fx, fy, self.w.from(fx, fy, z).unwrap().1), Some(b));
                self.reach(goal)
            }
            11 => { i[ORE] -= 1; i[COAL] -= 1; i[INGOT] += 1; self.reach(10) }
            12 => { i[INGOT] -= 3; i[STICK] -= 2; i[IRON_PICK] = 1; self.reach(11) }
            DOWN => {
                self.w.mouth.get_or_insert(z);
                self.land.changed.insert((x, y, z - 1), None);
                self.w.z -= 1;
                self.take(self.w.floor.unwrap())
            }
            _ => match self.w.roof {
                Some(b) => { self.land.changed.insert((x, y, z + 2), None); self.take(b) } // 頭頂有東西就先挖掉
                None => { i[COBBLE] -= 1; self.w.pillar(); self.land.changed.insert((x, y, z), Some(Block::Wall)); self.w.z += 1; 0.0 }
            },
        };
        self.w.steps += 1;
        let w = &mut self.w;
        if w.steps % 30 == 0 { w.food = (w.food - 1).max(0); }
        if w.steps % 10 == 0 {
            if w.food == 0 { w.hp -= 1; }
            else if w.food >= 18 && w.hp < 20 { w.hp += 1; }
        }
        for c in 0..self.cows.len() {
            if self.rng.below(8) == 0 {
                let d = DIRS[self.rng.below(4)];
                let (nx, ny) = (self.cows[c].0 + d.0, self.cows[c].1 + d.1);
                if self.land.meadow(nx, ny) && !self.cows.contains(&(nx, ny)) && (nx, ny) != (self.w.x, self.w.y) { self.cows[c] = (nx, ny); }
            }
        }
        self.look();
        self.done = self.w.hp <= 0 || self.w.steps >= MAX_STEPS;
        r + 0.1 * (self.w.hp - hp0) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一片平地，玩家在中間面向上方，沒有牛
    fn flat() -> Sim {
        let mut s = Sim::new(1);
        s.land.top.fill((64, None));
        s.cows.clear();
        (s.w.x, s.w.y, s.w.z, s.w.dir) = (20, 20, 64, 0);
        s.look();
        s
    }
    fn put(s: &mut Sim, x: i32, y: i32, z: i32, b: Option<Block>) { s.land.changed.insert((x, y, z), b); s.look(); }
    fn can(s: &Sim, a: usize) -> bool { s.w.legal() >> a & 1 == 1 }

    #[test]
    fn full_tech_tree() {
        let mut s = flat();
        let mut got = 0.0;
        for _ in 0..3 { put(&mut s, 20, 19, 64, Some(Block::Tree)); got += s.step(4); }
        for _ in 0..3 { got += s.step(5); }
        got += s.step(6); got += s.step(6);
        assert!(!can(&s, 8), "沒有工作台不能做木鎬");
        got += s.step(7);
        s.w.dir = 1;
        put(&mut s, 20, 21, 64, Some(Block::Stone));
        assert!(!can(&s, 4), "空手挖不了石頭");
        got += s.step(8);
        for _ in 0..11 { put(&mut s, 20, 21, 64, Some(Block::Stone)); got += s.step(4); }
        put(&mut s, 20, 21, 64, Some(Block::Iron));
        assert!(!can(&s, 4), "木鎬挖不了鐵");
        got += s.step(9);
        for _ in 0..3 { for b in [Block::Iron, Block::Coal] { put(&mut s, 20, 21, 64, Some(b)); got += s.step(4); } }
        put(&mut s, 20, 21, 64, Some(Block::Diamond));
        assert!(!can(&s, 4), "石鎬挖不了鑽石");
        s.w.dir = 2;
        got += s.step(10);
        for _ in 0..3 { got += s.step(11); }
        got += s.step(12);
        s.w.dir = 1;
        got += s.step(4);
        s.cows.push((20, 21));
        s.look();
        got += s.step(4);
        assert!(s.w.goals.iter().all(|&g| g));
        assert!((got - GOALS as f32).abs() < 1e-4, "{got}");
    }

    /// 往下挖穿土會碰到石頭，墊回來會站在原來的高度；上下坡一次一格
    #[test]
    fn up_and_down() {
        let mut s = flat();
        for _ in 0..SOIL { s.step(DOWN); }
        assert!(!can(&s, DOWN), "空手挖不了石頭");
        assert!(!can(&s, UP), "沒有鵝卵石墊不起來");
        s.w.inv[WOOD_PICK] = 1;
        for _ in 0..3 { s.step(DOWN); }
        assert_eq!((s.w.z, s.w.inv[COBBLE], s.w.mouth), (58, 3, Some(63)), "挖第一格還走得出去，不算在洞裡");
        s.w.inv[COBBLE] = 6;
        for _ in 0..5 { s.step(UP); }
        assert_eq!((s.w.z, s.w.inv[COBBLE], s.w.mouth), (63, 1, None));

        let mut s = flat();
        put(&mut s, 20, 19, 64, Some(Block::Dirt));
        s.step(0);
        assert_eq!((s.w.y, s.w.z), (19, 65), "上一格");
        s.step(1);
        assert_eq!((s.w.y, s.w.z), (20, 64), "下一格");
        for z in 64..66 { put(&mut s, 20, 19, z, Some(Block::Dirt)); }
        assert_eq!(s.w.at(20, 19), Block::Dirt, "高兩格要挖");
        s.step(0); s.step(4); s.step(4); s.step(0);
        assert_eq!((s.w.y, s.w.z), (19, 64), "挖開就走得過去");
    }

    /// 墊到一半頭頂和四周都是水：要往下繞開，從別的地方回到地面，不能原地空轉
    #[test]
    fn climbs_around_water() {
        let mut s = flat();
        s.w.inv[WOOD_PICK] = 1;
        for _ in 0..12 { s.step(DOWN); }
        s.w.inv[COBBLE] = 64;
        for z in 55..60 { for (x, y) in [(18, 20), (22, 20), (20, 18), (20, 22)] { put(&mut s, x, y, z, Some(Block::Water)); } }
        put(&mut s, 20, 20, 60, Some(Block::Water));
        for _ in 0..8 { crate::ppo::run(&mut s, 5, |_, _, _| {}); }
        assert_eq!(s.w.mouth, None, "還在洞裡，高度 {}", s.w.z);
    }

    #[test]
    fn starving_kills() {
        let mut s = flat();
        while !s.done { s.step(0); }
        assert!(s.w.hp <= 0 && s.w.steps < MAX_STEPS);
    }

    #[test]
    fn same_seed_same_world() {
        let (mut a, mut b) = (Sim::new(7), Sim::new(7));
        let mut rng = Rng::new(3);
        while !a.done {
            let m = a.w.legal();
            let act = loop { let k = rng.below(ACTIONS); if m >> k & 1 == 1 { break k; } };
            assert_eq!(a.step(act), b.step(act));
            let (x, y, z) = (a.w.x, a.w.y, a.w.z);
            assert!(a.land.at(x, y, z).is_none() && a.land.at(x, y, z + 1).is_none() && a.land.at(x, y, z - 1).is_some(), "站在方塊裡或半空中");
        }
        assert!(b.done && a.land.changed == b.land.changed && a.cows == b.cows);
    }
}
