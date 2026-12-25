//! 讓 AI 玩一場：看四周、選任務、把任務拆成動作去做，直到死掉或玩滿 3 個遊戲日。
use crate::{Log, State, TICKS, act, online, see};
use azalea::prelude::*;
use mc_self_learn::{net::Net, ppo::sample, rng::Rng, task::{self, Near, TASK_NAMES}, world::*};
use std::{collections::BTreeMap, sync::atomic::Ordering::Relaxed, time::{Duration, Instant, SystemTime}};

const MODEL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/model.bin");
/// 試過不行的格子要避開幾步
const SHUT: u32 = 30;
/// 一步裡同一種東西多出超過這麼多，就不是自己挖或做的。自己一次最多做 4 個，順路多撿幾個也不會到
const GIFT: i32 = 16;

/// 玩完就離線
pub async fn play(bot: Client, state: State) {
    let why = tokio::select! {
        r = game(&bot, &state) => r.map_or_else(|e| format!("玩不下去：{e}"), |_| format!("玩滿 {} 分鐘", MAX_TICKS / 1200)),
        _ = died(&state) => "死了".into(),
    };
    end(&mut state.0.lock().unwrap(), &why);
    bot.disconnect();
}

pub async fn died(state: &State) {
    while !state.0.lock().unwrap().dead { tokio::time::sleep(Duration::from_millis(50)).await; }
}

/// 印出這場的結果。玩到一半斷線也會來這裡，只印一次
pub fn end(log: &mut Log, why: &str) {
    if log.over { return; }
    log.over = true;
    log.doing = format!("這場結束（{why}）");
    let got: Vec<&str> = (0..GOALS).filter(|&g| log.goals[g]).map(|g| GOAL_NAMES[g]).collect();
    println!("[{}] 這場結束：{why}，{} 步，里程碑 {}/{GOALS}：{}", online(log), log.steps, got.len(), got.join("、"));
    for (a, (n, real, mini)) in log.spent.iter().enumerate().filter(|s| s.1.0 > 0) {
        println!("        {} {n} 次，平均 {} tick，迷你世界算 {} tick", ACTION_NAMES[a], real / n, mini / n);
    }
}

