//! 裝備齊了以後的事：蓋家、顧田、挖岩漿、探險。`Life` 是 AI 知道的，bot 也用；`Yard` 只有訓練用。
//! `Yard` 不算方塊，只算時間、材料和危險。寫「估」的還沒在真伺服器上量過。
use crate::{rng::Rng, world::*};

/// 她在意什麼：家裡蓋好一樣、沒有死、探險一小時，各值幾分。
/// 改這一行再重練，個性就會變
pub const CARE: [f32; 3] = [6.0, 3.0, 3.0];

/// 探險一小時大約看得到幾個新區塊
const MANY: f32 = 1200.0;

/// 裝備齊了以後，選下一件事要知道的
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Life {
    /// 離家幾格，和出門以後過了幾 tick
    pub far: i32, pub out: u32,
    /// 這次回家蓋了幾 tick，0 是不在家。bot 回家一次做完，所以一直是 0
    pub stay: u32,
    /// 正在蓋的這一樣還差幾塊，其中有材料可以放的幾塊
    pub left: u32, pub ready: u32,
    /// 還缺幾根原木、幾個石頭、幾個黑曜石，身上和箱子裡都沒有的才算
    pub lack: [u32; 3],
    /// 熟食和麵包幾份、小麥、種子、熟了幾株、種了幾株
    pub meals: u32, pub wheat: u32, pub seeds: u32, pub ripe: u32, pub crops: u32,
    /// 再往外走 TREK 格，大概會看到幾個沒看過的區塊
    pub fresh: u32,
    /// 可以去挖岩漿：工具都有、還缺黑曜石、離家近、離上一趟夠久。正在挖也算
    pub delve: bool,
    /// 正在地底挖岩漿，只能接著挖或傳送回家
    pub deep: bool,
}
/// 剛出門多久內不回家，免得一直進進出出
pub const AWHILE: u32 = 1200;
/// 回家一次最多蓋幾 tick
pub const STAY: u32 = 6000;
/// 迷你世界一步蓋幾塊，要幾 tick。真伺服器鋪 131 塊石頭路花了 2 分鐘
pub const EACH: u32 = 8;
const SLOW: u32 = 150;
/// 田最多幾株，和離家幾格內才顧
pub const CROPS: u32 = 36;
pub const NEAR: i32 = 48;
/// 選一次探險走幾格，一段走幾格
pub const TREK: i32 = 100;
pub const LEG: i32 = 20;

impl Life {
    /// 這四件事現在能做哪些，照 VISIT、TEND、DELVE、ROAM 的順序
    pub fn can(&self) -> [bool; 4] {
        let home = if self.stay > 0 { self.ready > 0 && self.stay < STAY } else { self.out >= AWHILE };
        [home, !self.deep && self.far <= NEAR && (self.ripe >= 3 || self.seeds >= 6 && self.crops + 6 <= CROPS), self.delve, !self.deep]
    }
    /// 回家的下一步做完，是不是就沒事了
    pub fn over(&self) -> bool { self.ready <= if self.stay > 0 { EACH } else { 0 } || self.stay + SLOW >= STAY }
    /// 給神經網路的數字
    pub const INPUTS: usize = 17;
    pub fn observe(&self, p: u16, o: &mut Vec<(u16, f32)>) {
        let few = |n: u32, much: f32| n as f32 / (n as f32 + much);
        let [logs, rock, glass] = self.lack;
        let all = [1.0, few(self.far as u32, 64.0), (self.out as f32 / 6000.0).min(2.0), (self.stay > 0) as u32 as f32, few(self.left, 32.0), few(self.ready, 32.0),
            few(logs, 16.0), few(rock, 32.0), glass as f32 / 10.0, few(self.meals, 4.0), few(self.wheat, 6.0), few(self.seeds, 6.0),
            self.ripe as f32 / CROPS as f32, self.crops as f32 / CROPS as f32, self.fresh as f32 / 80.0, self.delve as u32 as f32, self.deep as u32 as f32];
        o.extend(all.into_iter().enumerate().filter(|a| a.1 != 0.0).map(|(k, x)| (p + k as u16, x)));
    }
}

/// 可以蓋的東西各要幾根原木、幾個石頭、幾個黑曜石，照 bot 的設計圖數的：石頭路、柵欄、路燈、煙囪，
/// 最後三樣是比較大的：二樓、外圍籬笆、門廊。這幾樣很久才蓋一次，也一起練，遇到了才不會不知道怎麼辦
const PARTS: [[u32; 3]; ALL] = [[0, 72, 0], [31, 30, 0], [6, 0, 0], [0, 24, 0], [130, 240, 0], [72, 0, 0], [14, 7, 0]];
/// 傳送門，黑曜石夠了才開始蓋
const GATE: [u32; 3] = [0, 2, 10];
/// 一共幾樣，和前幾樣是小的
pub const ALL: usize = 7;
pub const NOW: usize = 4;
/// 一根原木大約變成兩塊
fn blocks(n: [u32; 3]) -> u32 { n[0] * 2 + n[1] + n[2] }

