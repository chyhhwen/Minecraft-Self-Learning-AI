use mc_self_learn::{net::{self, Net}, ppo, rng, task::TASK_NAMES, world::*};
use std::{env, fs, time::Instant};

const MODEL: &str = "runs/model.bin";

fn main() -> std::io::Result<()> {
    let a: Vec<String> = env::args().collect();
    let num = |i: usize, d: u64| a.get(i).map_or(d, |s| s.parse().expect("這裡要填數字"));
    match a.get(1).map(String::as_str) {
        Some("train") => train(num(2, 20), num(3, 1)),
        Some("eval") => eval(num(2, 300)),
        Some("replay") => replay(num(2, 0)),
        _ => {
            println!("train [百萬步=20] [種子=1]  從零開始練（會先備份舊模型），練完產生 runs/replay.html");
            println!("eval [場數=300]            跟亂按的比較");
            println!("replay [世界編號=0]        產生 runs/replay.html");
            Ok(())
        }
    }
}

fn train(millions: u64, seed: u64) -> std::io::Result<()> {
    fs::create_dir_all("runs")?;
    if fs::exists(MODEL)? {
        let mut i = 1;
        while fs::exists(format!("runs/model.{i}.bin"))? { i += 1; }
        fs::rename(MODEL, format!("runs/model.{i}.bin"))?;
        println!("舊模型改名成 runs/model.{i}.bin");
    }
    let threads = std::thread::available_parallelism()?.get();
    let mut net = Net::new(&mut rng::Rng::new(seed));
    println!("參數 {} 個，{threads} 執行緒", net::PARAMS);
    let t = Instant::now();
    let mut csv = String::from("steps,goals,length,seconds\n");
    ppo::train(&mut net, millions * 1_000_000, seed, threads, |s, g, l, n| {
        let sec = t.elapsed().as_secs_f32();
        println!("{:6.2} 百萬步  里程碑 {g:5.2}/{GOALS}  存活 {l:5.0} 秒  {:.0} 步/秒", s as f32 / 1e6, s as f32 / sec);
        csv += &format!("{s},{g:.3},{l:.0},{sec:.0}\n");
        n.save(MODEL).expect("模型存檔失敗");
        fs::write("runs/log.csv", &csv).expect("紀錄存檔失敗");
    });
    replay(0)
}

fn eval(games: u64) -> std::io::Result<()> {
    let net = Net::load(MODEL)?;
    let (r, n) = (ppo::evaluate(None, games), ppo::evaluate(Some(&net), games));
    println!("{games} 個訓練沒看過的世界\n亂按     練過");
    for g in 0..GOALS { println!("{:5.1}%  {:5.1}%  {}", r.rate[g] * 100.0, n.rate[g] * 100.0, GOAL_NAMES[g]); }
    println!("{:5.2}   {:5.2}   平均里程碑（滿分 {GOALS}）", r.mean, n.mean);
    println!("{:5.0}   {:5.0}   平均活了幾秒（上限 {}）", r.secs, n.secs, MAX_TICKS / 20);
    println!("{:5.1}%  {:5.1}%  活到最後", r.alive * 100.0, n.alive * 100.0);
    Ok(())
}

fn replay(seed: u64) -> std::io::Result<()> {
    let net = Net::load(MODEL)?;
    let mut old = Sim::new(seed);
    // 只畫 AI 知道的，沒看過的是 c
    let kind = |w: &World, i: usize| { let (x, y) = ((i % SIZE) as i32, (i / SIZE) as i32); w.age(x, y).map_or(12, |_| w.at(x, y) as u8) };
    let map: String = (0..SIZE * SIZE).map(|i| format!("{:x}", kind(&old.w, i))).collect();
    let frame = |s: &Sim, prev: &Sim, act: i32, task: i32| {
        let w = &s.w;
        let d: Vec<String> = (0..SIZE * SIZE).filter(|&i| kind(w, i) != kind(&prev.w, i)).map(|i| format!("[{i},{}]", kind(w, i))).collect();
        let c: Vec<String> = w.cows.iter().map(|c| format!("[{},{}]", c.0, c.1)).collect();
        let m: Vec<String> = w.foes.iter().map(|f| format!("[{},{}]", f.x, f.y)).collect();
        let g: Vec<u8> = w.goals.iter().map(|&g| g as u8).collect();
        format!("[{},{},{},{act},{},{},{:?},{g:?},[{}],[{}],{task},{},[{}],{}]", w.x, w.y, w.dir, w.hp, w.food, w.inv, c.join(","), d.join(","), w.z, m.join(","), w.clock)
    };
    let mut frames = vec![frame(&old, &old, -1, -1)];
    let end = ppo::play(Some(&net), seed, |s, a, t| { frames.push(frame(s, &old, a as i32, t as i32)); old = s.clone(); }).w;
    let data = format!(
        "{{seed:{seed},size:{SIZE},map:\"{map}\",actions:{ACTION_NAMES:?},tasks:{TASK_NAMES:?},goals:{GOAL_NAMES:?},items:{ITEM_NAMES:?},frames:[{}]}}",
        frames.join(","));
    fs::write("runs/replay.html", include_str!("replay.html").replace("/*DATA*/null", &data))?;
    println!("runs/replay.html：世界 {seed}，{} 步，里程碑 {}/{GOALS}", end.steps, end.goals.iter().filter(|&&g| g).count());
    Ok(())
}
