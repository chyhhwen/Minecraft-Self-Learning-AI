//! 迷你世界：俯視的 2D 格子，合成配方照 Java 版。
//! 刻意簡化：沒有高度、工具不會壞、挖一下就掉、燒製不用等、沒有怪物和日夜。
use crate::rng::Rng;

pub const SIZE: usize = 48;
pub const RADIUS: i32 = 4;
pub const VIEW: usize = (2 * RADIUS + 1) as usize;
pub const MAX_STEPS: u32 = 1500;
const COWS: usize = 14;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Block { Grass, Tree, Water, Stone, Coal, Iron, Diamond, Table, Furnace, Path }
/// 視野裡每格的種類：10 種方塊 + 牛
pub const KINDS: usize = 11;

pub const ACTIONS: usize = 13;
pub const ACTION_NAMES: [&str; ACTIONS] = [
    "往上", "往下", "往左", "往右", "挖／攻擊", "合成木板", "合成木棒", "放工作台",
    "合成木鎬", "合成石鎬", "放熔爐", "燒鐵錠", "合成鐵鎬",
];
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

pub const CELLS: usize = VIEW * VIEW * KINDS;
/// 視野 + 面向 + 物品數量 + 有沒有物品 + 達成過的里程碑 + 血、飽食、時間
pub const INPUTS: usize = CELLS + 4 + ITEMS * 2 + GOALS + 3;
pub type Obs = Vec<(u16, f32)>;

#[derive(Clone)]
pub struct World {
    pub map: Vec<Block>,
    pub x: i32, pub y: i32, pub dir: usize,
    pub hp: i32, pub food: i32, pub steps: u32,
    pub inv: [u32; ITEMS],
    pub goals: [bool; GOALS],
    pub cows: Vec<(i32, i32)>,
    pub done: bool,
    rng: Rng,
}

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