async fn game(bot: &Client, state: &State) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let net = Net::load(MODEL).map_err(|e| format!("讀不到模型 {MODEL}：{e}。先在專案根目錄練一個：cargo run --release -- train 15"))?;
    let mut rng = Rng::new(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_nanos() as u64);
    bot.wait_ticks(40).await; // 等四周載入
    let (mut home, c) = (see::block_at(bot.position()?), see::AREA as i32 / 2);
    println!("從 {} {} {} 開始，不限制範圍", home.x, home.y, home.z);
    let (mut o, mut no, mut had, mut hungry) = (vec![], 0, [0; ITEMS], true);
    let mut w = World::sized(see::AREA); // 這場看過的地方都記在這裡
    let mut all = crate::bag(bot)?; // 上一步背包裡的全部東西，迷你世界不認得的也算
    let mut job = None; // 正在做的任務，和最多再做幾步
    let begin = TICKS.load(Relaxed);
    for step in 0.. {
        // 打牛留下的肉，餓了就吃
        if hungry && (w.foes.is_empty() || w.sealed()) {
            if act::has_meat(bot) { let _ = act::halt(bot, see::block_at(bot.position()?)).await; }
            match act::eat(bot).await {
                Ok(ate) => state.0.lock().unwrap().goals[13] |= ate,
                Err(e) => { println!("        {e}，這場不再試"); hungry = false; }
            }
        }
        let fence = {
            let mut log = state.0.lock().unwrap();
            log.fence.shut.retain(|_, left| { *left -= 1; *left > 0 });
            log.fence.clone()
        };
        if let Err(e) = crate::go::ashore(bot, &fence).await {
            println!("        {e}");
            if bot.health()? <= 4. { return Err("快淹死了，先離線".into()); }
        }
        let me = see::block_at(bot.position()?);
        (w.x, w.y, w.z) = (me.x - home.x + c, me.z - home.z + c, me.y);
        (w.steps, w.ticks) = (step, TICKS.load(Relaxed) - begin);
        if w.index(w.x, w.y).is_none() { return Err("一下子跑到很遠的地方，可能是被傳送了".into()); }
        let (dx, dz) = w.follow();
        (home.x, home.z) = (home.x + dx, home.z + dz);
        see::update(bot, &fence, &mut w)?;
        if w.inv != had {
            had = w.inv;
            let bag: Vec<String> = (0..ITEMS).filter(|&i| had[i] > 0).map(|i| match i {
                WOOD_PICK..=IRON_PICK => format!("{}×{}（還能用 {} 次）", ITEM_NAMES[i], had[i], w.left[i - WOOD_PICK]),
                _ => format!("{}×{}", ITEM_NAMES[i], had[i]),
            }).collect();
            println!("        背包：{}", if bag.is_empty() { "空的".into() } else { bag.join(" ") });
        }
        // 可能是別人的東西：帶著會弄丟，成績也不準，所以不玩了
        let now = crate::bag(bot)?;
        if let Some((what, n)) = gift(&all, &now) { return Err(format!("背包突然多了 {n} 個 {what}，不是自己拿到的，先離線").into()); }
        all = now;
        {
            let mut log = state.0.lock().unwrap();
            for (item, goal) in HAD { log.goals[goal] |= had[item] > 0; }
            if w.ticks >= MAX_TICKS { break; }
            (w.goals, log.steps) = (log.goals, step + 1);
        }
        // 迷你世界打到牛就算吃了。真的要餓了才吃得下，有肉就先當作吃過，不然會一直殺牛
        w.goals[13] |= act::has_meat(bot);
        // 剛剛沒做成的先不要再試，換一個
        let can = w.legal() & !act::cannot(bot, &w)? & !no;
        let more = job.filter(|j: &(usize, u32)| j.1 > 0).and_then(|(t, left)| Some((t, left, task::next(&w, &Near::of(&w, t), can, t)?)));
        // 做完了或做不下去，就讓 AI 選下一個任務
        let (t, left, (a, last)) = match more {
            Some(m) => m,
            None => {
                let near = Near::new(&w);
                let legal = task::legal(&w, &near, can);
                task::observe(&w, &near, &mut o);
                let t = sample(&net.forward(&o, legal).p, legal, &mut rng);
                // 只有剛失敗的那一步會一個都不能選，先隨便轉個方向
                (t, task::LIMIT, task::next(&w, &near, can, t).unwrap_or((can.trailing_zeros() as usize, true)))
            }
        };
        if a == DOWN { w.mouth.get_or_insert(w.z); }
        job = (!last).then_some((t, left - 1));
        {
            let mut log = state.0.lock().unwrap();
            log.doing = format!("{}：{}", TASK_NAMES[t], ACTION_NAMES[a]);
            println!("[{}] 第 {} 步  {}  血 {:.1} 飽食 {} 座標 {} {} {} 時間 {}{}", online(&log), step + 1, log.doing, bot.health()?, bot.hunger()?.food, me.x, me.y, me.z, w.clock, if w.foes.is_empty() { String::new() } else { format!(" 怪物 {} 隻", w.foes.len()) });
        }
        let (start, t0) = (Instant::now(), TICKS.load(Relaxed));
        let did = act::act(bot, &w, &fence, me, a).await;
        let mut log = state.0.lock().unwrap();
        if t == task::COW { w.seek(TICKS.load(Relaxed) - t0); }
        no = 0;
        if did.is_ok() {
            let (n, real, mini) = &mut log.spent[a];
            (*n, *real, *mini) = (*n + 1, *real + TICKS.load(Relaxed) - t0, *mini + w.ticks(a));
        }
        match did {
            Ok(()) if a == 7 => log.goals[3] = true,
            Ok(()) if a == 10 => log.goals[8] = true,
            Ok(()) if a == UP || a == CAP => w.put(a),
            Ok(()) => {}
            Err(f) => {
                println!("        沒做成（{:.1} 秒）：{}", start.elapsed().as_secs_f32(), f.why);
                (no, job) = (1 << a, None);
                if let Some(p) = f.shut { log.fence.shut.insert((p.x, p.z), SHUT); }
            }
        }
    }
    Ok(())
}

/// 背包裡哪一種東西突然多了一大堆，和多了幾個
fn gift(had: &BTreeMap<&'static str, i32>, now: &BTreeMap<&'static str, i32>) -> Option<(&'static str, i32)> {
    now.iter().map(|(&k, n)| (k, n - had.get(k).unwrap_or(&0))).filter(|g| g.1 > GIFT).max_by_key(|g| g.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_when_someone_hands_it_a_pile() {
        let bag = |b: &[(&'static str, i32)]| b.iter().copied().collect::<BTreeMap<_, _>>();
        let had = bag(&[("cobblestone", 65), ("iron_ingot", 1)]);
        // 真的發生過：一步多了 192 個鐵錠
        assert_eq!(gift(&had, &bag(&[("cobblestone", 65), ("iron_ingot", 193)])), Some(("iron_ingot", 192)));
        // 本來沒有的、迷你世界不認得的也算
        assert_eq!(gift(&had, &bag(&[("cobblestone", 65), ("emerald", 64)])), Some(("emerald", 64)));
        // 自己挖和做的，還有用掉的，不算
        assert_eq!(gift(&had, &bag(&[("cobblestone", 57), ("oak_planks", 4), ("stick", 4), ("diamond", 8)])), None);
        // 開場就帶著的不算
        assert_eq!(gift(&had, &had), None);
    }
}
