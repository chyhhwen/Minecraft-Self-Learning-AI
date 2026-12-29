// 迷你世界的狀態怎麼排，和 src/world.rs 裡大家都會用到的規則。跟 World::pack 一樣
const SIZE = 48u;
const AREA = 2304u;
const HEAD = 59u;
const EACH = HEAD + AREA * 2u;
const KINDS = 11u;
const NONE = 0xffffffffu;
const OLD = 100u;
// 前面那些數字的位置
const X = 0u; const Y = 1u; const Z = 2u; const STEPS = 3u; const BEST = 4u; const DIR = 5u; const HP = 6u; const FOOD = 7u; const TICKS = 8u; const CLOCK = 9u;
const LEFT = 10u; const INV = 13u; const GOAL = 25u; const FLOOR = 26u; const ROOF = 27u; const FLAGS = 28u; const MOUTH = 29u; const FOES = 30u; const FOE = 31u; const LIFE = 43u;

struct Info { worlds: u32, stop: u32 }
@group(0) @binding(0) var<storage, read> info: Info;
@group(0) @binding(1) var<storage, read> world: array<u32>;

struct Way { ok: bool, block: u32, z: i32 }

fn cell(id: u32, i: u32) -> u32 { return world[id * EACH + HEAD + i * 2u]; }
fn seen(id: u32, i: u32) -> u32 { return world[id * EACH + HEAD + i * 2u + 1u]; }
fn into(c: u32, z: i32) -> Way { // World::from，c 一定要是看過的
    let b = c & 15u;
    let cz = i32((c >> 4u) & 1023u);
    let has = ((c >> 14u) & 1u) == 1u;
    let s = i32((c >> 15u) & 1023u);
    let flat_ = b == 0u || b == 9u;
    if has && abs(s - z) <= 1 { return Way(true, select(0u, 9u, b == 9u), s); }
    if abs(cz - z) <= 1 && !flat_ { return Way(true, b, z); }
    return Way(has, 2u, z);
}
fn can_mine(b: u32, best: u32) -> bool {
    switch b { case 1u, 10u: { return true; } case 3u, 4u: { return best >= 1u; } case 5u: { return best >= 2u; } case 6u: { return best >= 3u; } default: { return false; } }
}
fn can_dig(b: u32, best: u32) -> bool { return can_mine(b, best) || (b == 3u && best == 0u); }