impl World {
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        loop {
            let (rock, wet, wood) = (noise(&mut rng, 10), noise(&mut rng, 8), noise(&mut rng, 6));
            let mut map = vec![Block::Grass; SIZE * SIZE];
            for i in 0..map.len() {
                let r = rng.f32();
                map[i] = if rock[i] > 0.56 {
                    if rock[i] > 0.68 && r < 0.02 { Block::Diamond }
                    else if r < 0.07 { Block::Iron }
                    else if r < 0.14 { Block::Coal }
                    else { Block::Stone }
                } else if wet[i] > 0.74 { Block::Water }
                else if r < if wood[i] > 0.55 { 0.25 } else { 0.02 } { Block::Tree }
                else { Block::Grass };
            }
            let count = |b| map.iter().filter(|&&m| m == b).count();
            if count(Block::Tree) < 15 || count(Block::Iron) < 8 || count(Block::Coal) < 8
                || count(Block::Diamond) < 2 || count(Block::Grass) < 500 { continue; }
            let mut w = World {
                map, x: 0, y: 0, dir: 1, hp: 20, food: 20, steps: 0, inv: [0; ITEMS],
                goals: [false; GOALS], cows: vec![], done: false, rng: rng.clone(),
            };
            (w.x, w.y) = w.random_grass();
            for _ in 0..COWS { let p = w.random_grass(); w.cows.push(p); }
            return w;
        }
    }

    /// 四周都過不去的空世界，玩家在正中間。給 bot 把真遊戲看到的東西填進來
    pub fn blank() -> Self {
        let c = SIZE as i32 / 2;
        World {
            map: vec![Block::Water; SIZE * SIZE], x: c, y: c, dir: 1, hp: 20, food: 20, steps: 0, inv: [0; ITEMS],
            goals: [false; GOALS], cows: vec![], done: false, rng: Rng::new(0),
        }
    }

    fn random_grass(&mut self) -> (i32, i32) {
        loop {
            let (x, y) = (self.rng.below(SIZE) as i32, self.rng.below(SIZE) as i32);
            if self.at(x, y) == Block::Grass && (x, y) != (self.x, self.y)
                && !self.cows.contains(&(x, y)) { return (x, y); }
        }
    }
    /// 世界外面當成水，走不過去
    pub fn at(&self, x: i32, y: i32) -> Block {
        if x < 0 || y < 0 || x >= SIZE as i32 || y >= SIZE as i32 { return Block::Water; }
        self.map[y as usize * SIZE + x as usize]
    }
    pub fn set(&mut self, x: i32, y: i32, b: Block) { self.map[y as usize * SIZE + x as usize] = b; }
    /// 走得進去，也放得下東西
    pub fn free(&self, x: i32, y: i32) -> bool {
        matches!(self.at(x, y), Block::Grass | Block::Path) && !self.cows.contains(&(x, y))
    }
    pub fn front(&self) -> (i32, i32) { (self.x + DIRS[self.dir].0, self.y + DIRS[self.dir].1) }
    fn near(&self, b: Block) -> bool {
        (-RADIUS..=RADIUS).any(|dy| (-RADIUS..=RADIUS).any(|dx| self.at(self.x + dx, self.y + dy) == b))
    }
    fn can_mine(&self, b: Block) -> bool {
        let tier = if self.inv[IRON_PICK] > 0 { 3 } else if self.inv[STONE_PICK] > 0 { 2 }
            else if self.inv[WOOD_PICK] > 0 { 1 } else { 0 };
        match b {
            Block::Tree => true,
            Block::Stone | Block::Coal => tier >= 1,
            Block::Iron => tier >= 2,
            Block::Diamond => tier >= 3,
            _ => false,
        }
    }

    /// 現在能做的動作，等同西洋棋的「合法走法」。移動永遠可以（撞牆就只轉向）。
    pub fn legal(&self) -> u16 {
        let i = &self.inv;
        let (fx, fy) = self.front();
        let table = self.near(Block::Table);
        let ok = [
            true, true, true, true,
            self.cows.contains(&(fx, fy)) || self.can_mine(self.at(fx, fy)),
            i[LOG] >= 1,
            i[PLANK] >= 2,
            i[PLANK] >= 4 && self.free(fx, fy),
            table && i[PLANK] >= 3 && i[STICK] >= 2 && i[WOOD_PICK] == 0,
            table && i[COBBLE] >= 3 && i[STICK] >= 2 && i[STONE_PICK] == 0,
            table && i[COBBLE] >= 8 && self.free(fx, fy),
            self.near(Block::Furnace) && i[ORE] >= 1 && i[COAL] >= 1,
            table && i[INGOT] >= 3 && i[STICK] >= 2 && i[IRON_PICK] == 0,
        ];
        ok.iter().enumerate().fold(0, |m, (k, &b)| m | (b as u16) << k)
    }

    fn reach(&mut self, g: usize) -> f32 {
        if self.goals[g] { 0.0 } else { self.goals[g] = true; 1.0 }
    }

    /// 走一步，回傳獎勵：每個里程碑第一次達成 +1，血量每增減 1 點 ±0.1。
    pub fn step(&mut self, a: usize) -> f32 {
        debug_assert!(!self.done && self.legal() >> a & 1 == 1);
        let hp0 = self.hp;
        let (fx, fy) = self.front();
        let mut r = 0.0;
        match a {
            0..=3 => {
                self.dir = a;
                let (nx, ny) = self.front();
                if self.free(nx, ny) { self.x = nx; self.y = ny; }
            }
            4 => {
                if let Some(c) = self.cows.iter().position(|&c| c == (fx, fy)) {
                    self.food = (self.food + 6).min(20);
                    r += self.reach(13);
                    let p = self.random_grass();
                    self.cows[c] = p;
                } else {
                    let (item, goal, left) = match self.at(fx, fy) {
                        Block::Tree => (LOG, 0, Block::Grass),
                        Block::Stone => (COBBLE, 5, Block::Path),
                        Block::Coal => (COAL, 7, Block::Path),
                        Block::Iron => (ORE, 9, Block::Path),
                        _ => (DIAMOND, 12, Block::Path),
                    };
                    self.inv[item] += 1;
                    self.set(fx, fy, left);
                    r += self.reach(goal);
                }
            }
            5 => { self.inv[LOG] -= 1; self.inv[PLANK] += 4; r += self.reach(1); }
            6 => { self.inv[PLANK] -= 2; self.inv[STICK] += 4; r += self.reach(2); }
            7 => { self.inv[PLANK] -= 4; self.set(fx, fy, Block::Table); r += self.reach(3); }
            8 => { self.inv[PLANK] -= 3; self.inv[STICK] -= 2; self.inv[WOOD_PICK] = 1; r += self.reach(4); }
            9 => { self.inv[COBBLE] -= 3; self.inv[STICK] -= 2; self.inv[STONE_PICK] = 1; r += self.reach(6); }
            10 => { self.inv[COBBLE] -= 8; self.set(fx, fy, Block::Furnace); r += self.reach(8); }
            11 => { self.inv[ORE] -= 1; self.inv[COAL] -= 1; self.inv[INGOT] += 1; r += self.reach(10); }
            _ => { self.inv[INGOT] -= 3; self.inv[STICK] -= 2; self.inv[IRON_PICK] = 1; r += self.reach(11); }
        }
        self.steps += 1;
        if self.steps % 30 == 0 { self.food = (self.food - 1).max(0); }
        if self.steps % 10 == 0 {
            if self.food == 0 { self.hp -= 1; }
            else if self.food >= 18 && self.hp < 20 { self.hp += 1; }
        }
        for c in 0..self.cows.len() {
            if self.rng.below(8) == 0 {
                let d = DIRS[self.rng.below(4)];
                let (nx, ny) = (self.cows[c].0 + d.0, self.cows[c].1 + d.1);
                if self.at(nx, ny) == Block::Grass && self.free(nx, ny) && (nx, ny) != (self.x, self.y) {
                    self.cows[c] = (nx, ny);
                }
            }
        }
        self.done = self.hp <= 0 || self.steps >= MAX_STEPS;
        r + 0.1 * (self.hp - hp0) as f32
    }

    /// AI 看得到的東西。只給周圍 9×9，不給整張地圖。
    pub fn observe(&self, o: &mut Obs) {
        o.clear();
        let mut cell = 0;
        for dy in -RADIUS..=RADIUS {
            for dx in -RADIUS..=RADIUS {
                let (x, y) = (self.x + dx, self.y + dy);
                let k = if self.cows.contains(&(x, y)) { 10 } else { self.at(x, y) as usize };
                o.push(((cell * KINDS + k) as u16, 1.0));
                cell += 1;
            }
        }
        let mut p = CELLS;
        o.push(((p + self.dir) as u16, 1.0));
        p += 4;
        for &n in &self.inv {
            if n > 0 {
                o.push((p as u16, (n as f32 / 8.0).min(2.0)));
                o.push((p as u16 + 1, 1.0));
            }
            p += 2;
        }
        for &g in &self.goals { if g { o.push((p as u16, 1.0)); } p += 1; }
        o.push((p as u16, self.hp as f32 / 20.0));
        o.push((p as u16 + 1, self.food as f32 / 20.0));
        o.push((p as u16 + 2, self.steps as f32 / MAX_STEPS as f32));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一片草地，玩家在中間面向上方，沒有牛
    fn flat() -> World {
        let mut w = World::new(1);
        w.map.fill(Block::Grass);
        w.cows.clear();
        (w.x, w.y, w.dir) = (20, 20, 0);
        w
    }
    fn can(w: &World, a: usize) -> bool { w.legal() >> a & 1 == 1 }

    #[test]
    fn full_tech_tree() {
        let mut w = flat();
        let mut got = 0.0;
        for _ in 0..3 { w.set(20, 19, Block::Tree); got += w.step(4); }
        for _ in 0..3 { got += w.step(5); }
        got += w.step(6); got += w.step(6);
        assert!(!can(&w, 8), "沒有工作台不能做木鎬");
        got += w.step(7);
        w.dir = 1;
        w.set(20, 21, Block::Stone);
        assert!(!can(&w, 4), "空手挖不了石頭");
        got += w.step(8);
        for _ in 0..11 { w.set(20, 21, Block::Stone); got += w.step(4); }
        w.set(20, 21, Block::Iron);
        assert!(!can(&w, 4), "木鎬挖不了鐵");
        got += w.step(9);
        for _ in 0..3 { w.set(20, 21, Block::Iron); got += w.step(4); w.set(20, 21, Block::Coal); got += w.step(4); }
        w.set(20, 21, Block::Diamond);
        assert!(!can(&w, 4), "石鎬挖不了鑽石");
        w.dir = 2;
        got += w.step(10);
        for _ in 0..3 { got += w.step(11); }
        got += w.step(12);
        w.dir = 1;
        got += w.step(4);
        w.cows.push((20, 21));
        got += w.step(4);
        assert!(w.goals.iter().all(|&g| g));
        assert!((got - GOALS as f32).abs() < 1e-4, "{got}");
    }

    #[test]
    fn starving_kills() {
        let mut w = flat();
        while !w.done { w.step(0); }
        assert!(w.hp <= 0 && w.steps < MAX_STEPS);
    }

    #[test]
    fn same_seed_same_world_and_obs_in_range() {
        let (mut a, mut b) = (World::new(7), World::new(7));
        let mut rng = Rng::new(3);
        let mut o = vec![];
        while !a.done {
            let m = a.legal();
            let act = loop { let k = rng.below(ACTIONS); if m >> k & 1 == 1 { break k; } };
            assert_eq!(a.step(act), b.step(act));
            a.observe(&mut o);
            assert!(o.iter().all(|&(i, _)| (i as usize) < INPUTS));
            assert!(a.food >= 0 && a.at(a.x, a.y) != Block::Stone);
        }
        assert!(b.done && a.map == b.map && a.cows == b.cows);
    }
}
