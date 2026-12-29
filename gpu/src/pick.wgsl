// 現在能做的動作、每個任務的下一步、可以選的任務、給網路的數字。
// 對應 src/world.rs 的 legal，和 src/task.rs 的 guard、next、legal、observe
const TASKS = 14u;
const INPUTS = 90u;
const OUT = 2u + TASKS + INPUTS;
@group(0) @binding(2) var<storage, read> near: array<u32>;
@group(0) @binding(3) var<storage, read_write> picked: array<u32>;

var<private> id: u32;
var<private> at0: u32;
var<private> can: u32;   // 現在能做的動作
var<private> pos: vec2<i32>;
var<private> z0: i32;

const LAST = 256u;       // 做完這個動作任務就完成
fn g(k: u32) -> u32 { return world[at0 + k]; }
fn inv(k: u32) -> u32 { return world[at0 + INV + k]; }
fn flag(k: u32) -> bool { return ((world[at0 + FLAGS] >> k) & 1u) == 1u; }
fn ok(a: u32) -> bool { return a != NONE && ((can >> a) & 1u) == 1u; }
fn way(d: u32) -> vec2<i32> { switch d { case 0u: { return vec2(0, -1); } case 1u: { return vec2(0, 1); } case 2u: { return vec2(-1, 0); } default: { return vec2(1, 0); } } }
fn inside(p: vec2<i32>) -> bool { return all(p >= vec2(0)) && all(p < vec2(48)); }
fn idx(p: vec2<i32>) -> u32 { return u32(p.y * 48 + p.x); }
fn block(p: vec2<i32>) -> u32 { // World::at，沒看過是水
    if !inside(p) { return 2u; }
    let i = idx(p);
    return select(2u, cell(id, i) & 15u, seen(id, i) > 0u);
}
fn cow(p: vec2<i32>) -> bool { return inside(p) && ((cell(id, idx(p)) >> 25u) & 1u) == 1u; }
fn foe(k: u32) -> vec3<i32> { let f = FOE + k * 3u; return vec3(i32(g(f)), i32(g(f + 1u)), i32(g(f + 2u))); }
fn foe_at(p: vec2<i32>) -> bool {
    for (var k = 0u; k < g(FOES); k++) { let f = foe(k); if all(f.xy == p) && abs(f.z - z0) <= 1 { return true; } }
    return false;
}
fn free(p: vec2<i32>) -> bool { let b = block(p); return (b == 0u || b == 9u) && !cow(p) && !foe_at(p); }
fn close(b: u32) -> bool { for (var y = -4; y <= 4; y++) { for (var x = -4; x <= 4; x++) { if block(pos + vec2(x, y)) == b { return true; } } } return false; }
fn danger() -> bool {
    for (var k = 0u; k < g(FOES); k++) { let f = foe(k); let d = abs(f.xy - pos); if max(d.x, d.y) <= 16 && abs(f.z - z0) <= 6 { return true; } }
    return false;
}
fn mouth() -> bool { return flag(4u); }
fn covered() -> bool { return mouth() && flag(0u); }
fn cost(k: u32) -> u32 { let n = near[id * KINDS + k]; return select(n & 0xffffu, NONE, n == NONE); }

fn actions() -> u32 {
    let front = pos + way(g(DIR));
    let table = close(7u);
    let best = g(BEST);
    var put = free(front);
    if put { let w = into(cell(id, idx(front)), z0); put = w.ok && w.z >= z0; }
    let fill = inv(11u) + inv(3u) >= 1u;
    var m = 15u | (1u << 16u);
    if foe_at(front) || cow(front) || can_dig(block(front), best) { m |= 1u << 4u; }
    if inv(0u) >= 1u { m |= 1u << 5u; }
    if inv(1u) >= 2u { m |= 1u << 6u; }
    if inv(1u) >= 4u && put { m |= 1u << 7u; }
    if table && inv(1u) >= 3u && inv(2u) >= 2u && g(LEFT) == 0u { m |= 1u << 8u; }
    if table && inv(3u) >= 3u && inv(2u) >= 2u && g(LEFT + 1u) <= 131u { m |= 1u << 9u; }
    if table && inv(3u) >= 8u && put { m |= 1u << 10u; }
    if inv(5u) >= 1u && inv(4u) >= 1u && close(8u) { m |= 1u << 11u; }
    if table && inv(6u) >= 3u && inv(2u) >= 2u && g(LEFT + 2u) == 0u { m |= 1u << 12u; }
    if g(FLOOR) > 0u && can_mine(g(FLOOR) - 1u, best) { m |= 1u << 13u; }
    if g(ROOF) == 0u { if fill { m |= 1u << 14u; } } else if can_dig(g(ROOF) - 1u, best) { m |= 1u << 14u; }
    if flag(1u) && fill { m |= 1u << 15u; }
    if flag(5u) { // Life::can
        let stay = g(LIFE + 2u); let deep = g(LIFE + 15u) == 1u;
        if select(g(LIFE + 1u) >= 1200u, (g(LIFE + 4u) > 0u) && (stay < 6000u), (stay > 0u)) { m |= 1u << 17u; }
        if !deep && g(LIFE) <= 48u && (g(LIFE + 11u) >= 3u || (g(LIFE + 10u) >= 6u && g(LIFE + 12u) + 6u <= 36u)) { m |= 1u << 18u; }
        if g(LIFE + 14u) == 1u { m |= 1u << 19u; }
        if !deep { m |= 1u << 20u; }
    }
    return m;
}

