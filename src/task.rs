//! 任務：AI 選「去找鐵」，這裡把它拆成一個一個動作。
//! 迷你世界和 `bot/` 都用這一份，所以真遊戲裡做的跟訓練時一樣。
use crate::{life::{Life, LEG, TREK}, world::*};

pub const TASKS: usize = 14;
pub const TASK_NAMES: [&str; TASKS] = [
    "找樹", "找石頭", "找煤", "找鐵礦", "找鑽石", "找食物", "做木鎬", "做石鎬", "燒鐵錠", "做鐵鎬",
    "回家加蓋", "顧田", "挖岩漿", "探險",
];
/// 裝備齊了才能選的四個任務從這裡開始
pub const AFTER: usize = 10;
/// 裝備齊了就不用再做的：煤、鐵、鑽石都在地底，鎬快用完時會另外補
const DONE: u16 = 0b11_1101_1100;
/// 一個任務最多做幾步。找不到就停下來，讓 AI 重新選
pub const LIMIT: u32 = 40;
/// 探險一次走 5 段就重新想，其他的照上面
pub fn limit(t: usize) -> u32 { if t == TASKS - 1 { (TREK / LEG) as u32 } else { LIMIT } }
/// 看過超過這麼多步的地方，牛可能又走回來了，值得再去看一次
const OLD: u32 = 100;

/// 找得到的東西，排在前面的 6 種剛好是前 6 個任務要找的
const NEAR: usize = 11;
const TREE: usize = 0; const COAL_ORE: usize = 2; const IRON_ORE: usize = 3; pub const GEM: usize = 4; pub const COW: usize = 5; const TABLE: usize = 6; const FURNACE: usize = 7;
const UNSEEN: usize = 8; const ODD: usize = 9; const STALE: usize = 10;

/// 要找的方塊，和附近沒有的話要往下挖到多深。樹不用挖，石頭一直挖就有；礦照 Java 版的分布，鑽石再下去岩漿太多
const DEEP: [i32; 5] = [i32::MAX, i32::MIN, 50, 16, -50];
const FIND: [Block; 5] = [Block::Tree, Block::Stone, Block::Coal, Block::Iron, Block::Diamond];

/// 每種東西最近的多遠、物品數量、達成過的里程碑、血、飽食、時間、高度、離地面多深、幾點、怪物多近、有沒有封住、三種鎬各還能用幾次
pub const INPUTS: usize = NEAR * 2 + ITEMS * 2 + GOALS + 13 + Life::INPUTS;
pub type Obs = Vec<(u16, f32)>;

/// 從現在的位置，走到每一種東西最近的那個要幾步、第一步往哪邊。
/// 只用看過的地方算；游泳一格算四步，所以有路就先走路；擋路的可以挖過去，算三步，用手挖石頭算十五步。不知道長怎樣的格子也算一種東西：探索就是往那裡走
/// 後面那個是最近的各在哪一格
pub struct Near([Option<(u32, usize)>; NEAR], [(i32, i32); NEAR]);

