//! 迷你世界：48×48 格、有高度的方塊世界，合成配方和礦的深度照 Java 版。
//! `World` 是 AI 知道的事，`bot/` 也用它；`Sim` 是訓練時真正的世界。
//! 刻意簡化：沒有洞穴和岩漿；怪物只在地面上出現，除了精英怪都要等晚上。
use crate::life::{Life, Yard, AWHILE};
use crate::rng::Rng;
use crate::task::Near;
use std::collections::HashMap;

pub const SIZE: usize = 48;
pub const RADIUS: i32 = 4;
/// 一場最多幾 tick，一秒是 20
pub const MAX_TICKS: u32 = 3 * DAY;
/// 一個世界最多幾隻牛。也可能一隻都沒有，AI 要學會找不到就先做別的
const COWS: usize = 14;

/// 一個方塊，或是 AI 眼中的一根柱子。
/// 當方塊用：Wall 站得上去但不要挖（人蓋的、不認得的），Water 是碰到會出事的；沒有 Grass 和 Path。
/// 當柱子用：Grass 和 Path（石頭地）走得過去，Dirt 是擋路但可以挖開的土，Water 是過不去；沒有 Wall。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Block { Grass, Tree, Water, Stone, Coal, Iron, Diamond, Table, Furnace, Path, Dirt, Wall }
pub const COW: u8 = 11;

pub const ACTIONS: usize = 21;
pub const ACTION_NAMES: [&str; ACTIONS] = [
    "往上", "往下", "往左", "往右", "挖／攻擊", "合成木板", "合成木棒", "放工作台",
    "合成木鎬", "合成石鎬", "放熔爐", "燒鐵錠", "合成鐵鎬", "往腳下挖", "墊高", "封住頭頂", "等",
    "回家", "顧田", "挖岩漿", "探險",
];
pub const DOWN: usize = 13; pub const UP: usize = 14; pub const CAP: usize = 15; pub const WAIT: usize = 16;
/// 裝備齊了才有的四件事，在 bot 各是一整段程式
pub const VISIT: usize = 17; pub const TEND: usize = 18; pub const DELVE: usize = 19; pub const ROAM: usize = 20;
/// 上下左右各走一步的位移
pub const DIRS: [(i32, i32); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];

pub const GOALS: usize = 14;
pub const GOAL_NAMES: [&str; GOALS] = [
    "拿到原木", "合成木板", "合成木棒", "放工作台", "合成木鎬", "挖到鵝卵石", "合成石鎬",
    "挖到煤", "放熔爐", "挖到鐵礦", "燒出鐵錠", "合成鐵鎬", "挖到鑽石", "吃到食物",
];

pub const ITEMS: usize = 12;
pub const ITEM_NAMES: [&str; ITEMS] = [
    "原木", "木板", "木棒", "鵝卵石", "煤", "鐵礦", "鐵錠", "鑽石", "木鎬", "石鎬", "鐵鎬", "土",
];
pub const LOG: usize = 0; pub const PLANK: usize = 1; pub const STICK: usize = 2;
pub const COBBLE: usize = 3; pub const COAL: usize = 4; pub const ORE: usize = 5;
pub const INGOT: usize = 6; pub const DIAMOND: usize = 7;
pub const WOOD_PICK: usize = 8; pub const STONE_PICK: usize = 9; pub const IRON_PICK: usize = 10;
/// 木鎬、石鎬、鐵鎬各能用幾次。挖一塊算一次，打一下算兩次
pub const USES: [u32; 3] = [59, 131, 250];
pub const DIRT: usize = 11;

/// 背包裡有過就算達成的里程碑：（物品, 里程碑）。放工作台、放熔爐、吃東西看不出來，要另外記
pub const HAD: [(usize, usize); 11] = [
    (LOG, 0), (PLANK, 1), (STICK, 2), (WOOD_PICK, 4), (COBBLE, 5), (STONE_PICK, 6),
    (COAL, 7), (ORE, 9), (INGOT, 10), (IRON_PICK, 11), (DIAMOND, 12),
];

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
    /// 記得住的範圍，邊長幾格。迷你世界是 SIZE，真遊戲裡可以更大
    size: usize,
    /// 看得到前後左右幾格。迷你世界是 RADIUS，真遊戲裡可以更遠
    pub eyes: i32,
    pub x: i32, pub y: i32,
    /// 腳的高度
    pub z: i32,
    pub dir: usize,
    pub hp: i32, pub food: i32,
    /// 血剩這麼多就先補血。真遊戲的血量上限會變，bot 自己改
    pub low: i32,
    /// 做了幾個動作，和遊戲裡過了幾 tick
    pub steps: u32, pub ticks: u32,
    /// 木鎬、石鎬、鐵鎬各還能用幾次，有兩把就加起來
    pub left: [u32; 3],
    /// 現在幾點：0 天亮，12000 太陽下山，24000 又天亮
    pub clock: u32,
    /// 附近的怪物。要用 see_foes 記，才會知道剛剛看過
    pub foes: Vec<Foe>,
    /// 最後一次看到怪物在 SIGHT 以內是第幾 tick
    scare: Option<u32>,
    pub inv: [u32; ITEMS],
    pub goals: [bool; GOALS],
    /// 現在視野裡的牛。真遊戲裡豬、羊、雞也算
    pub cows: Vec<(i32, i32)>,
    /// 裝備齊了以後的事。還沒齊就是 None，那四件事也不能選
    pub life: Option<Life>,
    /// 找食物找了幾 tick 都沒看到牛，和到第幾 tick 以前先不要再找
    sought: u32, rest: u32,
    /// 往腳下挖可以挖掉的方塊，不能挖就沒有
    floor: Option<Block>,
    /// 頭頂那格，沒東西就是 None
    roof: Option<Block>,
    /// 上面幾格內有東西蓋著，不一定就在頭頂
    cover: bool,
    /// 頭頂空著，而且旁邊有方塊可以貼著放，封得起來
    sealable: bool,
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
    /// 可以游泳的水面，浮著的時候腳在哪個高度。只有真遊戲會填
    swim: Option<i32>,
}
/// 牆頂和崖底，上下幾格以內看得到
const SCAN: i32 = 5;

/// 怪物分四種：近戰（殭屍、蜘蛛）、射箭（骷髏）、會爆炸（苦力怕）、精英（伺服器外掛加的，白天也在，打一下就掉半條命）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Melee, Archer, Creeper, Elite }
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Foe { pub kind: Kind, pub x: i32, pub y: i32, pub z: i32 }
/// 怪物幾格以內看得到
pub const SIGHT: i32 = 16;
/// 看不到怪物之後，還要躲幾 tick 才出去
const WARY: u32 = 600;

