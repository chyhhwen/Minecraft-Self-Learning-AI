//! 讓 AI 玩一場：看四周、選動作、做，直到死掉或做滿 1500 步。
use crate::{Log, State, act, online, see};
use azalea::prelude::*;
use mc_self_learn::{net::Net, ppo::sample, rng::Rng, world::*};
use std::time::{Duration, Instant, SystemTime};

const MODEL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/model.bin");
/// 試過不行的格子要避開幾步
const SHUT: u32 = 30;
/// 背包裡有過就算達成的里程碑：（物品, 里程碑）。放工作台、放熔爐、吃東西看不出來，要另外記
const HAD: [(usize, usize); 11] = [
    (LOG, 0), (PLANK, 1), (STICK, 2), (WOOD_PICK, 4), (COBBLE, 5), (STONE_PICK, 6),
    (COAL, 7), (ORE, 9), (INGOT, 10), (IRON_PICK, 11), (DIAMOND, 12),
];

/// 玩完就離線
pub async fn play(bot: Client, state: State) {
    let why = tokio::select! {
        r = game(&bot, &state) => r.map_or_else(|e| format!("玩不下去：{e}"), |_| format!("做滿 {MAX_STEPS} 步")),
        _ = died(&state) => "死了".into(),
    };
    end(&mut state.0.lock().unwrap(), &why);
    bot.disconnect();
}

async fn died(state: &State) {
    while !state.0.lock().unwrap().dead { tokio::time::sleep(Duration::from_millis(50)).await; }
}

/// 印出這場的結果。玩到一半斷線也會來這裡，只印一次
pub fn end(log: &mut Log, why: &str) {
    if log.over { return; }
    log.over = true;
    log.doing = format!("這場結束（{why}）");
    let got: Vec<&str> = (0..GOALS).filter(|&g| log.goals[g]).map(|g| GOAL_NAMES[g]).collect();
    println!("[{}] 這場結束：{why}，{} 步，里程碑 {}/{GOALS}：{}", online(log), log.steps, got.len(), got.join("、"));
}

async fn game(bot: &Client, state: &State) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let net = Net::load(MODEL).map_err(|e| format!("讀不到模型 {MODEL}：{e}。先在專案根目錄練一個：cargo run --release -- train 15"))?;
    let mut rng = Rng::new(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_nanos() as u64);
    bot.wait_ticks(40).await; // 等四周載入
    let (home, c) = (see::block_at(bot.position()?), SIZE as i32 / 2);
    println!("只在這個範圍活動：x {} 到 {}，z {} 到 {}", home.x - c, home.x + c - 1, home.z - c, home.z + c - 1);
    state.0.lock().unwrap().fence.home = Some(home);
    let (mut o, mut no, mut had, mut hungry) = (vec![], 0, [0; ITEMS], true);
    for step in 0..=MAX_STEPS {
        // 打牛留下的肉，餓了就吃
        if hungry {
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
        let mut w = see::look(bot, &fence)?;
        if w.inv != had {
            had = w.inv;
            let bag: Vec<String> = (0..ITEMS).filter(|&i| had[i] > 0).map(|i| format!("{}×{}", ITEM_NAMES[i], had[i])).collect();
            println!("        背包：{}", if bag.is_empty() { "空的".into() } else { bag.join(" ") });
        }
        {
            let mut log = state.0.lock().unwrap();
            for (item, goal) in HAD { log.goals[goal] |= had[item] > 0; }
            if step == MAX_STEPS { break; }
            (w.goals, w.steps, log.steps) = (log.goals, step, step + 1);
        }
        // 迷你世界打到牛就算吃了。真的要餓了才吃得下，有肉就先當作吃過，不然會一直殺牛
        w.goals[13] |= act::has_meat(bot);
        // 剛剛沒做成的先不要再試，換一個
        let legal = w.legal() & !act::cannot(bot, &w)? & !no;
        w.observe(&mut o);
        let a = sample(&net.forward(&o, legal).p, legal, &mut rng);
        {
            let mut log = state.0.lock().unwrap();
            log.doing = ACTION_NAMES[a].into();
            println!("[{}] 第 {} 步  {}", online(&log), step + 1, ACTION_NAMES[a]);
        }
        let start = Instant::now();
        let did = act::act(bot, &w, &fence, a).await;
        let mut log = state.0.lock().unwrap();
        no = 0;
        match did {
            Ok(()) if a == 7 => log.goals[3] = true,
            Ok(()) if a == 10 => log.goals[8] = true,
            Ok(()) => {}
            Err(f) => {
                println!("        沒做成（{:.1} 秒）：{}", start.elapsed().as_secs_f32(), f.why);
                no = 1 << a;
                if let Some(p) = f.shut { log.fence.shut.insert((p.x, p.z), SHUT); }
            }
        }
    }
    Ok(())
}