impl Near {
    pub fn new(w: &World) -> Self { Self::until(w, NEAR) }
    /// 只給任務 t 用的：要找的東西一找到就停，比較快
    pub fn of(w: &World, t: usize) -> Self { Self::until(w, if t <= COW { t } else { NEAR }) }
    fn until(w: &World, stop: usize) -> Self {
        let (mut near, mut spot) = ([None; NEAR], [(0, 0); NEAR]);
        let mut been = vec![false; w.area()];
        // 每一格最多花 15，所以排十六排輪流用就會照遠近走
        let mut rows: [Vec<(i32, i32, i32, usize)>; 16] = Default::default();
        let mut cost = 0;
        rows[0].push((w.x, w.y, w.z, 4));
        while rows.iter().any(|r| !r.is_empty()) {
            for (x, y, from, first) in std::mem::take(&mut rows[cost as usize % 16]) {
                if w.index(x, y).is_none_or(|i| std::mem::replace(&mut been[i], true)) { continue; }
                let mut z = from;
                if let Some(s) = w.swims(x, y, from).filter(|_| cost > 0) {
                    if w.cows.contains(&(x, y)) || w.foe_at(x, y) { continue; }
                    z = s;
                } else if cost > 0 {
                    let Some((b, to)) = w.from(x, y, from) else {
                        // 從沒看過，或是從差很多的高度看過，不知道從這裡看是什麼
                        let k = if w.age(x, y).is_none() { UNSEEN } else { ODD };
                        if near[k].is_none() && !w.skip(x, y) { (near[k], spot[k]) = (Some((cost, first)), (x, y)); }
                        continue;
                    };
                    let (cow, age) = (w.cows.contains(&(x, y)), w.age(x, y));
                    let what = match b {
                        _ if cow => Some(COW),
                        Block::Tree => Some(TREE), Block::Stone => Some(1), Block::Coal => Some(2),
                        Block::Iron => Some(3), Block::Diamond => Some(4),
                        Block::Table => Some(TABLE), Block::Furnace => Some(FURNACE),
                        _ if age.is_some_and(|a| a > OLD) && !w.skip(x, y) => Some(STALE),
                        _ => None,
                    };
                    if let Some(k) = what {
                        if near[k].is_none() { (near[k], spot[k]) = (Some((cost, first)), (x, y)); }
                        if k == stop { return Near(near, spot); }
                    }
                    if cow || !matches!(b, Block::Grass | Block::Path) && !w.can_dig(b) { continue; }
                    z = to;
                }
                for (d, (dx, dy)) in DIRS.into_iter().enumerate() {
                    let (x, y) = (x + dx, y + dy);
                    if w.index(x, y).is_none_or(|i| been[i]) { continue; }
                    let more = if w.swims(x, y, z).is_some() { 4 } else { match w.from(x, y, z) { Some((b, _)) if w.can_mine(b) => 3, Some((b, _)) if w.can_dig(b) => 15, _ => 1 } };
                    rows[(cost + more) as usize % 16].push((x, y, z, if cost == 0 { d } else { first }));
                }
            }
            cost += 1;
        }
        Near(near, spot)
    }

    /// 往那種東西走的下一個動作：前面是空的就走過去，擋著就先面向它再挖
    fn go(&self, w: &World, what: usize) -> Option<usize> {
        let (_, d) = self.0[what]?;
        let (x, y) = (w.x + DIRS[d].0, w.y + DIRS[d].1);
        Some(if w.dir == d && !w.free(x, y) && w.swims(x, y, w.z).is_none() { 4 } else { d })
    }
    /// 在洞裡往最近的不知道的地方挖。在地面上先去沒看過的，不然會在高低差旁邊來回走
    fn explore(&self, w: &World) -> Option<usize> { self.go(w, self.unknown(w)?) }
    fn unknown(&self, w: &World) -> Option<usize> {
        let cost = |k: usize| self.0[k].map_or(u32::MAX, |n| n.0);
        let first = if w.mouth.is_some() && cost(ODD) < cost(UNSEEN) { ODD } else { UNSEEN };
        [first, STALE, ODD].into_iter().find(|&k| self.0[k].is_some())
    }
    /// 每一種東西：要幾步、第一步往哪邊、在哪一格。比對 GPU 算的用
    pub fn all(&self) -> Vec<Option<(u32, usize, (i32, i32))>> { self.0.iter().zip(self.1).map(|(n, p)| n.map(|(c, d)| (c, d, p))).collect() }
    /// 走得到牛
    pub fn reaches_cow(&self) -> bool { self.0[COW].is_some() }
    /// 探索正要去的那一格
    pub fn target(&self, w: &World) -> Option<(i32, i32)> { self.unknown(w).map(|k| self.1[k]) }
}

/// 保命規則，比任務優先。怪物貼上來就打；在地面上看到怪物就挖洞躲進去，封住頭頂。
/// 走路比怪物慢，跑不掉。躲進洞裡就算看不到了，也要封好、再等一陣子。沒有危險就是 None
pub fn guard(w: &World, can: u32) -> Option<usize> {
    let ok = |a: usize| can >> a & 1 == 1;
    if let Some(d) = (0..4).find(|&d| w.foe_at(w.x + DIRS[d].0, w.y + DIRS[d].1)) {
        return Some(if w.dir == d { 4 } else { d }).filter(|&a| ok(a));
    }
    if w.sealed() { return None; }
    if !w.danger() { return (w.mouth.is_some() && w.wary() && !w.covered() && ok(CAP)).then_some(CAP); }
    if w.mouth.is_some() && ok(CAP) { return Some(CAP); }
    ok(DOWN).then_some(DOWN)
}