impl World {
    /// 什麼都還沒看過，站在正中間
    pub fn blank() -> Self { Self::sized(SIZE) }
    pub fn sized(size: usize) -> Self {
        let c = size as i32 / 2;
        World {
            size, eyes: RADIUS,
            x: c, y: c, z: 0, dir: 1, hp: 20, food: 20, low: 10, steps: 0, ticks: 0, clock: 0, foes: vec![], scare: None, inv: [0; ITEMS], left: [0; 3], goals: [false; GOALS], cows: vec![], life: None, sought: 0, rest: 0,
            floor: None, roof: None, cover: false, sealable: false, mouth: None, mine: vec![], trail: vec![],
            cells: vec![Cell { block: Block::Water, z: 0, stand: None, seen: 0, lid: false, skip: 0, swim: None }; size * size],
        }
    }
    /// 每一格排成一列，(x, y) 是第幾個。範圍外就沒有
    pub fn index(&self, x: i32, y: i32) -> Option<usize> {
        let n = self.size as i32;
        ((0..n).contains(&x) && (0..n).contains(&y)).then(|| (y * n + x) as usize)
    }
    pub fn area(&self) -> usize { self.size * self.size }
    /// 真遊戲裡沒有邊界：快走到記得住的範圍邊緣，就把整張圖搬過來，讓自己回到正中間，太遠的忘掉。
    /// 回傳搬了幾格
    pub fn follow(&mut self) -> (i32, i32) {
        let (n, c) = (self.size as i32, self.size as i32 / 2);
        let (dx, dy) = (self.x - c, self.y - c);
        if dx.abs().max(dy.abs()) < c / 2 { return (0, 0); }
        let mut old = Self::sized(self.size).cells;
        std::mem::swap(&mut old, &mut self.cells);
        for y in 0..n { for x in 0..n {
            if let Some(i) = self.index(x + dx, y + dy) { self.cells[(y * n + x) as usize] = old[i]; }
        } }
        (self.x, self.y) = (c, c);
        for p in &mut self.trail { *p = (p.0 - dx, p.1 - dy); }
        for p in &mut self.mine { *p = (p.0 - dx, p.1 - dy, p.2); }
        for p in &mut self.cows { *p = (p.0 - dx, p.1 - dy); }
        for f in &mut self.foes { (f.x, f.y) = (f.x - dx, f.y - dy); }
        (dx, dy)
    }
    fn cell(&self, x: i32, y: i32) -> Option<&Cell> {
        self.index(x, y).map(|i| &self.cells[i]).filter(|c| c.seen > 0)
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
    /// 從高度 z 下水或在水面往這一格游，浮著的時候腳會在哪個高度。不能游就沒有
    pub fn swims(&self, x: i32, y: i32, z: i32) -> Option<i32> {
        self.cell(x, y).filter(|c| c.block == Block::Water)?.swim.filter(|s| (s - z).abs() <= 1)
    }
    /// 記下視野裡可以游泳的水面。at 是（東, 南）那根柱子的水面比腳高多少。看完四周再呼叫
    pub fn see_water(&mut self, at: impl Fn(i32, i32) -> Option<i32>) {
        let r = self.eyes;
        for y in -r..=r { for x in -r..=r {
            let Some(i) = self.index(self.x + x, self.y + y) else { continue };
            self.cells[i].swim = at(x, y).map(|n| self.z + n);
        } }
    }
    pub const HEAD: usize = 59;
    /// 給 GPU 用的：前面 HEAD 個數字是自己的狀況，排法看 gpu/src/world.wgsl，再來每一格兩個數字
    pub fn pack(&self, out: &mut Vec<u32>) {
        let from = out.len();
        let up = |z: i32| (z + 512) as u32;
        let some = |b: Option<Block>| b.map_or(0, |b| b as u32 + 1);
        out.extend([self.x as u32, self.y as u32, up(self.z), self.steps, self.best().map_or(0, |k| k as u32 + 1), self.dir as u32, self.hp as u32, self.food as u32, self.ticks, self.clock]);
        out.extend(self.left);
        out.extend(self.inv);
        out.push(self.goals.iter().enumerate().fold(0, |m, (k, &g)| m | (g as u32) << k));
        out.extend([some(self.floor), some(self.roof)]);
        let flags = [self.cover, self.sealable, self.barren(), self.scare.is_some_and(|t| self.ticks - t < WARY), self.mouth.is_some(), self.life.is_some()];
        out.push(flags.iter().enumerate().fold(0, |m, (k, &g)| m | (g as u32) << k));
        out.extend([up(self.mouth.unwrap_or(0)), self.foes.len() as u32]);
        assert!(self.foes.len() <= 4, "GPU 那邊只留了四隻怪物的位置");
        for k in 0..4 { out.extend(self.foes.get(k).map_or([0; 3], |f| [f.x as u32, f.y as u32, up(f.z)])); }
        let l = self.life.unwrap_or_default();
        out.extend([l.far as u32, l.out, l.stay, l.left, l.ready, l.lack[0], l.lack[1], l.lack[2], l.meals, l.wheat, l.seeds, l.ripe, l.crops, l.fresh, l.delve as u32, l.deep as u32]);
        assert_eq!(out.len() - from, Self::HEAD);
        for (i, c) in self.cells.iter().enumerate() {
            let cow = self.cows.contains(&((i % self.size) as i32, (i / self.size) as i32));
            out.extend([c.block as u32 | ((c.z + 512) as u32) << 4 | (c.stand.is_some() as u32) << 14 | ((c.stand.unwrap_or(0) + 512) as u32) << 15
                | (cow as u32) << 25 | ((c.skip > self.steps) as u32) << 26 | (c.lid as u32) << 27, c.seen]);
        }
    }
    /// 走得進去，也放得下東西
    pub fn free(&self, x: i32, y: i32) -> bool {
        matches!(self.at(x, y), Block::Grass | Block::Path) && !self.cows.contains(&(x, y)) && !self.foe_at(x, y)
    }
    /// 那一格站著怪物，高度也差不多
    pub fn foe_at(&self, x: i32, y: i32) -> bool { self.foes.iter().any(|f| (f.x, f.y) == (x, y) && (f.z - self.z).abs() <= 1) }
    /// 晚上，怪物會在地面上出現
    pub fn night(&self) -> bool { (13188..22812).contains(&self.clock) }
    pub fn front(&self) -> (i32, i32) { self.front_of(self.dir) }
    pub fn front_of(&self, d: usize) -> (i32, i32) { (self.x + DIRS[d].0, self.y + DIRS[d].1) }
    pub fn near(&self, b: Block) -> bool {
        (-RADIUS..=RADIUS).any(|dy| (-RADIUS..=RADIUS).any(|dx| self.at(self.x + dx, self.y + dy) == b))
    }
    pub fn can_mine(&self, b: Block) -> bool {
        matches!(b, Block::Tree | Block::Dirt) || self.pick(b).is_some()
    }
    /// 擋路的挖不挖得開。鎬全壞了還可以用手挖石頭，很慢，也不會掉東西
    pub fn can_dig(&self, b: Block) -> bool { self.can_mine(b) || b == Block::Stone && self.left == [0; 3] }
    /// 挖 b 要用哪一把鎬：手上最好的，不夠好就挖不了
    fn pick(&self, b: Block) -> Option<usize> {
        let need = match b { Block::Stone | Block::Coal => 0, Block::Iron => 1, Block::Diamond => 2, _ => return None };
        self.best().filter(|&k| k >= need)
    }
    /// 手上最好的鎬，打怪和打牛也用它
    fn best(&self) -> Option<usize> { (0..3).rev().find(|&k| self.left[k] > 0) }
    /// 第 k 種鎬還能用幾次，把數跟著算
    pub fn own(&mut self, k: usize, left: u32) { (self.left[k], self.inv[WOOD_PICK + k]) = (left, left.div_ceil(USES[k])); }
    fn wear(&mut self, k: Option<usize>, n: u32) { if let Some(k) = k { self.own(k, self.left[k].saturating_sub(n)); } }

    /// 挖掉一個方塊要幾 tick，包括瞄準和等伺服器。土和木頭用手
    fn dig(&self, b: Block) -> u32 {
        let deep = if self.z < 0 { 45 } else { 0 }; // 0 以下是深板岩，更硬
        let hard = match b { Block::Dirt => return 27, Block::Tree => return 75, Block::Stone => 45, _ => 90 } + deep;
        9 + self.pick(b).map_or(hard * 10 / 3, |k| hard / [2, 4, 6][k])
    }

    /// 動作 a 要花幾 tick。走路是用 Azalea 的物理引擎量的，挖掘和燒製照 Java 版，其他照 `bot/` 等幾 tick 算。
    /// bot 玩完會印出真的花多久，差太多就改這裡
    pub fn ticks(&self, a: usize) -> u32 {
        match a {
            0..=3 => {
                let (x, y) = (self.x + DIRS[a].0, self.y + DIRS[a].1);
                if !self.free(x, y) { return 2; }
                match self.from(x, y, self.z).unwrap().1 - self.z { 0 => 10, 1 => 14, _ => 15 }
            }
            4 if self.foe_at(self.front().0, self.front().1) => 17, // 打一下，等武器冷卻
            4 if self.cows.contains(&self.front()) => 80,
            4 => { let (x, y) = self.front(); let b = self.at(x, y); self.dig(b) + if b == Block::Dirt { 0 } else { 6 } } // 掉的東西要等一下才撿得起來
            5 | 6 => 12,
            7 | 10 => 25, // 先合成，再放
            11 => 215,
            DOWN => 10 + self.dig(self.floor.unwrap()),
            UP => self.roof.map_or(13, |b| self.dig(b)),
            CAP => 10,
            WAIT => 20,
            VISIT | DELVE => 400, TEND => 250, ROAM => 100, // 概算，真的由 Yard 決定
            _ => 18, // 要開工作台
        }
    }

    /// 看四周，前後左右各 eyes 格。at 是（東, 南, 上）那格的方塊，以腳站的那格為準，None 是身體可以穿過去。
    /// 訓練和真遊戲都走這裡，所以看到的規則一樣
    pub fn look(&mut self, at: impl Fn(i32, i32, i32) -> Option<Block>) {
        // 先把會用到的方塊抄出來，每一格要看好幾次
        let r = self.eyes;
        let wide = 2 * r + 3;
        const LOW: i32 = -3;
        const TALL: i32 = 7;
        let mut near = vec![None; (wide * wide * TALL) as usize];
        let id = |x: i32, y: i32, z: i32| (((z - LOW) * wide + y + r + 1) * wide + x + r + 1) as usize;
        for z in LOW..LOW + TALL { for y in -r - 1..=r + 1 { for x in -r - 1..=r + 1 {
            near[id(x, y, z)] = at(x, y, z);
        } } }
        let far = &at;
        let at = |x, y, z| near[id(x, y, z)];
        // 旁邊有水或岩漿的不要挖，挖開會流進來
        let wet = |x: i32, y: i32, z: i32| at(x, y, z).is_some()
            && [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)].iter().any(|d| at(x + d.0, y + d.1, z + d.2) == Some(Block::Water));
        self.roof = at(0, 0, 2).map(|b| if wet(0, 0, 2) { Block::Water } else { b });
        self.cover = (2..=SCAN).any(|z| far(0, 0, z).is_some());
        self.floor = at(0, 0, -1).filter(|_| !wet(0, 0, -1) && at(0, 0, -2).is_some());
        self.sealable = at(0, 0, 2).is_none() && DIRS.iter().any(|&(x, y)| at(x, y, 2).is_some_and(|b| b != Block::Water));
        if self.roof == Some(Block::Wall) && self.mine.contains(&(self.x, self.y, self.z + 2)) { self.roof = Some(Block::Stone); }
        if self.floor == Some(Block::Wall) && self.mine.contains(&(self.x, self.y, self.z - 1)) { self.floor = Some(Block::Stone); }
        for y in -r..=r { for x in -r..=r {
            let Some(i) = self.index(self.x + x, self.y + y) else { continue };
            let (mut block, up) = column(|z| at(x, y, z), self.roof.is_some() && x.abs() + y.abs() == 1);
            if matches!(block, Block::Dirt | Block::Stone | Block::Coal | Block::Iron | Block::Diamond) && (wet(x, y, 0) || wet(x, y, 1)) { block = Block::Water; }
            let cell = &mut self.cells[i];
            // 過不去的話，看看牆頂或崖底站不站得住，之後繞路才知道
            let stand = if matches!(block, Block::Grass | Block::Path) { Some(up) } else {
                (2..=SCAN).flat_map(|n| [n, -n]).find(|&n| far(x, y, n).is_none() && far(x, y, n + 1).is_none() && far(x, y, n - 1).is_some_and(|b| b != Block::Water))
            };
            // 太遠看不到的，之前記的還算數
            let old = cell.stand.filter(|s| (s - self.z).abs() > SCAN);
            *cell = Cell { block, z: self.z, stand: stand.map(|n| self.z + n).or(old), seen: self.steps + 1, lid: cell.lid, skip: cell.skip, swim: None };
        } }
        // 自己和旁邊走得過去的地方，上面都沒有東西，也是回到地面了。山坡上不一定要墊到原來那麼高
        let sky = |x: i32, y: i32| (1..=SCAN).all(|z| far(x, y, z).is_none());
        let out = sky(0, 0) && DIRS.iter().any(|&(x, y)| self.free(self.x + x, self.y + y) && sky(x, y));
        if out || self.mouth.is_some_and(|m| self.z >= m) { self.mouth = None; }
        if self.mouth.is_some() && matches!(self.roof, Some(Block::Water | Block::Wall | Block::Table | Block::Furnace)) {
            if let Some(i) = self.index(self.x, self.y) { self.cells[i].lid = true; }
        }
        // 一直回到同一格，就是換個高度看，想去的地方又變了。放棄那個地方，去別的
        if self.trail.last() != Some(&(self.x, self.y)) {
            self.trail.push((self.x, self.y));
            if self.trail.len() > 40 { self.trail.remove(0); }
            if self.trail.iter().filter(|&&p| p == (self.x, self.y)).count() >= 4 {
                if let Some(i) = Near::new(self).target(self).and_then(|(x, y)| self.index(x, y)) { self.cells[i].skip = self.steps + 200; }
            }
        }
    }
    /// 記下視野裡的牛
    pub fn see_cows(&mut self, cows: Vec<(i32, i32)>) {
        if !cows.is_empty() { (self.sought, self.rest) = (0, 0); }
        self.cows = cows;
    }
    /// 記下看得到的怪物。先更新 ticks 再呼叫
    pub fn see_foes(&mut self, foes: Vec<Foe>) {
        self.foes = foes;
        if self.danger() { self.scare = Some(self.ticks); }
    }
    /// 幾格以內有怪物
    pub fn danger(&self) -> bool { self.foes.iter().any(|f| (f.x - self.x).abs().max((f.y - self.y).abs()) <= SIGHT && (f.z - self.z).abs() <= 6) }
    /// 怪物還在，或是剛剛才看過：看不到不代表走了，可能只是被擋住
    pub fn wary(&self) -> bool { self.danger() || self.scare.is_some_and(|t| self.ticks - t < WARY) }
    /// 又花了幾 tick 找食物。找 2 分鐘都沒看到牛，接下來 5 分鐘先做別的
    pub fn seek(&mut self, ticks: u32) {
        self.sought += ticks;
        if self.sought >= 2400 && self.cows.is_empty() { (self.sought, self.rest) = (0, self.ticks + 6000); }
    }
    /// 這附近大概沒有牛，先不要找
    pub fn barren(&self) -> bool { self.ticks < self.rest }
    /// 在地下，頭頂也封著
    pub fn sealed(&self) -> bool { self.mouth.is_some() && self.roof.is_some() }
    /// 在地下，上面有東西蓋著，怪物掉不進來
    pub fn covered(&self) -> bool { self.mouth.is_some() && self.cover }
    pub fn skip(&self, x: i32, y: i32) -> bool { self.index(x, y).is_some_and(|i| self.cells[i].skip > self.steps) }
    /// 往上墊或封住頭頂之前呼叫：記住自己放的鵝卵石。土不用記，本來就可以挖
    pub fn put(&mut self, a: usize) {
        if self.inv[DIRT] > 0 { return; }
        if a == CAP { self.mine.push((self.x, self.y, self.z + 2)); } else if self.roof.is_none() { self.mine.push((self.x, self.y, self.z)); }
    }
    /// 記住這一格是自己放的
    pub fn placed(&mut self, x: i32, y: i32, z: i32) { self.mine.push((x, y, z)); }
    /// 有東西可以墊
    fn fill(&self) -> bool { self.inv[DIRT] + self.inv[COBBLE] >= 1 }
    /// 從這裡一直往上墊會被擋住，要換個地方
    pub fn lid(&self) -> bool { self.cell(self.x, self.y).is_some_and(|c| c.lid) }

