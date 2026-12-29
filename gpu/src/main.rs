//! 把訓練搬到 GPU。現在只有找路：跟 CPU 比答案和速度。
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

fn main() {
    let threads: usize = std::env::args().nth(1).map_or(4, |s| s.parse().unwrap());
    let net = Net::load("../runs/model.bin").expect("讀不到模型");
    let t = Instant::now();
    let all = collect(&net, 4096, threads);
    let all: Vec<World> = all.iter().cycle().take(16384).cloned().collect(); // 量速度用，重複四次
    println!("留了 {} 個世界，{:.1} 秒", all.len(), t.elapsed().as_secs_f32());
    let g = Gpu::new();
    let module = g.dev.create_shader_module(ShaderModuleDescriptor { label: None, source: ShaderSource::Wgsl(include_str!("near.wgsl").into()) });
    let pipe = g.dev.create_compute_pipeline(&ComputePipelineDescriptor { label: None, layout: None, module: &module, entry_point: Some("main"), compilation_options: Default::default(), cache: None });
    for (n, stop) in [(256, KINDS), (1024, KINDS), (4096, KINDS), (4096, 0), (4096, 3), (16384, KINDS)] {
        let ws = &all[..n.min(all.len())];
        let n = ws.len();
        // CPU：跟訓練一樣，分給幾個執行緒
        let near = |w: &World| if stop < TASKS && stop <= task::COW { Near::of(w, stop) } else { Near::new(w) };
        let cpu = |reps: usize| -> Vec<Vec<Option<(u32, usize, (i32, i32))>>> { std::thread::scope(|s| {
            let hs: Vec<_> = ws.chunks(n.div_ceil(threads)).map(|c| s.spawn(move || { let mut r = vec![]; for _ in 0..reps { r = c.iter().map(|w| near(w).all()).collect(); } r })).collect();
            hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
        }) };
        let t = Instant::now();
        let want = cpu(8);
        let tc = t.elapsed().as_secs_f64() / 8.0;

        let mut data = vec![];
        for w in ws { w.pack(&mut data); }
        let (info, world) = (g.buf(8), g.buf(data.len() as u64 * 4));
        let (pool, out) = (g.buf(POOL * 8 * n as u64), g.buf((n * KINDS * 4) as u64));
        g.queue.write_buffer(&info, 0, bytemuck::cast_slice(&[n as u32, stop as u32]));
        g.queue.write_buffer(&world, 0, bytemuck::cast_slice(&data));
        let bind = g.dev.create_bind_group(&BindGroupDescriptor { label: None, layout: &pipe.get_bind_group_layout(0), entries: &[&info, &world, &pool, &out].iter().enumerate()
            .map(|(k, b)| BindGroupEntry { binding: k as u32, resource: b.as_entire_binding() }).collect::<Vec<_>>() });
        let once = || {
            let mut e = g.dev.create_command_encoder(&Default::default());
            { let mut p = e.begin_compute_pass(&Default::default()); p.set_pipeline(&pipe); p.set_bind_group(0, &bind, &[]); p.dispatch_workgroups(n.div_ceil(64) as u32, 1, 1); }
            g.queue.submit([e.finish()]);
            g.wait();
        };
        once();
        let t = Instant::now();
        for _ in 0..20 { once(); }
        let tg = t.elapsed().as_secs_f64() / 20.0;
        let got = g.read(&out);
        let bad = want.iter().flatten().zip(&got).filter(|(a, &b)| {
            let b = (b != u32::MAX).then_some((b & 0xffff, (b >> 16 & 15) as usize, ((b >> 20 & 63) as i32, (b >> 26) as i32)));
            **a != b
        }).count();
        println!("{n} 個世界，找{}：CPU {threads} 執行緒 {:.2} ms，GPU {:.2} ms，GPU 是 {:.1} 倍；{} 個答案有 {bad} 個不一樣", if stop == KINDS { "全部" } else { task::TASK_NAMES[stop] }, tc * 1e3, tg * 1e3, tc / tg, got.len());
    }
}