/// 任務 t 的下一個動作，和做完這個動作任務算不算完成。做不了就是 None。
/// can 是現在能做的動作，bot 會先拿掉真的做不到的
pub fn next(w: &World, near: &Near, can: u32, t: usize) -> Option<(usize, bool)> {
    if let Some(a) = guard(w, can) { return Some((a, false)); }
    let ok = |a: usize| can >> a & 1 == 1;
    let last = |a: usize| Some((a, true));
    let more = |a: Option<usize>| a.map(|a| (a, false));
    let (i, table) = (&w.inv, near.0[TABLE].is_some());
    let wood = i[PLANK] + i[LOG] * 4;
    let stick = if i[STICK] < 2 { 2 } else { 0 };
    let bench = if table { 0 } else { 4 };
    let act = match t {
        // 上面還有怪物，或是剛剛才看過，就先不要出去
        TREE | COW | AFTER.. if t != AFTER && w.covered() && w.wary() => return if t == TREE { None } else { more(Some(WAIT)) },
        0..=5 => {
            if t < COW && !w.can_mine(FIND[t]) { return None; }
            let hit = if t == COW { w.cows.contains(&w.front()) } else { w.at(w.front().0, w.front().1) == FIND[t] };
            match near.go(w, t) {
                Some(4) if hit => last(4),
                Some(a) => more(Some(a)),
                // 樹和牛在地面上，在洞裡就先墊回去；其他的還不夠深就往下挖
                None if (t == TREE || t == COW) && w.mouth.is_some() => more(rise(w, near, can).or((t == COW).then_some(w.dir))),
                None if t < COW && w.z > DEEP[t] && ok(DOWN) => more(Some(DOWN)),
                None if t == COW => more(near.explore(w).or(Some(w.dir))),
                None => more(near.explore(w)),
            }
        }
        6 if w.left[0] == 0 && wood >= 3 + stick + bench => {
            if ok(8) { last(8) }
            else if stick > 0 { more(planks(i, 2).or(Some(6))) }
            else if !w.near(Block::Table) { more(bring(w, near, can, Block::Table)) }
            else { more(planks(i, 3)) }
        }
        7 if w.left[1] <= USES[1] && i[COBBLE] >= 3 && wood >= stick + bench => tool(w, near, can, 9),
        9 if w.left[2] == 0 && i[INGOT] >= 3 && wood >= stick + bench => tool(w, near, can, 12),
        8 if i[ORE] >= 1 && i[COAL] >= 1 && (near.0[FURNACE].is_some() || i[COBBLE] >= 8 && wood >= bench) => {
            if ok(11) { last(11) } else { more(bring(w, near, can, Block::Furnace)) }
        }
        // 回家是傳送，在洞裡也可以；其他的要先回到地面
        AFTER.. if t > AFTER && w.mouth.is_some() => more(rise(w, near, can)),
        AFTER.. => Some((t - AFTER + VISIT, t == AFTER && w.life?.over() || t == AFTER + 1)),
        _ => None,
    };
    act.filter(|&(a, _)| ok(a))
}
/// 從洞裡墊回地面。上面被水擋住就換個地方再往上，旁邊也過不去的話，往下挖一格再找路
fn rise(w: &World, near: &Near, can: u32) -> Option<usize> {
    let ok = |a: usize| can >> a & 1 == 1;
    if ok(UP) && !w.lid() { return Some(UP); }
    near.explore(w).or(ok(DOWN).then_some(DOWN))
}

/// 石鎬和鐵鎬：先湊木棒，再到工作台旁邊做
fn tool(w: &World, near: &Near, can: u32, make: usize) -> Option<(usize, bool)> {
    if can >> make & 1 == 1 { return Some((make, true)); }
    let a = if w.inv[STICK] < 2 { planks(&w.inv, 2).or(Some(6)) } else { bring(w, near, can, Block::Table) };
    a.map(|a| (a, false))
}

/// 木板不到 n 片就先把原木做成木板
fn planks(i: &[u32; ITEMS], n: u32) -> Option<usize> { (i[PLANK] < n).then_some(5) }

/// 讓身邊有工作台或熔爐：材料夠就放新的，不夠就走去用以前放的
fn bring(w: &World, near: &Near, can: u32, what: Block) -> Option<usize> {
    let i = &w.inv;
    let (put, old, enough) = match what {
        Block::Table => (7, TABLE, i[PLANK] + i[LOG] * 4 >= 4),
        _ => (10, FURNACE, i[COBBLE] >= 8),
    };
    // 走幾步就到的話，不用浪費材料
    if near.0[old].is_some_and(|n| !enough || n.0 <= 10) { return near.go(w, old); }
    if !enough { return None; }
    if put == 7 { if let Some(a) = planks(i, 4) { return Some(a); } }
    if put == 10 && !w.near(Block::Table) { return bring(w, near, can, Block::Table); }
    if can >> put & 1 == 1 { return Some(put); }
    // 前面放不下：往前面還有空位的方向走一步，走完前面就是空的
    let open = |d: &usize| [1, 2].iter().all(|n| w.free(w.x + DIRS[*d].0 * n, w.y + DIRS[*d].1 * n));
    (0..4).find(open).or((can >> 4 & 1 == 1).then_some(4)).or_else(|| near.explore(w))
}

