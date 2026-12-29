//! 把訓練搬到 GPU。現在有找路和選動作：跟 CPU 比答案和速度。
use mc_self_learn::{net::Net, ppo, rng::Rng, task::{self, Near, TASKS}, world::*};
use std::time::Instant;
use wgpu::*;

const KINDS: usize = 11;
/// 一個世界最多排隊幾個：每一格最多往四邊各推一次
const POOL: u64 = 4 * (SIZE * SIZE) as u64 + 1;

struct Gpu { dev: Device, queue: Queue }
impl Gpu {
    fn new() -> Self {
        let inst = Instance::new(InstanceDescriptor::new_without_display_handle());
        let ad = pollster::block_on(inst.request_adapter(&RequestAdapterOptions { power_preference: PowerPreference::HighPerformance, ..Default::default() })).expect("找不到顯示卡");
        println!("顯示卡：{}，64 位元整數：{}", ad.get_info().name, ad.features().contains(Features::SHADER_INT64));
        let (dev, queue) = pollster::block_on(ad.request_device(&DeviceDescriptor { required_limits: ad.limits(), ..Default::default() })).expect("開不了顯示卡");
        Gpu { dev, queue }
    }
    fn buf(&self, size: u64) -> Buffer {
        self.dev.create_buffer(&BufferDescriptor { label: None, size, usage: BufferUsages::STORAGE | BufferUsages::COPY_DST | BufferUsages::COPY_SRC, mapped_at_creation: false })
    }
    fn wait(&self) { self.dev.poll(PollType::wait_indefinitely()).expect("顯示卡沒有回應"); }
    fn read(&self, b: &Buffer) -> Vec<u32> {
        let to = self.dev.create_buffer(&BufferDescriptor { label: None, size: b.size(), usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST, mapped_at_creation: false });
        let mut e = self.dev.create_command_encoder(&Default::default());
        e.copy_buffer_to_buffer(b, 0, &to, 0, b.size());
        self.queue.submit([e.finish()]);
        to.slice(..).map_async(MapMode::Read, |r| r.unwrap());
        self.wait();
        let v = bytemuck::cast_slice(&to.slice(..).get_mapped_range()).to_vec();
        v
    }
}

/// 照訓練的樣子玩，每選幾次任務就留一個世界下來
fn collect(net: &Net, want: usize, threads: usize) -> Vec<World> {
    std::thread::scope(|s| {
        let hs: Vec<_> = (0..threads).map(|k| s.spawn(move || {
            let (mut v, mut rng, mut seed) = (vec![], Rng::new(k as u64), k as u64);
            while v.len() < want / threads {
                let g = Sim::new(seed);
                let mut g = match seed / threads as u64 % 4 { 0 => g.packed(), 1 => g, 2 => g.settled(seed, 0), _ => g.settled(seed, 7) };
                seed += threads as u64;
                while !g.done && v.len() < want / threads {
                    let near = Near::new(&g.w);
                    let mut o = vec![];
                    task::observe(&g.w, &near, &mut o);
                    let l = task::legal(&g.w, &near, g.w.legal());
                    let t = ppo::sample(&net.forward(&o, l).p, l, &mut rng);
                    ppo::run(&mut g, t, |_, _, _| {});
                    v.push(g.w.clone());
                }
            }
            v
        })).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    })
}

/// 一支 GPU 程式。world.wgsl 是大家共用的
fn pipe(g: &Gpu, code: &str) -> ComputePipeline {
    let module = g.dev.create_shader_module(ShaderModuleDescriptor { label: None, source: ShaderSource::Wgsl((include_str!("world.wgsl").to_string() + code).into()) });
    g.dev.create_compute_pipeline(&ComputePipelineDescriptor { label: None, layout: None, module: &module, entry_point: Some("main"), compilation_options: Default::default(), cache: None })
}
fn bind(g: &Gpu, p: &ComputePipeline, bufs: &[&Buffer]) -> BindGroup {
    let entries: Vec<_> = bufs.iter().enumerate().map(|(k, b)| BindGroupEntry { binding: k as u32, resource: b.as_entire_binding() }).collect();
    g.dev.create_bind_group(&BindGroupDescriptor { label: None, layout: &p.get_bind_group_layout(0), entries: &entries })
}
/// 照順序跑完，等到做完
fn run(g: &Gpu, n: usize, jobs: &[(&ComputePipeline, &BindGroup)]) {
    let mut e = g.dev.create_command_encoder(&Default::default());
    for (pipe, bind) in jobs { let mut p = e.begin_compute_pass(&Default::default()); p.set_pipeline(pipe); p.set_bind_group(0, *bind, &[]); p.dispatch_workgroups(n.div_ceil(64) as u32, 1, 1); }
    g.queue.submit([e.finish()]);
    g.wait();
}
fn ms(times: u32, mut f: impl FnMut()) -> f64 { let t = Instant::now(); for _ in 0..times { f(); } t.elapsed().as_secs_f64() * 1e3 / times as f64 }

