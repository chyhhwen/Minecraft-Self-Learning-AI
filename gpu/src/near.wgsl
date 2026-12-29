// 找路，跟 src/task.rs 的 Near::until 一步一步對應，連先後順序都一樣。一個執行緒算一個世界
const SIZE = 48u;
const AREA = 2304u;
const HEAD = 5u;            // 每個世界前面五個數字，跟 World::pack 一樣
const EACH = HEAD + AREA * 2u;
const KINDS = 11u;
const NONE = 0xffffffffu;
const OLD = 100u;

struct Info { worlds: u32, stop: u32 }
@group(0) @binding(0) var<storage, read> info: Info;
@group(0) @binding(1) var<storage, read> world: array<u32>;
@group(0) @binding(2) var<storage, read_write> pool: array<vec2<u32>>; // 排隊用，每個世界的交錯放
@group(0) @binding(3) var<storage, read_write> near: array<u32>;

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

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
    let id = g.x;
    if id >= info.worlds { return; }
    let n = info.worlds;
    let at = id * EACH;
    let steps = world[at + 3u];
    let best = world[at + 4u];
    let out = id * KINDS;
    for (var k = 0u; k < KINDS; k++) { near[out + k] = NONE; }
    var been: array<u32, 72>;
    var head: array<u32, 16>;
    var tail: array<u32, 16>;
    for (var k = 0u; k < 16u; k++) { head[k] = NONE; tail[k] = NONE; }
    // 一個排隊的：x 6 位、y 6 位、高度 10 位、第一步 3 位；後面是下一個在哪
    pool[id] = vec2(world[at] | (world[at + 1u] << 6u) | (world[at + 2u] << 12u) | (4u << 22u), NONE);
    head[0] = 0u; tail[0] = 0u;
    var used = 1u;
    var left = 1u;
    var cost = 0u;
    while left > 0u {
        var q = head[cost & 15u];
        head[cost & 15u] = NONE;
        while q != NONE {
            let e = pool[q * n + id];
            q = e.y;
            left--;
            let x = e.x & 63u;
            let y = (e.x >> 6u) & 63u;
            let i = y * SIZE + x;
            if (been[i >> 5u] & (1u << (i & 31u))) != 0u { continue; }
            been[i >> 5u] |= 1u << (i & 31u);
            var z = i32((e.x >> 12u) & 1023u);
            let first = (e.x >> 22u) & 7u;
            if cost > 0u {
                let c = cell(id, i);
                let s = seen(id, i);
                var w = Way(false, 0u, 0);
                if s > 0u { w = into(c, z); }
                let skip = ((c >> 26u) & 1u) == 1u;
                let mark = cost | (first << 16u) | (x << 20u) | (y << 26u);
                if !w.ok {
                    let k = select(9u, 8u, s == 0u);
                    if near[out + k] == NONE && !skip { near[out + k] = mark; }
                    continue;
                }
                let cow = ((c >> 25u) & 1u) == 1u;
                var k = NONE;
                if cow { k = 5u; } else {
                    switch w.block {
                        case 1u: { k = 0u; } case 3u: { k = 1u; } case 4u: { k = 2u; } case 5u: { k = 3u; } case 6u: { k = 4u; }
                        case 7u: { k = 6u; } case 8u: { k = 7u; }
                        default: { if steps + 1u - s > OLD && !skip { k = 10u; } }
                    }
                }
                if k != NONE {
                    if near[out + k] == NONE { near[out + k] = mark; }
                    if k == info.stop { return; }
                }
                if cow || (w.block != 0u && w.block != 9u && !can_dig(w.block, best)) { continue; }
                z = w.z;
            }
            for (var d = 0u; d < 4u; d++) {
                var nx = x; var ny = y;
                switch d { case 0u: { ny -= 1u; } case 1u: { ny += 1u; } case 2u: { nx -= 1u; } default: { nx += 1u; } }
                if nx >= SIZE || ny >= SIZE { continue; }
                let j = ny * SIZE + nx;
                if (been[j >> 5u] & (1u << (j & 31u))) != 0u { continue; }
                var more = 1u;
                if seen(id, j) > 0u {
                    let w = into(cell(id, j), z);
                    if w.ok { if can_mine(w.block, best) { more = 3u; } else if can_dig(w.block, best) { more = 15u; } }
                }
                let b = (cost + more) & 15u;
                pool[used * n + id] = vec2(nx | (ny << 6u) | (u32(z) << 12u) | (select(first, d, cost == 0u) << 22u), NONE);
                if head[b] == NONE { head[b] = used; } else { pool[tail[b] * n + id].y = used; }
                tail[b] = used;
                used++;
                left++;
            }
        }
        cost++;
    }
}