/// 真遊戲裡做裝備用的：讓身邊有工作台，身上還要有 wood 片木板，不夠就先去砍樹。stick 是還缺木棒。有怪物時一樣先躲
pub fn bench(w: &World, near: &Near, can: u32, stick: bool, wood: u32) -> Option<usize> {
    if let Some(a) = guard(w, can) { return Some(a); }
    let (i, table) = (&w.inv, w.near(Block::Table));
    let a = if stick { planks(i, 2).or(Some(6)) }
        else if wood > 0 && i[PLANK] + i[LOG] * 4 < wood + if table { 0 } else { 4 } { None }
        else if table && i[PLANK] < wood { Some(5) }
        else { bring(w, near, can, Block::Table) };
    a.filter(|&a| can >> a & 1 == 1).or_else(|| next(w, near, can, TREE).map(|n| n.0))
}

/// 真遊戲裡煮肉用的：讓身邊有熔爐。fuel 是身上有沒有燃料，沒有就先去砍樹。有怪物時一樣先躲
pub fn stove(w: &World, near: &Near, can: u32, fuel: bool) -> Option<usize> {
    if let Some(a) = guard(w, can) { return Some(a); }
    let (i, old) = (&w.inv, near.0[FURNACE].is_some());
    // 放工作台會用掉 4 片木板，剩下的還要夠當燃料
    let wood = i[PLANK] + i[LOG] * 4 >= if i[COAL] > 0 { 4 } else { 8 };
    // 在地面上先砍樹再下去挖石頭，不用多跑一趟
    if !old && i[COBBLE] < 8 && (wood || w.mouth.is_some()) { return next(w, near, can, 1).map(|n| n.0); }
    if old && !fuel && i[LOG] > 0 && can >> 5 & 1 == 1 { return Some(5); } // 木板也能燒
    let a = if if old { fuel } else { wood || w.near(Block::Table) } { bring(w, near, can, Block::Furnace) } else { None };
    a.filter(|&a| can >> a & 1 == 1).or_else(|| next(w, near, can, TREE).map(|n| n.0))
}

/// 記住哪個任務一直做不出東西。同一個做了 150 步都沒多拿到什麼，就先放棄 500 步
#[derive(Default)]
pub struct Stuck { tries: [u32; TASKS], until: [u32; TASKS], had: [u32; TASKS] }
impl Stuck {
    /// 每做一步任務 t 就記一次
    pub fn note(&mut self, w: &World, t: usize) {
        let Some(&item) = [LOG, COBBLE, COAL, ORE, DIAMOND].get(t) else { return };
        if w.inv[item] > self.had[t] { self.tries[t] = 0; }
        self.had[t] = w.inv[item];
        self.tries[t] += 1;
        if self.tries[t] > 150 { (self.tries[t], self.until[t]) = (0, w.steps + 500); }
    }
    fn skip(&self, w: &World, t: usize) -> bool { w.steps < self.until[t] }
}

/// 血太少或飽食不到一半，要先處理食物
pub fn weak(w: &World) -> bool { w.hp <= w.low || w.food <= 10 }
/// 需不需要打動物：有點餓了或血少，身上的食物 n 份又不夠
pub fn wants_meat(w: &World, n: i32) -> bool { n < 4 && (w.food <= 14 || weak(w)) }
/// 真遊戲裡虛弱的時候先做什麼。飽食 18 以上才會回血：夠飽就休息，不夠又沒吃的就去找動物。
/// 找了很久都沒有動物，或身上有吃的（會先煮再吃），就不管
pub fn recover(w: &World, near: &Near, can: u32, fed: bool) -> Option<usize> {
    if !weak(w) || !w.foes.is_empty() { return None; }
    if w.food >= 18 { return (can >> WAIT & 1 == 1).then_some(WAIT); }
    if fed || w.barren() { return None; }
    next(w, near, can, COW).map(|n| n.0)
}

