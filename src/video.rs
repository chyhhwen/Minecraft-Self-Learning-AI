//! 把一場重播做成 runs/replay.mp4。畫面自己畫，壓縮交給 ffmpeg，文字用字幕燒上去。沒裝 ffmpeg 就不做。
use mc_self_learn::{net::Net, ppo, task::TASK_NAMES, world::*};
use std::{fs, io::{BufWriter, Write}, process::{Command, Stdio}};

const W: usize = 1280;
const H: usize = 720;
/// 一秒幾步
const FPS: usize = 25;
/// 俯視圖一格幾個像素、兩張圖從哪裡開始
const P: usize = 14;
const TOP: usize = 36;
const MAP: usize = 16;
const SIDE: usize = 704;
const TEXT: usize = 1008;
/// 顏色跟 replay.html 一樣，照 Block 的順序，最後一個是空的
const COL: [u32; 13] = [0x6f9f4a, 0x2f5a2a, 0x3d78b5, 0x85878a, 0x1c1d22, 0xe8a468, 0x5fe0e0, 0xc9772f, 0x4b4038, 0x5d5f60, 0x8a6a45, 0xb9bbb4, 0x0b0d0a];

struct Canvas(Vec<u8>);
impl Canvas {
    fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, color: u32, light: f32) {
        let c = [16, 8, 0].map(|s| ((color >> s & 255) as f32 * light) as u8);
        for y in y..(y + h).min(H) { for x in x..(x + w).min(W) { self.0[(y * W + x) * 3..][..3].copy_from_slice(&c); } }
    }
}

/// 一張畫面。ground 是每根柱子原本的地面多高，側面從高度 low 畫到 high
fn paint(c: &mut Canvas, s: &Sim, ground: &[i32], low: i32, high: i32) -> i32 {
    let (w, n) = (&s.w, SIZE as i32);
    let ore = |b: Option<Block>| matches!(b, Some(Block::Coal | Block::Iron | Block::Diamond | Block::Table | Block::Furnace));
    // 泥土上面是空的就畫成草地
    let color = |x, y, z| match s.block(x, y, z) {
        Some(Block::Dirt) if z >= 60 && s.block(x, y, z + 1).is_none() => COL[0],
        b => COL[b.map_or(12, |b| b as usize)],
    };
    c.rect(0, 0, W, H, 0x1b1f1a, 1.0);
    let deep = w.z < ground[(w.y * n + w.x) as usize];
    let cut = if deep { w.z + 1 } else { high };
    for y in 0..n { for x in 0..n {
        let mut z = cut;
        while z > low && s.block(x, y, z).is_none() { z -= 1; }
        let mut light = if !deep { (0.62 + (z - 62) as f32 * 0.02).clamp(0.45, 1.0) } // 地面：越高越亮
            else if z >= cut - 1 { // 這一層的牆，礦要看得清楚
                if !ore(s.block(x, y, z)) && ore(s.block(x, y, cut - 1)) { z = cut - 1; }
                if ore(s.block(x, y, z)) { 1.0 } else { 0.42 }
            } else { (1.15 - (cut - z) as f32 * 0.08).clamp(0.3, 1.0) }; // 挖空的地方：看得到下面的地板
        if w.age(x, y).is_none() { light *= 0.65; }
        c.rect(MAP + x as usize * P, TOP + y as usize * P, P, P, color(x, y, z), light);
    } }
    let mut dot = |x: i32, y: i32, gap: usize, color| c.rect(MAP + x as usize * P + gap, TOP + y as usize * P + gap, P - 2 * gap, P - 2 * gap, color, 1.0);
    for &(x, y) in &w.cows { dot(x, y, 3, 0xf3efe6); }
    for f in &w.foes { dot(f.x, f.y, 3, 0xc65bd6); }
    dot(w.x, w.y, 1, 0xff4d3d);
    let (fx, fy) = DIRS[w.dir];
    let mid = |v: i32, d: i32| (v * P as i32 + P as i32 / 2 - 2 + d * 4) as usize;
    c.rect(MAP + mid(w.x, fx), TOP + mid(w.y, fy), 4, 4, 0xffffff, 1.0);

    // 側面：切在 AI 站的那一排。別排挖過的地方畫暗一點
    let (q, tall) = (6, (P * SIZE / (high - low + 1) as usize).max(1));
    let row = |z: i32| TOP + (high - z) as usize * tall;
    let mut dug = vec![false; SIZE * (high - low + 1) as usize];
    for (&(x, _, z), b) in s.changed() { if b.is_none() && (low..=high).contains(&z) { dug[(z - low) as usize * SIZE + x as usize] = true; } }
    for z in low..=high { for x in 0..n {
        let b = s.block(x, w.y, z);
        let light = if ore(b) { 1.0 } else if b.is_none() { 1.0 } else if dug[(z - low) as usize * SIZE + x as usize] { 0.35 } else { 0.6 };
        c.rect(SIDE + x as usize * q, row(z), q, tall, if b.is_none() && z >= 64 { 0x26323a } else { color(x, w.y, z) }, light);
    } }
    for f in w.foes.iter().filter(|f| f.y == w.y && (low..high).contains(&f.z)) { c.rect(SIDE + f.x as usize * q, row(f.z + 1), q, 2 * tall, 0xc65bd6, 1.0); }
    c.rect(SIDE + w.x as usize * q, row(w.z + 1), q, 2 * tall, 0xff4d3d, 1.0);
    if deep { c.rect(SIDE, row(cut), SIZE * q, 1, 0xffffff, 0.7); }
    cut
}