fn go(k: u32) -> u32 {
    let n = near[id * KINDS + k];
    if n == NONE { return NONE; }
    let d = (n >> 16u) & 15u;
    return select(d, 4u, g(DIR) == d && !free(pos + way(d)));
}
fn explore() -> u32 {
    let first = select(8u, 9u, mouth() && cost(9u) < cost(8u));
    if cost(first) != NONE { return go(first); }
    if cost(10u) != NONE { return go(10u); }
    return go(9u);
}
fn guard() -> u32 {
    for (var d = 0u; d < 4u; d++) { if foe_at(pos + way(d)) { let a = select(d, 4u, g(DIR) == d); return select(NONE, a, ok(a)); } }
    if mouth() && g(ROOF) > 0u { return NONE; }
    let scared = danger();
    if !scared { return select(NONE, 15u, mouth() && flag(3u) && !covered() && ok(15u)); }
    if mouth() && ok(15u) { return 15u; }
    return select(NONE, 13u, ok(13u));
}
fn rise() -> u32 {
    let i = idx(pos);
    let lid = seen(id, i) > 0u && ((cell(id, i) >> 27u) & 1u) == 1u;
    if ok(14u) && !lid { return 14u; }
    let a = explore();
    return select(a, select(NONE, 13u, ok(13u)), a == NONE);
}
fn wander() -> u32 { // 前面放不下，換個有空位的方向
    for (var d = 0u; d < 4u; d++) { let w = way(d); if free(pos + w) && free(pos + w * 2) { return d; } }
    if ok(4u) { return 4u; }
    return explore();
}
fn bring_table() -> u32 {
    let enough = inv(1u) + inv(0u) * 4u >= 4u;
    let c = cost(6u);
    if c != NONE && (!enough || c <= 10u) { return go(6u); }
    if !enough { return NONE; }
    if inv(1u) < 4u { return 5u; }
    if ok(7u) { return 7u; }
    return wander();
}
fn bring_furnace() -> u32 {
    let enough = inv(3u) >= 8u;
    let c = cost(7u);
    if c != NONE && (!enough || c <= 10u) { return go(7u); }
    if !enough { return NONE; }
    if !close(7u) { return bring_table(); }
    if ok(10u) { return 10u; }
    return wander();
}
fn tool(make: u32) -> u32 {
    if ok(make) { return make | LAST; }
    if inv(2u) < 2u { return select(6u, 5u, inv(1u) < 2u); }
    return bring_table();
}
fn plan(t: u32) -> u32 {
    let wary = danger() || flag(3u);
    if (t == 0u || t == 5u || t > 10u) && covered() && wary { return select(16u, NONE, t == 0u); }
    let wood = inv(1u) + inv(0u) * 4u;
    let stick = select(0u, 2u, inv(2u) < 2u);
    let bench = select(4u, 0u, cost(6u) != NONE);
    if t <= 5u {
        var want = array(1u, 3u, 4u, 5u, 6u, 99u);
        var deep = array(100000, -100000, 50, 16, -50, 100000);
        if t < 5u && !can_mine(want[t], g(BEST)) { return NONE; }
        let front = pos + way(g(DIR));
        let a = go(t);
        if a == 4u && select(block(front) == want[t], cow(front), t == 5u) { return 4u | LAST; }
        if a != NONE { return a; }
        if (t == 0u || t == 5u) && mouth() { let r = rise(); return select(r, select(NONE, g(DIR), t == 5u), r == NONE); }
        if t < 5u && z0 - 512 > deep[t] && ok(13u) { return 13u; }
        let e = explore();
        return select(e, select(NONE, g(DIR), t == 5u), e == NONE);
    }
    if t == 6u {
        if g(LEFT) != 0u || wood < 3u + stick + bench { return NONE; }
        if ok(8u) { return 8u | LAST; }
        if stick > 0u { return select(6u, 5u, inv(1u) < 2u); }
        if !close(7u) { return bring_table(); }
        return select(NONE, 5u, inv(1u) < 3u);
    }
    if t == 7u { if g(LEFT + 1u) <= 131u && inv(3u) >= 3u && wood >= stick + bench { return tool(9u); } return NONE; }
    if t == 9u { if g(LEFT + 2u) == 0u && inv(6u) >= 3u && wood >= stick + bench { return tool(12u); } return NONE; }
    if t == 8u {
        if inv(5u) < 1u || inv(4u) < 1u || !(cost(7u) != NONE || (inv(3u) >= 8u && wood >= bench)) { return NONE; }
        if ok(11u) { return 11u | LAST; }
        return bring_furnace();
    }
    if t > 10u && mouth() { return rise(); }
    if !flag(5u) { return NONE; }
    let stay = g(LIFE + 2u);
    let over = g(LIFE + 4u) <= select(0u, 8u, stay > 0u) || stay + 150u >= 6000u;
    return (t - 10u + 17u) | select(0u, LAST, (t == 10u && over) || t == 11u);
}
fn next(t: u32) -> u32 {
    let a = guard();
    if a != NONE { return a; }
    let b = plan(t);
    if b == NONE || !ok(b & 255u) { return NONE; }
    return b;
}
fn tasks(all_: u32) -> u32 {
    var all = all_;
    if flag(5u) {
        let weak = bitcast<i32>(g(HP)) <= 10 || g(FOOD) <= 10u; // 死掉的時候血會是負的
        var no = 988u; // DONE
        if g(LIFE + 5u) == 0u && inv(0u) >= 64u { no |= 1u; }
        if g(LIFE + 6u) == 0u && inv(3u) >= 64u { no |= 2u; }
        if !(g(LIFE + 8u) < 4u && (g(FOOD) <= 14u || weak)) { no |= 32u; }
        all &= ~no;
        if g(LIFE + 15u) == 1u { all &= 5u << 10u; }
    }
    let rest = all & ~32u;
    return select(all, rest, flag(2u) && rest != 0u);
}