/// 訓練用：家和外面真正的樣子
#[derive(Clone)]
pub struct Yard {
    rng: Rng,
    /// 還沒蓋的還差多少材料、一開始是幾塊，最後一個是正在蓋的
    plan: Vec<([u32; 3], u32)>,
    /// 還沒有傳送門，和挖到幾個黑曜石
    gate: bool, glass: u32,
    /// 每一株第幾 tick 會熟
    crops: Vec<u32>,
    /// 八個方向各看到離家幾格了，和現在往哪邊走
    edge: [i32; 8], way: usize,
    /// 這趟挖岩漿從第幾 tick 開始，和第幾 tick 以後才能再去
    pub trip: Option<u32>, next: u32,
    /// 蓋好幾塊、幾樣，看到幾個新區塊。算成績用
    pub built: u32, pub parts: u32, pub seen: u32,
}
/// 四周幾格內看得到
const WIDE: i32 = 128;
/// 最遠離家幾格
const EDGE: i32 = 372;
/// 往下挖到岩漿那一層要幾 tick，之後每段挖幾 tick，一趟最多幾 tick
const DOWN: u32 = 2000;
const BORE: u32 = 480;
const LONG: u32 = 24_000;
/// 隔多久才再去一趟
const AGAIN: u32 = 12_000;

impl Yard {
    /// kinds 是有幾樣可以蓋，0 是全部蓋好了
    pub fn new(seed: u64, kinds: usize) -> Self {
        let mut rng = Rng::new(seed ^ 0x11FE);
        let mut plan: Vec<([u32; 3], u32)> = (0..kinds).filter(|&k| rng.below(100) < if k < NOW { 60 } else { 25 }).map(|k| (PARTS[k], blocks(PARTS[k]))).collect();
        for i in (1..plan.len()).rev() { plan.swap(i, rng.below(i + 1)); }
        let crops = (0..rng.below(7) * 6).map(|_| rng.below(48_000) as u32).collect();
        let edge = std::array::from_fn(|_| WIDE + rng.below(EDGE as usize) as i32);
        Yard { gate: kinds > 0 && rng.below(100) < 60, rng, plan, glass: 0, crops, edge, way: 0, trip: None, next: 0, built: 0, parts: 0, seen: 0 }
    }
    /// 還沒蓋的一共幾塊
    pub fn left_blocks(&self) -> u32 { self.plan.iter().map(|p| blocks(p.0)).sum::<u32>() + self.gate as u32 * blocks(GATE) }
    /// 還缺多少材料，和手上的可以放幾塊
    fn short(&self, w: &World) -> ([u32; 3], u32) {
        let (need, have) = (self.plan.last().map_or([0; 3], |p| p.0), [w.inv[LOG], w.inv[COBBLE], self.glass]);
        let glass = if self.gate { GATE[2].saturating_sub(self.glass) } else { 0 };
        ([need[0].saturating_sub(have[0]), need[1].saturating_sub(have[1]), glass], blocks(std::array::from_fn(|k| need[k].min(have[k]))))
    }
    /// 往這個方向再走 more 格，看得到幾個新的區塊
    fn fresh(&self, way: usize, far: i32, more: i32) -> u32 {
        let to = (far + more).min(EDGE) + WIDE;
        (((to * to - self.edge[way].pow(2)).max(0) as f32 * std::f32::consts::PI / 8.0 / 256.0) as u32).min(more as u32 + 1)
    }
    /// 把 AI 該知道的寫回去
    pub fn tell(&self, w: &mut World) {
        let (lack, ready) = self.short(w);
        let now = w.ticks;
        let Some(l) = &mut w.life else { return };
        (l.lack, l.ready, l.left) = (lack, ready, self.plan.last().map_or(0, |p| blocks(p.0)));
        (l.crops, l.ripe) = (self.crops.len() as u32, self.crops.iter().filter(|&&c| c <= now).count() as u32);
        l.fresh = self.fresh(if l.far == 0 { self.best() } else { self.way }, l.far, TREK);
        // 最近的時候才開始挖；箱子裡的也算，夠了就不用再去
        l.deep = self.trip.is_some();
        l.delve = l.deep || lack[2] > 0 && now >= self.next && l.far <= 40;
    }
    /// 哪個方向看得最少
    fn best(&self) -> usize { (0..8).min_by_key(|&k| self.edge[k]).unwrap() }