/// 第 f 張畫面的時間，字幕的寫法
fn time(f: usize) -> String {
    let c = f * 100 / FPS;
    format!("{}:{:02}:{:02}.{:02}", c / 360000, c / 6000 % 60, c / 100 % 60, c % 100)
}

/// 右邊的文字
fn words(w: &World, act: Option<(usize, usize)>) -> String {
    let goals: Vec<String> = (0..GOALS).map(|g| format!("{{\\c&H{}&}}{}", if w.goals[g] { "8FE0B5" } else { "6A7060" }, GOAL_NAMES[g])).collect();
    let bag: Vec<String> = (0..ITEMS).filter(|&i| w.inv[i] > 0).map(|i| format!("{}×{}", ITEM_NAMES[i], w.inv[i])).collect();
    let (task, act) = act.map_or(("—", "—"), |(a, t)| (TASK_NAMES[t], ACTION_NAMES[a]));
    format!("第 {} 步\\N血量 {}　飽食 {}\\N高度 {}　{}\\N任務：{task}\\N動作：{act}\\N\\N{}{{\\c&HDFEAE8&}}\\N\\N{}",
        w.steps, w.hp, w.food, w.z, if w.night() { "晚上" } else { "白天" }, goals.join("\\N"), if bag.is_empty() { "背包空的".into() } else { bag.join("  ") })
}

/// 做出 runs/replay.mp4，回傳有沒有做。low 和 high 是這場最深和最高的地方
pub fn make(net: &Net, seed: u64, low: i32, high: i32) -> std::io::Result<bool> {
    if Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_err() { return Ok(false); }
    let start = Sim::new(seed);
    let n = SIZE as i32;
    let ground: Vec<i32> = (0..n * n).map(|i| (low..=high).rev().find(|&z| !matches!(start.block(i % n, i / n, z), None | Some(Block::Tree))).unwrap_or(low)).collect();
    // 字幕要先寫好，所以同一場跑兩次：第一次寫字，第二次畫圖。同一個編號每次都一樣
    let mut ass = format!("[Script Info]\nPlayResX: {W}\nPlayResY: {H}\nWrapStyle: 0\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, Alignment, MarginL, MarginR, MarginV\n\
        Style: S,Microsoft JhengHei,20,&H00DFEAE8,7,{TEXT},12,{TOP}\nStyle: M,Microsoft JhengHei,18,&H00A6BBB4,7,{MAP},0,8\nStyle: V,Microsoft JhengHei,18,&H00A6BBB4,7,{SIDE},0,8\n[Events]\nFormat: Start, End, Style, Text\n");
    let mut f = 0;
    let mut say = |s: &Sim, act, more: usize| {
        let (from, to) = (time(f), time(f + 1 + more));
        let deep = s.w.z < ground[(s.w.y * n + s.w.x) as usize];
        let map = if deep { format!("世界 {seed}　從上往下看：高度 {} 那一層（在地底）", s.w.z + 1) } else { format!("世界 {seed}　從上往下看：地面") };
        ass += &format!("Dialogue: {from},{to},S,{}\nDialogue: {from},{to},M,{map}\n", words(&s.w, act));
        f += 1;
    };
    say(&start, None, 0);
    let mut last = None;
    let end = ppo::play(Some(net), seed, Sim::new(seed), |s, a, t, _| { say(s, Some((a, t)), 0); last = Some((a, t)); });
    say(&end, last, HOLD);
    ass += &format!("Dialogue: {},{},V,側面（從南邊看）\n", time(0), time(f + HOLD));
    fs::write("runs/replay.ass", ass)?;

    let made = encode(net, seed, &start, &ground, low, high);
    fs::remove_file("runs/replay.ass")?;
    made?;
    fs::rename("runs/replay.new.mp4", "runs/replay.mp4")?;
    Ok(true)
}
/// 最後一張多停幾張
const HOLD: usize = 2 * FPS;

fn encode(net: &Net, seed: u64, start: &Sim, ground: &[i32], low: i32, high: i32) -> std::io::Result<()> {
    let size = format!("{W}x{H}");
    let rate = FPS.to_string();
    let mut ffmpeg = Command::new("ffmpeg").current_dir("runs").args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &size, "-r", &rate, "-i", "-",
        "-vf", "ass=replay.ass", "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p", "-movflags", "+faststart", "replay.new.mp4"]).stdin(Stdio::piped()).spawn()?;
    let mut to = BufWriter::new(ffmpeg.stdin.take().unwrap());
    let mut c = Canvas(vec![0; W * H * 3]);
    let mut sent = Ok(());
    let mut send = |s: &Sim, times: usize| {
        if sent.is_err() { return; }
        paint(&mut c, s, ground, low, high);
        for _ in 0..times { sent = to.write_all(&c.0); if sent.is_err() { return; } }
    };
    send(start, 1);
    let end = ppo::play(Some(net), seed, Sim::new(seed), |s, _, _, _| send(s, 1));
    send(&end, 1 + HOLD);
    drop(to); // 關掉輸入，ffmpeg 才知道畫完了
    let done = ffmpeg.wait()?;
    sent?;
    if done.success() { Ok(()) } else { Err(std::io::Error::other("ffmpeg 沒做成")) }
}