fn feed(k: u32, v: f32) { picked[id * OUT + 2u + TASKS + k] = bitcast<u32>(v); }
fn few(n: u32, much: f32) -> f32 { return f32(n) / (f32(n) + much); }
fn observe() {
    for (var k = 0u; k < INPUTS; k++) { feed(k, 0.0); }
    for (var k = 0u; k < KINDS; k++) { let c = cost(k); if c != NONE { feed(k * 2u, 1.0); feed(k * 2u + 1u, 8.0 / (8.0 + f32(c))); } }
    var p = KINDS * 2u;
    for (var k = 0u; k < 12u; k++) { if inv(k) > 0u { feed(p + k * 2u, min(f32(inv(k)) / 8.0, 2.0)); feed(p + k * 2u + 1u, 1.0); } }
    p += 24u;
    for (var k = 0u; k < 14u; k++) { if ((g(GOAL) >> k) & 1u) == 1u { feed(p + k, 1.0); } }
    p += 14u;
    feed(p, f32(bitcast<i32>(g(HP))) / 20.0);
    feed(p + 1u, f32(g(FOOD)) / 20.0);
    feed(p + 2u, f32(min(g(TICKS), 72000u)) / 72000.0);
    feed(p + 3u, f32(z0 - 512) / 64.0);
    if mouth() { feed(p + 4u, f32(i32(g(MOUTH)) - z0) / 64.0); }
    let hour = f32(g(CLOCK)) / 24000.0 * 6.283185307;
    feed(p + 5u, sin(hour)); feed(p + 6u, cos(hour));
    var far = 100000;
    for (var k = 0u; k < g(FOES); k++) { let d = abs(foe(k).xy - pos); far = min(far, max(d.x, d.y)); }
    if g(FOES) > 0u { feed(p + 7u, 1.0); feed(p + 8u, 4.0 / (4.0 + f32(far))); }
    if mouth() && g(ROOF) > 0u { feed(p + 9u, 1.0); }
    feed(p + 10u, f32(g(LEFT)) / 59.0); feed(p + 11u, f32(g(LEFT + 1u)) / 131.0); feed(p + 12u, f32(g(LEFT + 2u)) / 250.0);
    p += 13u;
    if flag(5u) {
        let l = LIFE;
        feed(p, 1.0); feed(p + 1u, few(g(l), 64.0)); feed(p + 2u, min(f32(g(l + 1u)) / 6000.0, 2.0)); feed(p + 3u, select(0.0, 1.0, g(l + 2u) > 0u));
        feed(p + 4u, few(g(l + 3u), 32.0)); feed(p + 5u, few(g(l + 4u), 32.0)); feed(p + 6u, few(g(l + 5u), 16.0)); feed(p + 7u, few(g(l + 6u), 32.0));
        feed(p + 8u, f32(g(l + 7u)) / 10.0); feed(p + 9u, few(g(l + 8u), 4.0)); feed(p + 10u, few(g(l + 9u), 6.0)); feed(p + 11u, few(g(l + 10u), 6.0));
        feed(p + 12u, f32(g(l + 11u)) / 36.0); feed(p + 13u, f32(g(l + 12u)) / 36.0); feed(p + 14u, f32(g(l + 13u)) / 80.0);
        feed(p + 15u, f32(g(l + 14u))); feed(p + 16u, f32(g(l + 15u)));
    }
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    id = gid.x;
    if id >= info.worlds { return; }
    at0 = id * EACH;
    pos = vec2(i32(g(X)), i32(g(Y)));
    z0 = i32(g(Z)); // 跟格子裡的高度一樣都加了 512
    can = actions();
    let out = id * OUT;
    picked[out] = can;
    var all = 0u;
    for (var t = 0u; t < TASKS; t++) {
        let a = next(t);
        picked[out + 2u + t] = a;
        if a != NONE { all |= 1u << t; }
    }
    picked[out + 1u] = tasks(all);
    observe();
}