    /// 現在能做的動作，等同西洋棋的「合法走法」。移動永遠可以（撞牆就只轉向）。
    pub fn legal(&self) -> u32 {
        let i = &self.inv;
        let (fx, fy) = self.front();
        let table = self.near(Block::Table);
        // 前面比較低的話，放下去會變成地板，看不到
        let put = self.free(fx, fy) && self.from(fx, fy, self.z).is_some_and(|f| f.1 >= self.z);
        let ok = [
            true, true, true, true,
            self.foe_at(fx, fy) || self.cows.contains(&(fx, fy)) || self.can_dig(self.at(fx, fy)),
            i[LOG] >= 1,
            i[PLANK] >= 2,
            i[PLANK] >= 4 && put,
            table && i[PLANK] >= 3 && i[STICK] >= 2 && self.left[0] == 0,
            table && i[COBBLE] >= 3 && i[STICK] >= 2 && self.left[1] <= USES[1], // 可以多帶一把
            table && i[COBBLE] >= 8 && put,
            self.near(Block::Furnace) && i[ORE] >= 1 && i[COAL] >= 1,
            table && i[INGOT] >= 3 && i[STICK] >= 2 && self.left[2] == 0,
            self.floor.is_some_and(|b| self.can_mine(b)),
            self.roof.map_or(self.fill(), |b| self.can_dig(b)),
            self.sealable && self.fill(),
            true,
        ];
        let more = self.life.map_or([false; 4], |l| l.can());
        ok.iter().chain(&more).enumerate().fold(0, |m, (k, &b)| m | (b as u32) << k)
    }