/// 真遊戲裡湊裝備用的：做出石鎬之後，先囤木頭，再挖鐵、燒鐵，湊到 want 個鐵錠。做好裝備才輪到鑽石。
/// fed 是身上有吃的。血少又沒吃的就先去找，不然血不會回來。輪不到這裡管就是 None，照 AI 選的
pub fn outfit(w: &World, near: &Near, can: u32, want: u32, fed: bool, stuck: &Stuck) -> Option<usize> {
    let ok = |t: usize| !stuck.skip(w, t) && next(w, near, can, t).is_some();
    let i = &w.inv;
    if w.left[1] + w.left[2] == 0 { return None; }
    if !fed && weak(w) && !w.barren() && ok(COW) { return Some(COW); }
    let cost = |k: usize| near.0[k].map_or(u32::MAX, |n| n.0);
    // 工作台、熔爐、盾牌、木棒都要木頭，在地底才發現不夠就要爬上來
    let wood = i[PLANK] + i[LOG] * 4;
    if w.mouth.is_none() && (wood < 8 || wood < 40 && cost(TREE) <= 20) && ok(TREE) { return Some(TREE); }
    if i[INGOT] >= want { return None; }
    // 煤在比較高的地方，鐵在比較深的地方：路過看到煤就先存著，不要等要燒了才找。一塊能燒 8 個
    if i[COAL] < 5 && cost(COAL_ORE) <= if i[COAL] < 2 { 20 } else { 8 } && ok(COAL_ORE) { return Some(COAL_ORE); }
    if i[COAL] == 0 && (w.z > 40 || i[ORE] + i[INGOT] >= want) && ok(COAL_ORE) { return Some(COAL_ORE); }
    // 多湊一點再燒，熔爐在旁邊就一次燒完
    if i[ORE] > 0 && i[COAL] > 0 && (cost(FURNACE) <= 10 || i[ORE] >= 8 || i[ORE] + i[INGOT] >= want) {
        let put = i[COBBLE] >= 8 && (wood >= 4 || cost(TABLE) <= 10);
        if (cost(FURNACE) <= 10 || put) && ok(8) { return Some(8); }
        if !put && ok(TREE) { return Some(TREE); }
    }
    ok(IRON_ORE).then_some(IRON_ORE)
}

/// 真遊戲裡補鎬用的：鎬剩下的次數快不夠挖回地面了，就先做一把石鎬，沒木頭就去砍樹。
/// 全壞掉的話用手挖一塊石頭要 8 秒，怪物來了也跑不掉。
/// on 是已經開始補了：往上走離地面會越來越近，要補到做好才停
pub fn spare(w: &World, near: &Near, can: u32, on: bool) -> Option<usize> {
    let deep = w.mouth.map_or(0, |m| (m - w.z).max(0)) as u32;
    if w.left.iter().sum::<u32>() > (if on { USES[1] } else { 40 + deep }) || w.inv[COBBLE] < 3 { return None; }
    next(w, near, can, 7).or_else(|| next(w, near, can, TREE)).map(|n| n.0)
}

/// 現在可以選的任務。附近找不到牛就先不找食物，除非沒有別的可以做
pub fn legal(w: &World, near: &Near, can: u32) -> u16 {
    let mut all = (0..TASKS).fold(0, |m, t| m | (next(w, near, can, t).is_some() as u16) << t);
    if let Some(l) = w.life {
        // 裝備齊了，缺吃的才打動物。木頭和石頭夠蓋、身上又有一疊就不用再找，
        // 不然她怕危險，沒事就在家門口一直挖石頭，量過占兩成的時間。在地底挖岩漿，就只能接著挖或回家
        let enough = |k: usize, i: usize| ((l.lack[k] == 0 && w.inv[i] >= 64) as u16) << k;
        all &= !(DONE | enough(0, LOG) | enough(1, COBBLE) | (!wants_meat(w, l.meals as i32) as u16) << COW);
        if l.deep { all &= 0b101 << AFTER; }
    }
    let rest = all & !(1 << COW);
    if w.barren() && rest != 0 { rest } else { all }
}