/// CPU 對一個世界的答案，排得跟 pick.wgsl 一樣：能做的動作、能選的任務、每個任務的下一步、給網路的數字
fn answer(w: &World) -> (Vec<u32>, Vec<f32>) {
    let (near, can) = (Near::new(w), w.legal());
    let mut a = vec![can, task::legal(w, &near, can) as u32];
    a.extend((0..TASKS).map(|t| task::next(w, &near, can, t).map_or(u32::MAX, |(a, last)| a as u32 | (last as u32) << 8)));
    let (mut o, mut dense) = (vec![], vec![0f32; task::INPUTS]);
    task::observe(w, &near, &mut o);
    for (i, v) in o { dense[i as usize] = v; }
    (a, dense)
}

fn main() {
    let threads: usize = std::env::args().nth(1).map_or(4, |s| s.parse().unwrap());
    let net = Net::load("../runs/model.bin").expect("讀不到模型");
    let t = Instant::now();
    let real = collect(&net, 16384, threads);
    let count = |f: &dyn Fn(&World) -> bool| real.iter().filter(|w| f(w)).count();
    println!("留了 {} 個世界，{:.1} 秒：有怪物的 {}、在地下的 {}、有家的 {}、看得到牛的 {}", real.len(), t.elapsed().as_secs_f32(),
        count(&|w| !w.foes.is_empty()), count(&|w| w.mouth.is_some()), count(&|w| w.life.is_some()), count(&|w| !w.cows.is_empty()));
    let g = Gpu::new();
    let (find, pick) = (pipe(&g, include_str!("near.wgsl")), pipe(&g, include_str!("pick.wgsl")));
    let n = real.len();
    let mut data = vec![];
    for w in &real { w.pack(&mut data); }
    let each = 2 + TASKS + task::INPUTS;
    let (info, world) = (g.buf(8), g.buf(data.len() as u64 * 4));
    let (pool, near, out) = (g.buf(POOL * 8 * n as u64), g.buf((n * KINDS * 4) as u64), g.buf((n * each * 4) as u64));
    g.queue.write_buffer(&info, 0, bytemuck::cast_slice(&[n as u32, KINDS as u32]));
    g.queue.write_buffer(&world, 0, bytemuck::cast_slice(&data));
    let (b1, b2) = (bind(&g, &find, &[&info, &world, &pool, &near]), bind(&g, &pick, &[&info, &world, &near, &out]));
    run(&g, n, &[(&find, &b1), (&pick, &b2)]);

    // 找路
    let got = g.read(&near);
    let bad = real.iter().flat_map(|w| Near::new(w).all()).zip(&got).filter(|(a, &b)| {
        *a != (b != u32::MAX).then_some((b & 0xffff, (b >> 16 & 15) as usize, ((b >> 20 & 63) as i32, (b >> 26) as i32)))
    }).count();
    println!("找路：{} 個答案，{bad} 個不一樣", got.len());
    // 選動作
    let got = g.read(&out);
    let names: Vec<String> = ["能做的動作".into(), "能選的任務".into()].into_iter().chain(task::TASK_NAMES.iter().map(|t| format!("{t}的下一步"))).chain((0..task::INPUTS).map(|k| format!("輸入 {k}"))).collect();
    let mut wrong = vec![(0, 0); each];
    for (i, w) in real.iter().enumerate() {
        let (a, o) = answer(w);
        let b = &got[i * each..][..each];
        for k in 0..each {
            let same = if k < a.len() { a[k] == b[k] } else { (o[k - a.len()] - f32::from_bits(b[k])).abs() < 1e-5 };
            if !same { if wrong[k].0 == 0 { println!("  {} 第 {i} 個世界：CPU {} GPU {}", names[k], if k < a.len() { a[k].to_string() } else { o[k - a.len()].to_string() }, if k < a.len() { b[k].to_string() } else { f32::from_bits(b[k]).to_string() }); } wrong[k].0 += 1; }
        }
    }
    println!("選動作：{} 個答案，{} 個不一樣", got.len(), wrong.iter().map(|w| w.0).sum::<usize>());

    let cpu = ms(2, || std::thread::scope(|s| for c in real.chunks(n.div_ceil(threads)) { s.spawn(move || c.iter().map(|w| answer(w).0[1]).fold(0, |a, b| a ^ b)); }));
    let gpu = ms(20, || run(&g, n, &[(&find, &b1), (&pick, &b2)]));
    let only = ms(20, || run(&g, n, &[(&pick, &b2)]));
    println!("{n} 個世界找路加選動作：CPU {threads} 執行緒 {cpu:.1} ms，GPU {gpu:.1} ms（選動作 {only:.1} ms），{:.1} 倍", cpu / gpu);
}