    /// 到了別的地方：四周都沒看過，身上的東西和時間不變
    fn moved(&mut self, (x, y, z): (i32, i32, i32)) {
        let new = Self::sized(self.size);
        (self.cells, self.mine, self.trail, self.cows, self.mouth) = (new.cells, vec![], vec![], vec![], None);
        (self.x, self.y, self.z) = (x, y, z);
    }

    /// 看得到的每一格是哪一種，牛是 COW。給人看的
    pub fn view(&self) -> Vec<u8> {
        let mut v = vec![];
        for y in self.y - self.eyes..=self.y + self.eyes { for x in self.x - self.eyes..=self.x + self.eyes {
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
    /// 會不會出現精英怪
    pub elites: bool,
    /// 裝備齊了才有：家和外面真正的樣子，和家那塊地（出遠門的時候先收起來）
    pub yard: Option<Yard>,
    base: Option<(Land, Vec<(i32, i32)>)>,
    body: Body,
    mobs: Vec<Mob>,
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

/// 肚子餓的規則，照 Java 版
#[derive(Clone)]
struct Body {
    /// 飽和度：先扣這個，扣完才扣飽食
    full: f32,
    /// 累了多少，滿 4 扣一點。走路不會累
    tired: f32,
    /// 離上次回血或扣血幾 tick
    wait: u32,
}
impl Default for Body { fn default() -> Self { Body { full: 5.0, tired: 0.0, wait: 0 } } }
const JUMP: f32 = 0.05; const DIG: f32 = 0.005; const HIT: f32 = 0.1;

impl Body {
    /// 過一 tick。飽食 18 以上每 4 秒回 1 點血，全滿又有飽和度就更快；飽食 0 每 4 秒扣 1 點，簡單難度剩 10 點就停
    fn tick(&mut self, hp: &mut i32, food: &mut i32) {
        if self.tired > 4.0 {
            self.tired -= 4.0;
            if self.full > 0.0 { self.full = (self.full - 1.0).max(0.0); } else { *food = (*food - 1).max(0); }
        }
        self.wait += 1;
        let (every, heal, cost) = match *food {
            20 if *hp < 20 && self.full > 0.0 => (10, 1, 6.0),
            18.. if *hp < 20 => (80, 1, 6.0),
            0 if *hp > 10 => (80, -1, 0.0),
            0 => (80, 0, 0.0),
            _ => { self.wait = 0; return; }
        };
        if self.wait >= every { self.wait = 0; *hp += heal; self.tired += cost; }
    }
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
pub const BEDROCK: i32 = -60;

/// 世界裡的一隻怪物。step：再幾 tick 走下一格；wait：再幾 tick 能打，苦力怕是已經嘶嘶幾 tick；
/// lost：幾 tick 沒看到人，超過 5 秒就不追了
#[derive(Clone, Copy)]
struct Mob { foe: Foe, hp: i32, step: i32, wait: i32, lost: i32 }
/// 一天幾 tick
pub const DAY: u32 = 24000;

/// 在迷你世界的範圍裡
fn inside(x: i32, y: i32) -> bool { (0..SIZE as i32).contains(&x) && (0..SIZE as i32).contains(&y) }

impl Land {
    /// 怪物從高度 z 走進這一格會站在哪個高度：上一格以內、下三格以內
    fn stand(&self, x: i32, y: i32, z: i32) -> Option<i32> {
        if !inside(x, y) { return None; }
        (-3..=1).rev().map(|d| z + d).find(|&z| self.at(x, y, z).is_none() && self.at(x, y, z + 1).is_none() && self.at(x, y, z - 1).is_some_and(|b| b != Block::Water))
    }
    /// 兩點中間沒有方塊擋住
    fn sees(&self, a: (i32, i32, i32), b: (i32, i32, i32)) -> bool {
        let d = (b.0 - a.0, b.1 - a.1, b.2 - a.2);
        let n = d.0.abs().max(d.1.abs()).max(d.2.abs());
        let at = |a: i32, d: i32, i: i32| (a as f32 + d as f32 * i as f32 / n as f32).round() as i32;
        (1..n).all(|i| self.at(at(a.0, d.0, i), at(a.1, d.1, i), at(a.2, d.2, i)).is_none())
    }
    fn top(&self, x: i32, y: i32) -> (i32, Option<Block>) { self.top[y as usize * SIZE + x as usize] }
    /// 牛站得住的地方
    fn meadow(&self, x: i32, y: i32) -> bool {
        inside(x, y) && {
            let (z, on) = self.top(x, y);
            on.is_none() && self.at(x, y, z).is_none() && self.at(x, y, z - 1).is_some()
        }
    }

    /// 真正的方塊。世界外面是不能碰的牆
    fn at(&self, x: i32, y: i32, z: i32) -> Option<Block> {
        if !inside(x, y) || z <= BEDROCK { return Some(Block::Wall); }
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
            let mut s = Sim { w: World::blank(), done: false, cows: vec![], elites: true, yard: None, base: None, body: Body::default(), mobs: vec![], land: Land { changed: HashMap::new(), top, seed }, rng: rng.clone() };
            (s.w.x, s.w.y) = s.random_grass();
            s.w.z = s.land.top(s.w.x, s.w.y).0;
            // 真的開場不一定吃飽，一半的世界隨機
            if s.rng.below(2) == 0 { (s.w.hp, s.w.food) = (6 + s.rng.below(15) as i32, 3 + s.rng.below(18) as i32); }
            s.w.clock = s.rng.below(DAY as usize) as u32;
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

    /// 帶著上一場的東西開始
    pub fn packed(mut self) -> Self {
        for (item, most) in [(LOG, 4), (PLANK, 9), (STICK, 5), (COBBLE, 64), (COAL, 6), (INGOT, 3), (DIRT, 20)] {
            self.w.inv[item] = self.rng.below(most + 1) as u32;
        }
        for k in 0..3 {
            let left = 1 + self.rng.below(USES[k] as usize) as u32;
            self.w.own(k, if k == 2 && self.rng.below(2) == 0 { 0 } else { left });
        }
        for (item, goal) in HAD { self.w.goals[goal] = self.w.inv[item] > 0; }
        self
    }

    /// 裝備齊了、有家的開始。kinds 是有幾樣可以蓋
    pub fn settled(mut self, seed: u64, kinds: usize) -> Self {
        for (item, most) in [(LOG, 24), (PLANK, 9), (STICK, 9), (COBBLE, 64), (COAL, 9), (DIRT, 40)] { self.w.inv[item] = self.rng.below(most + 1) as u32; }
        self.w.inv[INGOT] = 12;
        self.w.own(1, USES[1]);
        self.w.own(2, USES[2]);
        self.w.goals = [true; GOALS];
        let r = |rng: &mut Rng, n: usize| rng.below(n) as u32;
        self.w.life = Some(Life { out: AWHILE, meals: r(&mut self.rng, 9), seeds: r(&mut self.rng, 13), ..Default::default() });
        self.yard = Some(Yard::new(seed, kinds));
        self.look();
        self
    }
    /// 換一塊地。None 是回到家那塊
    fn travel(&mut self, new: Option<u64>) {
        let (land, cows) = match new {
            Some(seed) => { let s = Sim::new(seed); (s.land, s.cows) }
            None => match self.base.take() { Some(b) => b, None => (self.land.clone(), std::mem::take(&mut self.cows)) },
        };
        let (old, had) = (std::mem::replace(&mut self.land, land), std::mem::replace(&mut self.cows, cows));
        if new.is_some() && self.base.is_none() { self.base = Some((old, had)); }
        let (x, y) = self.random_grass();
        self.w.moved((x, y, self.land.top(x, y).0));
    }

    fn look(&mut self) {
        let (x, y, z, land) = (self.w.x, self.w.y, self.w.z, &self.land);
        self.w.look(|dx, dy, dz| land.at(x + dx, y + dy, z + dz));
        let foes = self.mobs.iter().map(|m| m.foe).filter(|f| (f.x - x).abs() <= SIGHT && (f.y - y).abs() <= SIGHT && (f.z - z).abs() <= SIGHT / 2).collect();
        self.w.see_foes(foes);
        self.w.see_cows(self.cows.iter().copied()
            .filter(|c| (c.0 - x).abs() <= RADIUS && (c.1 - y).abs() <= RADIUS && (land.top(c.0, c.1).0 - z).abs() <= 1).collect());
        if let Some(y) = &self.yard { y.tell(&mut self.w); }
    }

    /// 重播用的：真正的方塊，和挖掉、放上去的那些
    pub fn block(&self, x: i32, y: i32, z: i32) -> Option<Block> { self.land.at(x, y, z) }
    pub fn changed(&self) -> &HashMap<(i32, i32, i32), Option<Block>> { &self.land.changed }

    /// 怪物過一 tick：出現、曬太陽、走過來、打人。數字照 Java 版的簡單難度
    fn mobs(&mut self) {
        let (px, py, pz, night) = (self.w.x, self.w.y, self.w.z, self.w.night());
        // 整個伺服器上限 70 隻，平均分在玩家四周 128 格內，這塊地大約 3 隻
        if night && self.mobs.len() < 3 && self.rng.below(200) == 0 {
            let (x, y) = (self.rng.below(SIZE) as i32, self.rng.below(SIZE) as i32);
            if (x - px).pow(2) + (y - py).pow(2) >= 24 * 24 && self.land.meadow(x, y) {
                let kind = [Kind::Melee, Kind::Melee, Kind::Archer, Kind::Creeper][self.rng.below(4)];
                self.mobs.push(Mob { foe: Foe { kind, x, y, z: self.land.top(x, y).0 }, hp: 20, step: 0, wait: 0, lost: 100 });
            }
        }
        // 精英怪不分日夜，同時最多一隻。真伺服器上多久來一隻沒有量過，先當平均 5 分鐘
        if self.elites && self.rng.below(6000) == 0 && !self.mobs.iter().any(|m| m.foe.kind == Kind::Elite) {
            let (x, y) = (self.rng.below(SIZE) as i32, self.rng.below(SIZE) as i32);
            if (x - px).pow(2) + (y - py).pow(2) >= 24 * 24 && self.land.meadow(x, y) {
                self.mobs.push(Mob { foe: Foe { kind: Kind::Elite, x, y, z: self.land.top(x, y).0 }, hp: 60, step: 0, wait: 0, lost: 100 });
            }
        }
        let (mut i, mut hurt) = (0, 0);
        while i < self.mobs.len() {
            let Mob { mut foe, mut hp, mut step, mut wait, mut lost } = self.mobs[i];
            let (mut dx, mut dy, dz) = (px - foe.x, py - foe.y, pz - foe.z);
            let far = ((dx * dx + dy * dy + dz * dz) as f32).sqrt();
            // 白天會燒起來，苦力怕和精英怪不會
            if !night && !matches!(foe.kind, Kind::Creeper | Kind::Elite) && self.rng.below(20) == 0 { hp -= 1; }
            // 離玩家 32 格以上、30 秒沒看到人，就慢慢會消失。只算精英怪，其他的天亮就沒了
            if foe.kind == Kind::Elite && far > 32.0 && lost > 600 && self.rng.below(800) == 0 { hp = 0; }
            step -= 1;
            let sees = far <= 35.0 && self.land.sees((foe.x, foe.y, foe.z + 1), (px, py, pz + 1));
            lost = if sees && (matches!(foe.kind, Kind::Melee | Kind::Elite) || far <= 16.0) { 0 } else { lost + 1 };
            let mut go = lost < 100;
            match foe.kind {
                Kind::Melee | Kind::Elite => {
                    wait = (wait - 1).max(0);
                    let hole = (pz + 2..=foe.z).all(|z| self.land.at(px, py, z).is_none()); // 洞沒封，會掉進來
                    if dx.abs() + dy.abs() <= 1 && (dz.abs() <= 1 || foe.z > pz && hole) { go = false; if wait == 0 { hurt += if foe.kind == Kind::Elite { 10 } else { 2 + self.rng.below(2) as i32 }; wait = 20; } }
                }
                Kind::Archer => {
                    wait = (wait - 1).max(0);
                    if sees && far <= 15.0 { go = far > 8.0; if wait == 0 { wait = 60; if self.rng.below(10) < 7 { hurt += 2 + self.rng.below(3) as i32; } } }
                }
                Kind::Creeper => {
                    if sees && far <= 3.0 { wait += 1; go = false; } else if far > 7.0 || !sees { wait = (wait - 1).max(0); } else if wait > 0 { wait += 1; }
                    if wait >= 30 {
                        let near = (1.0 - far / 6.0).max(0.0);
                        let full = (near * near + near) * 21.0 + 1.0;
                        if sees { hurt += (full / 2.0 + 1.0).min(full) as i32; }
                        hp = 0;
                    }
                }
            }
            if lost >= 100 && step <= 0 && self.rng.below(20) == 0 { // 沒有目標就隨便走走
                let d = DIRS[self.rng.below(4)];
                (step, dx, dy, go) = (0, d.0, d.1, true);
            }
            if go && step <= 0 {
                step = match foe.kind { Kind::Melee => 9, Kind::Elite => 6, _ => 7 };
                // 往比較遠的那個方向先走，擋住就換另一個
                let (a, b) = ((dx.signum(), 0), (0, dy.signum()));
                for (mx, my) in if dx.abs() >= dy.abs() { [a, b] } else { [b, a] } {
                    let (x, y) = (foe.x + mx, foe.y + my);
                    if (mx, my) == (0, 0) || (x, y) == (px, py) || self.mobs.iter().any(|m| (m.foe.x, m.foe.y) == (x, y)) { continue; }
                    if let Some(z) = self.land.stand(x, y, foe.z) { (foe.x, foe.y, foe.z) = (x, y, z); break; }
                }
            }
            if hp <= 0 { self.mobs.swap_remove(i); continue; }
            self.mobs[i] = Mob { foe, hp, step, wait, lost };
            i += 1;
        }
        if hurt > 0 { self.w.hp -= hurt; self.body.tired += HIT; }
    }

    fn reach(&mut self, g: usize) -> f32 {
        if self.w.goals[g] { 0.0 } else { self.w.goals[g] = true; 1.0 }
    }

    /// 在自己這根柱子的高度 z 放一塊，先用土
    fn fill(&mut self, a: usize, z: i32) {
        self.w.put(a);
        let (item, b) = if self.w.inv[DIRT] > 0 { (DIRT, Block::Dirt) } else { (COBBLE, Block::Wall) };
        self.w.inv[item] -= 1;
        self.land.changed.insert((self.w.x, self.w.y, z), Some(b));
    }

    fn make(&mut self, k: usize) { self.w.own(k, self.w.left[k] + USES[k]); }

    /// 拿到方塊掉的東西
    fn take(&mut self, b: Block) -> f32 {
        self.body.tired += DIG;
        let pick = self.w.pick(b);
        if b == Block::Stone && pick.is_none() { return 0.0; } // 用手挖石頭，什麼都不會掉
        self.w.wear(pick, 1);
        let (item, goal) = match b {
            Block::Tree => (LOG, 0), Block::Stone => (COBBLE, 5), Block::Coal => (COAL, 7),
            Block::Iron => (ORE, 9), Block::Diamond => (DIAMOND, 12),
            Block::Dirt => { self.w.inv[DIRT] += 1; return 0.0; }
            _ => return 0.0,
        };
        self.w.inv[item] += 1;
        self.reach(goal)
    }

    /// 走一步，回傳獎勵：每個里程碑第一次達成 +1，血量每增減 1 點 ±0.1。
    pub fn step(&mut self, a: usize) -> f32 {
        debug_assert!(!self.done && self.w.legal() >> a & 1 == 1);
        let hp0 = self.w.hp;
        let mut ticks = self.w.ticks(a);
        let (fx, fy) = self.w.front();
        let (x, y, z) = (self.w.x, self.w.y, self.w.z);
        let foe = a == 4 && self.w.foe_at(fx, fy);
        let i = &mut self.w.inv;
        let r = match a {
            0..=3 => {
                self.w.dir = a;
                let (nx, ny) = self.w.front();
                if self.w.free(nx, ny) { (self.w.x, self.w.y, self.w.z) = (nx, ny, self.w.from(nx, ny, z).unwrap().1); }
                if self.w.z > z { self.body.tired += JUMP; }
                0.0
            }
            4 if foe => {
                // 沒有劍，用最好的鎬打；打中會退一格
                let k = self.w.best();
                self.w.wear(k, 2);
                let hit = k.map_or(1, |k| k as i32 + 2);
                let m = self.mobs.iter_mut().find(|m| (m.foe.x, m.foe.y) == (fx, fy) && (m.foe.z - z).abs() <= 1).unwrap();
                m.hp -= hit;
                let (bx, by) = (2 * fx - x, 2 * fy - y);
                if let Some(bz) = self.land.stand(bx, by, m.foe.z) { (m.foe.x, m.foe.y, m.foe.z) = (bx, by, bz); }
                self.body.tired += HIT;
                0.0
            }
            4 => if let Some(c) = self.cows.iter().position(|&c| c == (fx, fy) && self.w.cows.contains(&c)) {
                // 差不多兩塊生肉，真的吃要飽食 17 以下，這裡先算吃了
                self.w.food = (self.w.food + 6).min(20);
                self.body.full = (self.body.full + 3.6).min(self.w.food as f32);
                self.body.tired += HIT * 3.0;
                let k = self.w.best();
                self.w.wear(k, 6); // 大約打三下
                let p = self.random_grass();
                self.cows[c] = p;
                self.reach(13)
            } else {
                let b = self.w.at(fx, fy);
                let up = if self.land.at(fx, fy, z + 1) == Some(b) { 1 } else { 0 }; // 先挖頭的高度
                self.land.changed.insert((fx, fy, z + up), None);
                if b == Block::Tree && self.yard.is_some() { // 有斧頭，整棵砍完
                    for h in z - 1..z + TRUNK { if self.land.at(fx, fy, h) == Some(b) { self.land.changed.insert((fx, fy, h), None); self.w.inv[LOG] += 1; ticks += 35; } }
                }
                self.take(b)
            },
            5 => { i[LOG] -= 1; i[PLANK] += 4; self.reach(1) }
            6 => { i[PLANK] -= 2; i[STICK] += 4; self.reach(2) }
            8 => { i[PLANK] -= 3; i[STICK] -= 2; self.make(0); self.reach(4) }
            9 => { i[COBBLE] -= 3; i[STICK] -= 2; self.make(1); self.reach(6) }
            7 | 10 => {
                let (n, item, b, goal) = if a == 7 { (4, PLANK, Block::Table, 3) } else { (8, COBBLE, Block::Furnace, 8) };
                i[item] -= n;
                self.land.changed.insert((fx, fy, self.w.from(fx, fy, z).unwrap().1), Some(b));
                self.reach(goal)
            }
            11 => { i[ORE] -= 1; i[COAL] -= 1; i[INGOT] += 1; self.reach(10) }
            12 => { i[INGOT] -= 3; i[STICK] -= 2; self.make(2); self.reach(11) }
            DOWN => {
                self.w.mouth.get_or_insert(z);
                self.land.changed.insert((x, y, z - 1), None);
                self.w.z -= 1;
                self.take(self.w.floor.unwrap())
            }
            CAP => { self.fill(CAP, z + 2); 0.0 }
            WAIT => 0.0,
            VISIT.. => {
                let far = self.w.life.unwrap().far;
                let (r, n) = self.yard.as_mut().unwrap().act(a, &mut self.w);
                ticks = n;
                let now = self.w.life.unwrap().far;
                if now < far || a == VISIT && self.w.mouth.is_some() { self.travel(None); } else if now / 40 != far / 40 { let seed = self.rng.next(); self.travel(Some(seed)); }
                r
            }
            _ => match self.w.roof {
                Some(b) => { self.land.changed.insert((x, y, z + 2), None); self.take(b) } // 頭頂有東西就先挖掉
                None => { self.body.tired += JUMP; self.fill(UP, z); self.w.z += 1; 0.0 }
            },
        };
        self.w.steps += 1;
        if let Some(l) = self.w.life.as_mut().filter(|l| l.stay > 0 && a != VISIT) { (l.stay, l.out) = (0, 0); }
        self.pass(ticks);
        let dead = self.reflex();
        // 牛平均 100 tick 走一格
        for c in 0..self.cows.len() { for _ in 0..(ticks + 6) / 12 {
            if self.rng.below(8) > 0 { continue; }
            let d = DIRS[self.rng.below(4)];
            let (nx, ny) = (self.cows[c].0 + d.0, self.cows[c].1 + d.1);
            if self.land.meadow(nx, ny) && !self.cows.contains(&(nx, ny)) && (nx, ny) != (self.w.x, self.w.y) { self.cows[c] = (nx, ny); }
        } }
        self.look();
        self.done = self.w.hp <= 0 || self.w.ticks >= MAX_TICKS;
        r + 0.1 * (self.w.hp - hp0) as f32 - dead
    }
    /// 時間過 n tick
    fn pass(&mut self, n: u32) {
        self.w.ticks += n;
        for _ in 0..n {
            self.w.clock = (self.w.clock + 1) % DAY;
            self.body.tick(&mut self.w.hp, &mut self.w.food);
            let (Some(y), Some(l)) = (&mut self.yard, &mut self.w.life) else { self.mobs(); continue };
            l.out += 1;
            let (hurt, flee) = y.danger(l);
            self.w.hp -= hurt;
            if hurt > 0 { self.body.tired += HIT; }
            if flee { l.far = 0; self.travel(None); }
        }
    }
    /// 裝備齊了以後 bot 自己會做、不用 AI 選的：餓了就吃，夠飽就補血到九成。回傳死掉要扣幾分
    fn reflex(&mut self) -> f32 {
        if self.yard.is_none() { return 0.0; }
        for _ in 0..200 {
            if self.w.hp <= 0 { return crate::life::CARE[1]; }
            let l = self.w.life.as_mut().unwrap();
            if self.w.food <= 17 && l.meals > 0 {
                l.meals -= 1;
                self.w.food = (self.w.food + 5).min(20);
                self.body.full = (self.body.full + 6.0).min(self.w.food as f32);
                self.pass(32);
            } else if self.w.food >= 18 && self.w.hp < 18 && self.w.ticks < MAX_TICKS { self.pass(80); } else { break; }
        }
        0.0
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
        s.elites = false;
        (s.w.hp, s.w.food, s.w.clock) = (20, 20, 0);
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
        assert!(!s.w.can_mine(Block::Stone), "空手拿不到鵝卵石");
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
        s.w.inv[DIRT] = 0;
        assert!(!can(&s, UP), "沒有東西墊不起來");
        s.w.own(0, 59);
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
        s.w.own(0, 59);
        for _ in 0..12 { s.step(DOWN); }
        (s.w.inv[COBBLE], s.w.inv[DIRT]) = (64, 0);
        for z in 55..60 { for (x, y) in [(18, 20), (22, 20), (20, 18), (20, 22)] { put(&mut s, x, y, z, Some(Block::Water)); } }
        put(&mut s, 20, 20, 60, Some(Block::Water));
        for _ in 0..8 { crate::ppo::run(&mut s, 5, |_, _, _| {}); }
        assert_eq!(s.w.mouth, None, "還在洞裡，高度 {}", s.w.z);
    }

    /// 晚上怪物靠近：躲進地下、封住頭頂，之後打不到；沒躲就會受傷
    #[test]
    fn hides_from_monsters() {
        for hide in [true, false] { for kind in [Kind::Melee, Kind::Archer, Kind::Creeper] {
            let mut s = flat();
            s.w.clock = 14000;
            s.mobs.push(Mob { foe: Foe { kind, x: 36, y: 20, z: 64 }, hp: 20, step: 0, wait: 0, lost: 0 });
            s.look();
            while hide && !s.w.sealed() {
                let a = crate::task::guard(&s.w, s.w.legal()).expect("要躲");
                s.step(a);
                s.mobs.truncate(1); // 只看這一隻
            }
            let hp = s.w.hp;
            for _ in 0..900 { s.mobs(); s.mobs.truncate(1); }
            assert_eq!(s.w.hp == hp, hide, "{kind:?} 躲 {hide}：血 {hp} 變 {}", s.w.hp);
            assert!(!hide || hp >= 14, "{kind:?} 躲好之前就剩 {hp}");
        } }
    }

    /// 躲好之後看不到怪物，不代表牠走了：真伺服器上就是這樣太早出洞才死的
    #[test]
    fn stays_hidden_after_losing_sight() {
        use crate::task::{guard, next, Near, COW};
        let mut s = flat();
        s.mobs.push(Mob { foe: Foe { kind: Kind::Melee, x: 36, y: 20, z: 64 }, hp: 20, step: 0, wait: 0, lost: 0 });
        s.look();
        while !s.w.covered() {
            let a = guard(&s.w, s.w.legal()).expect("要躲");
            if a == CAP { s.mobs.clear(); s.look(); } // 洞還沒封就看不到了，也要封
            assert_eq!(guard(&s.w, s.w.legal()), Some(a));
            s.step(a);
        }
        let from = s.w.ticks;
        let food = |w: &World| next(w, &Near::new(w), w.legal(), COW).unwrap().0;
        while food(&s.w) == WAIT { s.step(WAIT); }
        assert!((WARY - 40..WARY + 40).contains(&(s.w.ticks - from)), "等了 {} tick", s.w.ticks - from);
        assert_eq!(food(&s.w), UP, "沒事了就出去");
        s.step(UP);
        assert_eq!(guard(&s.w, s.w.legal()), None, "開了洞也不會又封起來");
    }

    /// 怪物在 11 到 16 格外：開洞會馬上又要封，所以要繼續等
    #[test]
    fn never_opens_and_closes_the_lid() {
        use crate::task::{guard, next, Near, COW};
        let mut s = flat();
        let far = Foe { kind: Kind::Melee, x: 33, y: 20, z: 64 };
        s.w.see_foes(vec![far]);
        while !s.w.sealed() { let a = guard(&s.w, s.w.legal()).unwrap(); s.step(a); s.w.see_foes(vec![far]); }
        assert_eq!(next(&s.w, &Near::new(&s.w), s.w.legal(), COW), Some((WAIT, false)));
    }

    /// 精英怪白天也在，兩下就死；封好洞牠就打不到
    #[test]
    fn elites_hit_hard_by_day() {
        for hide in [true, false] {
            let mut s = flat();
            if hide {
                for _ in 0..3 { s.step(DOWN); }
                s.step(CAP);
                assert!(s.w.sealed());
            }
            s.mobs.push(Mob { foe: Foe { kind: Kind::Elite, x: 30, y: 20, z: 64 }, hp: 60, step: 0, wait: 0, lost: 0 });
            for _ in 0..200 { s.mobs(); }
            assert!(s.mobs.len() == 1, "白天不會燒死");
            assert_eq!(s.w.hp > 0, hide, "血 {}", s.w.hp);
        }
    }

    /// 沒有邊界：搬圖之後，看過的地方跟自己的相對位置不變
    #[test]
    fn map_follows_the_player() {
        let mut w = World::sized(96);
        w.x = 60;
        w.look(|x, _, z| (z < 0 || (x, z) == (2, 0)).then_some(Block::Stone));
        w.mine.push((61, 48, 5));
        assert_eq!((w.at(62, 48), w.follow()), (Block::Stone, (0, 0)), "還不用搬");
        w.x = 73;
        assert_eq!((w.follow(), w.x, w.y), ((25, 0), 48, 48));
        // 一次走出整張圖也搬得回來
        let mut v = w.clone();
        v.x = 48 + 60;
        assert_eq!((v.index(v.x, v.y), v.follow(), v.x), (None, (60, 0), 48));
        assert_eq!((w.at(37, 48), w.age(37, 48), w.age(90, 48), w.mine[0]), (Block::Stone, Some(0), None, (36, 48, 5)));
    }

    /// 走一整場不會餓；飽食 0 每 4 秒扣 1 點，剩 10 點就停；飽食 18 以上才回血，回血會變餓
    #[test]
    fn hunger_like_java() {
        let mut s = flat();
        while !s.done { s.w.clock = 0; s.step(0); }
        assert_eq!((s.w.hp, s.w.food), (20, 20), "走路不耗飽食");

        let after = |hp, food, ticks| {
            let (mut b, mut hp, mut food) = (Body { full: 0.0, tired: 0.0, wait: 0 }, hp, food);
            for _ in 0..ticks { b.tick(&mut hp, &mut food); }
            (hp, food)
        };
        assert_eq!(after(20, 0, 400), (15, 0));
        assert_eq!(after(20, 0, 4000), (10, 0));
        assert_eq!(after(12, 17, 4000), (12, 17));
        assert_eq!(after(12, 20, 4000), (15, 16), "回 3 點血用掉 4 點飽食");
    }

    /// 挖掘時間跟 Java 版一樣（扣掉 9 tick 的準備）：石頭用木鎬 1.15 秒、鐵鎬 0.4 秒，土用手 0.9 秒
    #[test]
    fn digging_takes_time() {
        let mut w = flat().w;
        assert_eq!(w.dig(Block::Dirt) - 9, 18);
        w.own(0, 59);
        assert_eq!(w.dig(Block::Stone) - 9, 22);
        w.own(2, 250);
        assert_eq!(w.dig(Block::Stone) - 9, 7);
        w.z = -10;
        assert_eq!(w.dig(Block::Diamond) - 9, 22);
        w.left = [0; 3];
        assert_eq!(w.dig(Block::Stone) - 9, 300, "用手挖深板岩要 15 秒");
    }

    /// 鐵鎬挖 250 塊就壞，壞了換石鎬；石鎬可以多帶一把；全壞了用手還挖得開，但什麼都不會掉
    #[test]
    fn pickaxes_break() {
        let mut s = flat();
        (s.w.inv[COBBLE], s.w.inv[STICK]) = (9, 9);
        put(&mut s, 21, 20, 64, Some(Block::Table));
        for more in [true, true, false] {
            assert_eq!(can(&s, 9), more, "已經有 {} 把", s.w.inv[STONE_PICK]);
            if more { s.step(9); }
        }
        s.w.own(2, 250);
        for n in 0..250 + 131 * 2 {
            assert_eq!(s.w.left, [0, 262 - n.max(250) as u32 + 250, 250 - n.min(250) as u32]);
            put(&mut s, 20, 19, 64, Some(Block::Stone));
            s.step(4);
        }
        assert_eq!((s.w.left, s.w.inv[STONE_PICK], s.w.inv[IRON_PICK]), ([0; 3], 0, 0));
        put(&mut s, 20, 19, 64, Some(Block::Stone));
        put(&mut s, 20, 20, 66, Some(Block::Stone));
        let had = s.w.inv;
        s.step(UP);
        s.step(4);
        assert!(s.w.roof.is_none() && s.w.free(20, 19) && s.w.inv == had);
        s.w.own(0, 59);
        for b in [Block::Dirt, Block::Tree] { put(&mut s, 20, 19, 64, Some(b)); s.step(4); }
        assert_eq!(s.w.left[0], 59, "土和木頭用手");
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