    /// 做這四件事的其中一件。回傳獎勵，和花了幾 tick
    pub fn act(&mut self, a: usize, w: &mut World) -> (f32, u32) {
        let mut l = w.life.unwrap();
        let (mut r, mut ticks) = (0.0, match a {
            // 傳送、放東西、做麵包
            VISIT if l.stay == 0 => { if self.trip.take().is_some() { self.next = w.ticks + AGAIN; } (l.far, l.stay) = (0, 1); l.meals += l.wheat / 3; l.wheat %= 3; w.own(1, w.left[1].max(USES[1])); 400 }
            VISIT => { l.stay += SLOW; SLOW }
            TEND => 250,
            DELVE => match self.trip { None => { self.trip = Some(w.ticks); DOWN } Some(_) => BORE },
            _ => 100,
        });
        match a {
            VISIT if l.stay > 1 => r += self.build(w),
            // 一塊田 6 株：熟的收下來，再種回去
            TEND => {
                let mut n = 0;
                self.crops.retain(|&c| { let cut = c <= w.ticks && n < 6; n += cut as u32; !cut });
                l.wheat += n;
                for _ in 0..n * 3 { l.seeds += (self.rng.below(100) < 57) as u32; }
                let more = l.seeds.min(6).min(CROPS - self.crops.len() as u32);
                l.seeds -= more;
                for _ in 0..more { let c = w.ticks + 24_000 + self.rng.below(36_000) as u32; self.crops.push(c); }
            }
            // 每段兩成機會聽到池子，一池挖 3 到 6 個（估：真伺服器 21 分鐘 3 池 8 個，那時還會滑開）
            DELVE if ticks == BORE => {
                if self.rng.below(5) == 0 { self.glass += 3 + self.rng.below(4) as u32; }
                if self.glass >= GATE[2] { self.gate = false; self.plan.push((GATE, blocks(GATE))); }
                if !self.gate || w.ticks - self.trip.unwrap() >= LONG { (self.trip, self.next, l.far, l.out) = (None, w.ticks + AGAIN, 0, AWHILE); }
            }
            ROAM => {
                if l.far == 0 { self.way = self.best(); }
                let new = self.fresh(self.way, l.far, LEG);
                l.far = (l.far + LEG).min(EDGE);
                self.edge[self.way] = self.edge[self.way].max(l.far + WIDE);
                self.seen += new;
                r += CARE[2] * new as f32 / MANY;
                // 這邊看完了，就走去看得最少的那邊
                if new == 0 {
                    self.way = self.best();
                    let to = (self.edge[self.way] - WIDE).clamp(LEG, l.far);
                    ticks += (l.far - to + l.far * 3 / 4) as u32 * 5;
                    l.far = to;
                }
            }
            _ => {}
        }
        w.life = Some(l);
        (r, ticks)
    }
    /// 放幾塊，從下往上不用管，只算材料
    fn build(&mut self, w: &mut World) -> f32 {
        let Some((need, size)) = self.plan.last_mut() else { return 0.0 };
        let mut left = EACH;
        let mut take = |k: usize, have: &mut u32, worth: u32| { let n = need[k].min(*have).min(left.div_ceil(worth)); need[k] -= n; *have -= n; left = left.saturating_sub(n * worth); n * worth };
        let n = take(0, &mut w.inv[LOG], 2) + take(1, &mut w.inv[COBBLE], 1) + take(2, &mut self.glass, 1);
        self.built += n;
        let r = CARE[0] * n as f32 / *size as f32;
        if *need == [0; 3] { self.parts += 1; self.plan.pop(); }
        r
    }
    /// 過一 tick：在外面會遇到怪物。回傳掉幾滴血，和要不要逃回家
    pub fn danger(&mut self, l: &Life) -> (i32, bool) {
        // 太遠小麥就不長
        if l.far > WIDE { for c in &mut self.crops { *c += 1; } }
        if l.stay > 0 { return (0, false); }
        let one = |r: &mut Rng, in_ticks: i32| r.below(in_ticks.max(1) as usize) == 0;
        if self.trip.is_some() { return if one(&mut self.rng, 24_000) { (3 + self.rng.below(7) as i32, false) } else { (0, false) }; }
        // 估：精英怪在離家 100 格外大約 15 分鐘遇到一次，越遠越多；三次有兩次來得及先傳送回家，不然會挨打
        if one(&mut self.rng, 1_800_000 / (30 + l.far.min(300))) { return (if self.rng.below(3) == 0 { 6 + self.rng.below(13) as i32 } else { 0 }, l.far > 24); }
        // 普通怪物，穿著整套裝備打
        if one(&mut self.rng, 4000) { return (self.rng.below(4) as i32, false); }
        (0, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ppo, task::{self, Near}};

    fn home(plan: &[[u32; 3]]) -> Sim {
        let mut s = Sim::new(1).settled(1, NOW);
        let y = s.yard.as_mut().unwrap();
        (y.plan, y.gate) = (plan.iter().map(|&n| (n, blocks(n))).collect(), false);
        s.w.life = Some(Life { out: AWHILE, ..Default::default() });
        s
    }
    fn legal(s: &mut Sim) -> u16 { s.yard.as_ref().unwrap().tell(&mut s.w); task::legal(&s.w, &Near::new(&s.w), s.w.legal()) }

    /// 有材料回家就蓋好，材料會用掉；不管大小，蓋好一樣都是 CARE[0] 分
    #[test]
    fn builds_with_what_it_brought() {
        for part in [[6, 0, 0], [0, 72, 0], [31, 30, 0]] {
            let mut s = home(&[part]);
            (s.w.inv[LOG], s.w.inv[COBBLE]) = (part[0] + 3, part[1] + 5);
            let mut got = 0.0;
            for _ in 0..4 { if legal(&mut s) >> task::AFTER & 1 == 1 { ppo::run(&mut s, task::AFTER, |_, _, r| got += r); } }
            let y = s.yard.as_ref().unwrap();
            assert_eq!((y.parts, y.left_blocks(), s.w.inv[LOG], s.w.inv[COBBLE]), (1, 0, 3, 5), "{part:?}");
            assert!((got - CARE[0]).abs() < 0.5, "{part:?} 得 {got} 分"); // 補血也有一點分數
        }
    }
    /// 什麼都沒帶，回家只是放東西，不能一直待著
    #[test]
    fn leaves_when_there_is_nothing_to_do() {
        let mut s = home(&[[31, 30, 0]]);
        (s.w.inv[LOG], s.w.inv[COBBLE]) = (0, 0);
        assert_eq!(legal(&mut s) >> task::AFTER & 1, 1);
        ppo::run(&mut s, task::AFTER, |_, _, _| {});
        assert_eq!(legal(&mut s) >> task::AFTER & 1, 0, "剛回來過");
    }
    /// 在地底挖岩漿，只能接著挖或傳送回家；挖夠了就想蓋傳送門
    #[test]
    fn finishes_a_trip_underground() {
        let mut s = home(&[]);
        s.yard.as_mut().unwrap().gate = true;
        let lava = task::AFTER + 2;
        assert_eq!(legal(&mut s) >> lava & 1, 1);
        s.step(DELVE);
        assert_eq!(legal(&mut s), 1 << lava | 1 << task::AFTER);
        while s.w.life.unwrap().deep { s.step(DELVE); }
        let y = s.yard.as_ref().unwrap();
        assert!(s.w.ticks > LONG || (y.gate, y.left_blocks()) == (false, 12), "{} tick 挖到 {} 個", s.w.ticks, y.glass);
        assert_eq!((legal(&mut s) >> lava & 1, s.w.life.unwrap().far), (0, 0), "要隔一陣子才再去");
    }
    /// 夠用了就不能再找。真的發生過：練出來的模型沒事就在家門口挖石頭，平均帶著 250 個
    #[test]
    fn stops_gathering_when_it_has_enough() {
        let mut s = home(&[[0, 72, 0]]);
        let both = 0b11;
        (s.w.inv[LOG], s.w.inv[COBBLE]) = (64, 64);
        assert_eq!(legal(&mut s) & both, 0b10, "還差 8 個石頭");
        s.w.inv[COBBLE] = 72;
        assert_eq!(legal(&mut s) & both, 0);
        s.w.inv[LOG] = 63;
        assert_eq!(legal(&mut s) & both, 0b01);
    }
    /// 走得越遠越危險，在家裡最安全
    #[test]
    fn far_away_is_dangerous() {
        let hurt = |l: Life| { let mut y = Yard::new(1, NOW); (0..2_000_000).map(|_| y.danger(&l).0 as i64).sum::<i64>() };
        let (house, near, far) = (hurt(Life { stay: 1, ..Default::default() }), hurt(Life::default()), hurt(Life { far: 300, ..Default::default() }));
        assert!(house == 0 && near > 0 && far > near * 3 / 2, "{house} {near} {far}");
    }
    /// 出遠門會到別的地方，回家以後家附近還是原來的樣子
    #[test]
    fn home_stays_the_same() {
        let mut s = home(&[]);
        let all = |s: &Sim| (0..48).flat_map(|x| (0..48).map(move |y| (x, y))).map(|(x, y)| (60..90).filter(|&z| s.block(x, y, z).is_some()).count()).collect::<Vec<_>>();
        let was = all(&s);
        while s.w.life.unwrap().far < 80 { s.step(ROAM); }
        assert!(all(&s) != was);
        s.step(VISIT);
        assert_eq!((all(&s) == was, s.w.life.unwrap().far), (true, 0));
    }
}