/// AI 選任務的時候知道的事
pub fn observe(w: &World, near: &Near, o: &mut Obs) {
    o.clear();
    let mut p = 0;
    for n in near.0 {
        if let Some((cost, _)) = n {
            o.push((p, 1.0));
            o.push((p + 1, 8.0 / (8.0 + cost as f32)));
        }
        p += 2;
    }
    for n in w.inv {
        if n > 0 {
            o.push((p, (n as f32 / 8.0).min(2.0)));
            o.push((p + 1, 1.0));
        }
        p += 2;
    }
    for g in w.goals { if g { o.push((p, 1.0)); } p += 1; }
    o.push((p, w.hp as f32 / 20.0));
    o.push((p + 1, w.food as f32 / 20.0));
    o.push((p + 2, w.ticks.min(MAX_TICKS) as f32 / MAX_TICKS as f32));
    o.push((p + 3, w.z as f32 / 64.0));
    o.push((p + 4, w.mouth.map_or(0.0, |m| (m - w.z) as f32 / 64.0)));
    let hour = w.clock as f32 / DAY as f32 * std::f32::consts::TAU;
    o.push((p + 5, hour.sin()));
    o.push((p + 6, hour.cos()));
    if let Some(far) = w.foes.iter().map(|f| (f.x - w.x).abs().max((f.y - w.y).abs())).min() {
        o.push((p + 7, 1.0));
        o.push((p + 8, 4.0 / (4.0 + far as f32)));
    }
    if w.sealed() { o.push((p + 9, 1.0)); }
    for k in 0..3 { if w.left[k] > 0 { o.push((p + 10 + k as u16, w.left[k] as f32 / USES[k] as f32)); } }
    if let Some(l) = w.life { l.observe(p + 13, o); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ppo, rng::Rng};

    /// 被水圍住就游過去，旁邊有路就走路；不能游的水還是過不去
    #[test]
    fn swims_only_when_it_has_to() {
        // 東邊隔著兩格水，其他三面是人蓋的牆，牆上開不開門
        let near = |swim: bool, door: bool| {
            let mut w = World::blank();
            w.look(|x, y, z| match (x, z) {
                _ if door && y < 0 && x == 0 => (z < 0).then_some(Block::Dirt),
                _ if x < 0 || x < 2 && y != 0 => (z < 6).then_some(Block::Wall),
                (1 | 2, -1) => Some(Block::Water),
                _ => (z < 0).then_some(Block::Dirt),
            });
            if swim { w.see_water(|x, _| (1..=2).contains(&x).then_some(-1)); }
            Near::new(&w).explore(&w)
        };
        assert_eq!(near(true, false), Some(3), "往東游");
        assert_eq!(near(false, false), None, "不能游就沒有路");
        assert_eq!(near(true, true), Some(0), "北邊有路就走路");
    }

    /// 只有鐵錠、沒有木頭，也走得到「身邊有工作台」
    #[test]
    fn gets_a_bench_from_nothing() {
        // 盾牌要多砍一棵樹。有幾個世界走得到的樹不夠，給 1,200 步也一樣，真遊戲會放棄
        for (wood, most) in [(0, 45), (6, 40)] {
        let mut won = 0;
        for seed in 0..50 {
            let mut s = Sim::new(seed);
            s.w.inv[INGOT] = 26;
            (s.elites, s.w.clock) = (false, 0); // 只看湊不湊得到材料，躲怪物另外測
            let ready = |w: &World| w.near(Block::Table) && w.inv[PLANK] >= wood;
            while !s.done && s.w.steps < 200 && !ready(&s.w) {
                let near = Near::new(&s.w);
                // 沒有動作的時候，跟真遊戲一樣交給別的任務
                let can = s.w.legal();
                let other = || (0..TASKS).find_map(|t| next(&s.w, &near, can, t)).map_or(WAIT, |n| n.0);
                let a = bench(&s.w, &near, can, false, wood).unwrap_or_else(other);
                s.step(a);
            }
            won += ready(&s.w) as u32;
        }
        assert!(won >= most, "要 {wood} 片木板：50 個世界只有 {won} 個準備好");
        }
    }

    /// 只有一把石鎬，也湊得到熔爐和燃料
    #[test]
    fn gets_a_stove_from_nothing() {
        let mut won = 0;
        for seed in 0..50 {
            let mut s = Sim::new(seed);
            s.w.own(1, USES[1]);
            (s.elites, s.w.clock) = (false, 0);
            let fuel = |w: &World| w.inv[COAL] > 0 || w.inv[LOG] + w.inv[PLANK] >= 3;
            let ready = |w: &World| w.near(Block::Furnace) && fuel(w);
            while !s.done && s.w.steps < 300 && !ready(&s.w) {
                let near = Near::new(&s.w);
                let can = s.w.legal();
                let other = || (0..TASKS).find_map(|t| next(&s.w, &near, can, t)).map_or(WAIT, |n| n.0);
                let a = stove(&s.w, &near, can, fuel(&s.w)).unwrap_or_else(other);
                s.step(a);
            }
            won += ready(&s.w) as u32;
        }
        assert!(won >= 40, "50 個世界只有 {won} 個準備好");
    }

    #[test]
    fn leaves_animals_alone_until_it_needs_them() {
        let mut w = Sim::new(3).w;
        for (hp, food, bag, want) in [(20, 20, 0, false), (20, 15, 0, false), (20, 14, 0, true), (20, 14, 4, false), (9, 17, 0, true), (9, 17, 5, false)] {
            (w.hp, w.food) = (hp, food);
            assert_eq!(wants_meat(&w, bag), want, "血 {hp} 飽食 {food} 身上 {bag} 份");
        }
    }

    #[test]
    fn food_comes_first_when_weak() {
        let mut s = Sim::new(3);
        s.w.foes.clear();
        // 真的發生過：血剩 11.5 沒休息就去挖礦，被打死
        s.w.low = 15;
        let mut ask = |hp, food, fed| {
            (s.w.hp, s.w.food) = (hp, food);
            recover(&s.w, &Near::new(&s.w), s.w.legal(), fed)
        };
        assert_eq!(ask(20, 11, false), None, "還好就照平常");
        assert_eq!(ask(1, 18, false), Some(WAIT), "夠飽就等血回來");
        assert_eq!((ask(12, 18, false), ask(16, 18, false)), (Some(WAIT), None), "六成以下才休息");
        assert!(ask(1, 16, false).is_some_and(|a| a != WAIT), "血少又不夠飽就去找吃的");
        assert!(ask(20, 10, false).is_some_and(|a| a != WAIT), "飽食一半以下也是");
        assert_eq!(ask(1, 16, true), None, "身上有吃的就先煮");
    }

    /// 空手開始，一小時內要湊到整套裝備的 30 個鐵錠
    #[test]
    fn gathers_iron_for_the_whole_outfit() {
        let each = share(40, |seed| {
            let mut s = Sim::new(seed);
            (s.w.inv, s.elites) = ([0; ITEMS], false);
            for k in 0..3 { s.w.own(k, 0); }
            let (mut job, mut on, mut left, mut hist, mut stuck) = (None, false, 300, [0; TASKS], Stuck::default());
            while !s.done && s.w.inv[INGOT] < 30 {
                s.w.clock = 0;
                let near = Near::new(&s.w);
                let can = s.w.legal();
                let fix = spare(&s.w, &near, can, on);
                (on, left) = if fix.is_some() { (true, left - (left > 0) as u32) } else { (false, 300) };
                let fix = fix.filter(|_| left > 0);
                let a = fix.unwrap_or_else(|| {
                    let more = job.filter(|j: &(usize, u32)| j.1 > 0).and_then(|(t, n)| Some((t, n, next(&s.w, &near, can, t)?)));
                    let (t, n, (a, last)) = more.unwrap_or_else(|| {
                        let t = outfit(&s.w, &near, can, 30, false, &stuck).or_else(|| [7, 6, IRON_ORE, 1, TREE, COW].into_iter().find(|&t| next(&s.w, &near, can, t).is_some()));
                        t.map_or((0, 0, (WAIT, true)), |t| (t, LIMIT, next(&s.w, &near, can, t).unwrap()))
                    });
                    job = (!last).then(|| (t, n.max(1) - 1));
                    hist[t] += 1;
                    stuck.note(&s.w, t);
                    a
                });
                let had = s.w.inv[INGOT];
                s.step(a);
                // 迷你世界一塊煤燒一個，真遊戲燒 8 個
                if s.w.inv[INGOT] > had && had % 8 != 0 { s.w.inv[COAL] += 1; }
            }
            let n = s.w.inv[INGOT];
            if n < 30 { println!("{seed}：錠{n} 分{} z{} 鎬{:?} 背包{:?} 血{} 食{} 各任務{hist:?}", s.w.ticks / 1200, s.w.z, s.w.left, s.w.inv, s.w.hp, s.w.food); }
            (n, s.w.ticks)
        });
        let (mut won, mut dead, mut ticks) = (0, 0, 0);
        for &(n, t) in &each { if n >= 30 { won += 1; ticks += t; } else if t < MAX_TICKS { dead += 1; } }
        let most: Vec<u32> = each.iter().map(|e| e.0).collect();
        println!("湊到 {won}/40，死 {dead}，平均 {} 分鐘，各場鐵錠 {most:?}", ticks / 1200 / won.max(1));
        assert!(won >= 20, "40 個世界只有 {won} 個湊到，死了 {dead} 個：{most:?}");
    }

    /// 真的發生過：在地底 40 格深、沒有木頭，鎬全用壞，用手挖石頭的時候被殭屍打死
    #[test]
    fn gets_a_new_pick_before_the_last_one_breaks() {
        let mut won = 0;
        for seed in 0..50 {
            let mut s = Sim::new(seed);
            (s.elites, s.w.clock) = (false, 0);
            s.w.own(1, USES[1]);
            for _ in 0..60 { if s.w.mouth.is_none_or(|m| m - s.w.z < 40) && s.w.legal() >> DOWN & 1 == 1 { s.step(DOWN); } }
            (s.w.inv[LOG], s.w.inv[PLANK], s.w.inv[STICK], s.w.inv[COBBLE]) = (0, 0, 1, 40);
            s.w.own(1, 85);
            assert_eq!(spare(&s.w, &Near::new(&s.w), s.w.legal(), false), None, "還夠用就不管");
            s.w.own(1, 75);
            let begin = s.w.steps;
            while !s.done && s.w.steps < begin + 300 && s.w.left[1] < USES[1] {
                (s.w.food, s.w.clock) = (20, 0);
                let near = Near::new(&s.w);
                let can = s.w.legal();
                let other = || (0..TASKS).find_map(|t| next(&s.w, &near, can, t)).map_or(WAIT, |n| n.0);
                let a = spare(&s.w, &near, can, s.w.steps > begin).unwrap_or_else(other);
                s.step(a);
            }
            won += (s.w.left[1] >= USES[1]) as u32;
        }
        assert!(won >= 40, "50 個世界只有 {won} 個補到鎬");
    }

    /// 0 到 n 分成 4 份同時做，結果照順序排
    fn share<T: Send>(n: u64, each: impl Fn(u64) -> T + Sync) -> Vec<T> {
        let each = &each;
        std::thread::scope(|s| {
            let parts: Vec<_> = (0..4).map(|k| s.spawn(move || (n * k / 4..n * (k + 1) / 4).map(each).collect::<Vec<_>>())).collect();
            parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
        })
    }
    /// 沒有牛的時候一直找食物：要到處看，不能在兩格之間來回走
    #[test]
    fn never_paces_back_and_forth() {
        let each = share(40, |seed| {
            let mut s = Sim::new(seed);
            s.cows.clear();
            s.elites = false;
            let (mut been, mut back) = (vec![], 0);
            while !s.done {
                (s.w.food, s.w.clock) = (20, 0);
                let Some((a, _)) = next(&s.w, &Near::of(&s.w, COW), s.w.legal(), COW) else { break };
                s.step(a);
                been.push((s.w.x, s.w.y, s.w.z));
                let n = been.len();
                if n > 12 && been[n - 1] != been[n - 2] && (n - 10..n).all(|i| been[i] == been[i - 2]) { back += 1; }
            }
            (been.len(), back)
        });
        let (all, back) = each.into_iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        assert!(back * 1000 < all, "{all} 步裡有 {back} 步在來回走");
    }

    /// 附近沒有牛：找 2 分鐘就先不能再選找食物，5 分鐘後再試；看到牛就馬上可以
    #[test]
    fn gives_up_on_food() {
        let mut s = Sim::new(3);
        s.cows.clear();
        s.elites = false;
        s.w.clock = 0;
        s.w.see_cows(vec![]);
        let food = |w: &World| legal(w, &Near::new(w), w.legal()) >> COW & 1 == 1;
        while food(&s.w) { ppo::run(&mut s, COW, |_, _, _| {}); }
        assert!((2400..3400).contains(&s.w.ticks), "找了 {} tick 才放棄", s.w.ticks);
        let mut w = s.w.clone();
        w.ticks += 6000;
        assert!(food(&w), "過 5 分鐘要再試");
        s.w.see_cows(vec![(s.w.x + 1, s.w.y)]);
        assert!(food(&s.w), "看到牛了");
    }

    /// 亂選任務玩 20 場：選得到的任務一定做得了，輸入不會超出範圍
    #[test]
    fn legal_tasks_always_start() {
        let mut o = vec![];
        for seed in 0..20 {
            let mut s = Sim::new(seed);
            if seed % 2 == 0 { s = s.settled(seed, crate::life::ALL); }
            let mut rng = Rng::new(seed);
            while !s.done {
                let w = &s.w;
                let near = Near::new(w);
                observe(w, &near, &mut o);
                assert!(o.iter().all(|&(i, _)| (i as usize) < INPUTS));
                let m = legal(w, &near, w.legal());
                assert!(m != 0, "永遠有任務可以選");
                let t = loop { let t = rng.below(TASKS); if m >> t & 1 == 1 { break t; } };
                let before = w.steps;
                ppo::run(&mut s, t, |_, _, _| {});
                assert!(s.w.steps > before, "世界 {seed}：{} 沒有動", TASK_NAMES[t]);
            }
        }
    }
}
