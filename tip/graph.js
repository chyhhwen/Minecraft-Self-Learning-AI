// 把程式和文件讀成一張關聯圖。在專案資料夾執行：node tip/graph.js
// 產出 tip/GRAPH_REPORT.md（重點）、tip/graph.json（資料）、docs/graph-data.js（網頁用的，圖在 docs/index.html#code）
// 產出的樣子參考 https://github.com/Graphify-Labs/graphify ，程式是自己寫的，不用安裝東西
const fs = require('fs'), path = require('path');
const root = path.join(__dirname, '..'), read = f => fs.readFileSync(path.join(root, f), 'utf8').replace(/\r\n/g, '\n');
const list = (d, e) => fs.readdirSync(path.join(root, d)).filter(f => f.endsWith(e)).sort().map(f => d + '/' + f);

const nodes = new Map(), links = new Map();
const add = n => { nodes.set(n.id, n); return n; };
/** how：found 是程式或文件裡真的寫著，guess 是用名字或文字像不像猜的 */
const link = (from, to, kind, how, why) => {
  if (from === to || !nodes.has(from) || !nodes.has(to)) return;
  const k = from + '>' + to + '>' + kind, l = links.get(k);
  if (l) l.n++; else links.set(k, { from, to, kind, how, n: 1, ...(why && { why }) });
};

// ---------- 程式
/** 註解和字串換成空白，長度不變，括號才數得對 */
function bare(s) {
  const out = [...s].length === s.length ? s.split('') : Array.from({ length: s.length }, (_, i) => s[i]);
  const wipe = (a, b) => { for (let i = a; i < b; i++) if (out[i] !== '\n') out[i] = ' '; };
  for (let i = 0; i < s.length; i++) {
    if (s.startsWith('//', i)) { let j = s.indexOf('\n', i); if (j < 0) j = s.length; wipe(i, j); i = j; continue; }
    if (s.startsWith('/*', i)) { let j = s.indexOf('*/', i + 2); j = j < 0 ? s.length : j + 2; wipe(i, j); i = j - 1; continue; }
    const raw = /^b?r(#*)"/.exec(s.slice(i, i + 8));
    if (raw && !/\w/.test(s[i - 1] ?? '')) { const e = '"' + raw[1]; let j = s.indexOf(e, i + raw[0].length); j = j < 0 ? s.length : j + e.length; wipe(i, j); i = j - 1; continue; }
    if (s[i] === '"') { let j = i + 1; while (j < s.length && s[j] !== '"') j += s[j] === '\\' ? 2 : 1; wipe(i, j + 1); i = j; continue; }
    const ch = /^'(\\(u\{[^}]*\}|x..|.)|[^\\'\n]{1,2})'/.exec(s.slice(i, i + 14));
    if (ch) { wipe(i, i + ch[0].length); i += ch[0].length - 1; }
  }
  return out.join('');
}
const close = (s, i) => { let d = 0; for (; i < s.length; i++) { if (s[i] === '{') d++; else if (s[i] === '}' && !--d) return i; } return s.length; };
/** 上面的 /// 註解 */
const note = (s, at) => { const l = s.slice(0, at).split('\n'); l.pop(); const d = []; while (l.length && /^\s*(\/\/\/|#\[)/.test(l.at(-1))) { const x = l.pop().trim(); if (x.startsWith('///')) d.unshift(x.slice(3).trim()); } return d.join('\n'); };
/** use 後面那串展開成 [完整路徑, 在這個檔叫什麼] */
function uses(t, pre = []) {
  const parts = []; let d = 0, b = '';
  for (const c of t) { if (c === '{') d++; if (c === '}') d--; if (c === ',' && !d) { parts.push(b); b = ''; } else b += c; }
  return [...parts, b].flatMap(p => {
    p = p.trim(); if (!p) return [];
    const g = p.indexOf('{');
    if (g >= 0) return uses(p.slice(g + 1, p.lastIndexOf('}')), [...pre, ...p.slice(0, g).split('::').map(x => x.trim()).filter(Boolean)]);
    const [a, as] = p.split(/\s+as\s+/), all = [...pre, ...a.split('::').map(x => x.trim())];
    if (all.at(-1) === 'self') all.pop();
    return [[all, as ?? all.at(-1)]];
  });
}

const say = new Map([...read('README.md').matchAll(/^- `([^`]+)`：(.*)$/gm)].map(m => [m[1], m[2].replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')]));
const files = ['src', 'bot/src', 'gpu/src'].flatMap(d => list(d, '.rs').map(f => ({ f, dir: d, mod: path.basename(f, '.rs') })));
for (const x of files) {
  x.src = read(x.f); x.code = bare(x.src);
  // 測試不算，免得測試用到的東西看起來像真的有人用
  for (const m of [...x.code.matchAll(/#\[cfg\(test\)\]\s*mod \w+\s*\{/g)]) { const e = close(x.code, m.index + m[0].length - 1); x.code = x.code.slice(0, m.index) + x.code.slice(m.index, e).replace(/[^\n]/g, ' ') + x.code.slice(e); }
  const top = x.src.split('\n').filter(l => l.startsWith('//!')).map(l => l.slice(3).trim()).join('\n');
  add({ id: x.f, kind: 'file', name: x.mod, file: x.f, line: 1, about: say.get(x.f) ?? top.split('\n')[0] ?? '', lines: x.src.split('\n').length });
  const line = at => x.src.slice(0, at).split('\n').length;
  x.impls = [...x.code.matchAll(/^\s*impl\b(?:<[^{]*?>)?\s+(?:[\w:<>,' ]+\s+for\s+)?&?(?:'\w+\s+)?(\w+)[^{;]*\{/gm), ...x.code.matchAll(/^\s*(?:pub(?:\([^)]*\))?\s+)?trait\s+(\w+)[^{;]*\{/gm)].map(m => ({ at: m.index, end: close(x.code, m.index + m[0].length - 1), type: m[1] }));
  x.fns = [...x.code.matchAll(/^[ \t]*(pub(?:\([^)]*\))? )?((?:const |async |unsafe )*)fn (\w+)/gm)].map(m => {
    let i = m.index + m[0].length, d = 0; for (; i < x.code.length; i++) { const c = x.code[i]; if ('(['.includes(c)) d++; if (')]'.includes(c)) d--; if (!d && (c === '{' || c === ';')) break; }
    const head = x.code.slice(m.index + m[0].length, i), own = x.impls.filter(p => p.at < m.index && m.index < p.end).at(-1)?.type;
    const start = m.index + m[0].search(/\S/), l = line(start), name = (own ? own + '::' : '') + m[3];
    let id = x.f + '#' + name; if (nodes.has(id)) id += '@' + l;
    add({ id, kind: 'fn', name, file: x.f, line: l, about: note(x.src, start), ...(m[1] && { open: true }) });
    return { id, name: m[3], own, self: /^\s*(<[^(]*>)?\s*\(\s*&?(?:'\w+\s+)?(?:mut\s+)?self\b/.test(head), at: m.index, end: x.code[i] === '{' ? close(x.code, i) : i };
  });
  x.types = [...x.code.matchAll(/^[ \t]*(pub(?:\([^)]*\))? )?(struct|enum|trait) (\w+)/gm)].map(m => {
    const start = m.index + m[0].search(/\S/), id = x.f + '#' + m[3];
    add({ id, kind: 'type', name: m[3], file: x.f, line: line(start), about: note(x.src, start), ...(m[1] && { open: true }) });
    return { id, name: m[3] };
  });
}
for (const x of files) for (const n of [...x.fns, ...x.types]) link(x.f, n.id, 'has', 'found');

const home = (dir, mod) => files.find(y => y.dir === dir && y.mod === mod);
/** 這個檔裡的一個名字指到哪：檔案、函式或型別 */
function names(x) {
  const m = new Map();
  for (const n of x.types) m.set(n.name, n.id);
  for (const n of x.fns) if (!n.own) m.set(n.name, n.id);
  for (const u of x.code.matchAll(/^[ \t]*(?:pub(?:\([^)]*\))? )?use ([^;]+);/gm)) for (const [p, as] of uses(u[1])) { const t = lead(x, p); if (t && as !== '*') m.set(as, t); }
  return m;
}
/** 從 crate:: 或 mc_self_learn:: 開始的路徑指到哪 */
function lead(x, p) {
  const dir = p[0] === 'crate' ? x.dir : p[0] === 'mc_self_learn' ? 'src' : null; if (!dir) return null;
  const y = home(dir, p[1]) ?? (p.length === 2 ? home(dir, 'main') : null); if (!y) return null;
  if (y.mod === p[1] && p.length === 2) return y.f;
  const n = p.at(-1), q = p.length > 3 ? p.at(-2) + '::' + n : n;
  return [y.f + '#' + q, y.f + '#' + n].find(i => nodes.has(i)) ?? null;
}
const COMMON = new Set('len get next push pop clone new iter map take min max load store contains run read write insert remove add find all any end last first name kind on is_empty clear extend sum count send lock unwrap start stop step save set reset fill split abs index show open close play look mark hash eq cmp default from into drop fmt build now seed fork below unit id at of pick'.split(' '));
const method = new Map(); for (const x of files) for (const f of x.fns) if (f.self && !COMMON.has(f.name)) method.set(f.name, [...(method.get(f.name) ?? []), { ...f, dir: x.dir }]);
for (const x of files) {
  const known = names(x);
  const who = at => x.fns.filter(f => f.at < at && at < f.end).at(-1)?.id ?? x.f;
  const mine = at => x.impls.filter(p => p.at < at && at < p.end).at(-1)?.type;
  const head = x.fns.map(f => f.at);
  for (const m of x.code.matchAll(/(?<![\w.:])((?:\w+::)*)(\w+)(?=\s*(?:::<[^()]*>)?\s*\()/g)) {
    if (/\bfn\s+$/.test(x.code.slice(Math.max(0, m.index - 6), m.index))) continue;
    const p = m[1].split('::').filter(Boolean), n = m[2]; let to = null;
    if (!p.length) to = known.get(n) ?? null;
    else if (p[0] === 'crate' || p[0] === 'mc_self_learn') to = lead(x, [...p, n]);
    else { const own = p.at(-1) === 'Self' ? mine(m.index) : null, base = own ? x.f + '#' + own : known.get(p[0]); if (base) { const i = (base.includes('#') ? base : base + '#' + p.slice(1).join('::')).replace(/#$/, '#') + (base.includes('#') || p.length > 1 ? '::' : '') + n; to = nodes.has(i) ? i : null; } }
    if (to && nodes.get(to).kind === 'fn') link(who(m.index), to, 'calls', 'found');
    else if (to && nodes.get(to).kind === 'type') link(who(m.index), to, 'uses', 'found');
  }
  // 沒有加括號就把函式當參數傳的，和用到的型別
  for (const m of x.code.matchAll(/(?<![\w.:])((?:\w+::)*)(\w+)\b(?!\s*[(!:])/g)) {
    const p = m[1].split('::').filter(Boolean), t = p[0] === 'crate' || p[0] === 'mc_self_learn' ? lead(x, [...p, m[2]]) : p.length === 1 && known.get(p[0])?.endsWith('.rs') ? known.get(p[0]) + '#' + m[2] : !p.length && /^[A-Z]/.test(m[2]) ? known.get(m[2]) : p.length ? known.get(p[0]) : null;
    if (!t || !nodes.has(t) || nodes.get(t).kind === 'file' || head.includes(m.index)) continue;
    const def = x.code.slice(Math.max(0, m.index - 8), m.index); if (/(struct|enum|trait|impl)\s+$/.test(def) || /^\s*use /.test(x.code.slice(x.code.lastIndexOf('\n', m.index) + 1, m.index))) continue;
    link(who(m.index), t, nodes.get(t).kind === 'fn' ? 'calls' : 'uses', 'found');
  }
  // 物件的方法：不知道物件是什麼型別。變數名字就是型別的小寫（ledger 是 Ledger）就連那個；不然只有一個同名的，而且這個檔提過那個型別才連，算推測
  for (const m of x.code.matchAll(/(?:\b(\w+))?\.(\w+)\s*\(/g)) { const all = (method.get(m[2]) ?? []).filter(f => f.dir === x.dir || f.dir === 'src'), named = all.filter(f => f.own.toLowerCase() === m[1]), c = named.length === 1 ? named : all; if (c.length === 1 && new RegExp('\\b' + c[0].own + '\\b').test(x.code)) link(who(m.index), c[0].id, 'calls', 'guess', named.length === 1 ? '變數名字就是那個型別' : '只有一個叫這個名字的方法'); }
}

// ---------- 文件：每一節一個點
const docs = ['README.md', ...fs.readdirSync(__dirname).filter(f => f.endsWith('.md') && f !== 'GRAPH_REPORT.md').sort().map(f => 'tip/' + f), 'gpu/README.md'].filter(f => fs.existsSync(path.join(root, f)));
const parts = [];
for (const f of docs) {
  const all = read(f), l = all.split('\n');
  add({ id: f, kind: 'doc', name: path.basename(f), file: f, line: 1, about: l.find(a => a && !a.startsWith('#'))?.replace(/\[([^\]]*)\]\([^)]*\)/g, '$1') ?? '', lines: l.length });
  let now = null, code = false;
  l.forEach((t, i) => {
    if (t.startsWith('```')) code = !code;
    const h = !code && /^##+ (.*)$/.exec(t);
    if (h) { let id = f + '#' + h[1]; if (nodes.has(id)) id += '@' + (i + 1); now = { id, text: '', title: h[1] }; parts.push(now); add({ id, kind: 'part', name: h[1], file: f, line: i + 1, about: '' }); link(f, id, 'has', 'found'); }
    else if (now) now.text += t + '\n';
  });
}
for (const p of parts) {
  const n = nodes.get(p.id); n.about = p.text.split('\n').find(t => /^[-\d>]|^[^\s|`#]/.test(t))?.replace(/^[-\d.> ]+/, '').replace(/\*\*|\[|\]\([^)]*\)/g, '').slice(0, 120) ?? '';
  if (/^檔案$/.test(p.title)) continue; // README 的檔案清單每個檔都有，連起來沒有意義
  for (const x of files) if (p.text.includes('`' + x.f + '`') || x.dir === 'bot/src' && new RegExp('(?<![\\w/])' + x.mod + '\\.rs').test(p.text)) link(p.id, x.f, 'tells', 'found');
  for (const d of docs) if (d !== n.file && new RegExp('\\]\\([^)]*' + path.basename(d).replace('.', '\\.') + '(#[^)]*)?\\)').test(p.text) && path.basename(d) !== 'README.md') link(p.id, d, 'tells', 'found');
}
// 規則和程式講的是不是同一件事：比兩個字一組的字重不重疊，少見的字分數高
const grams = s => { const c = new Map(); for (const w of s.match(/[\u4e00-\u9fff]+/g) ?? []) for (let i = 0; i + 1 < w.length; i++) { const g = w.slice(i, i + 2); c.set(g, (c.get(g) ?? 0) + 1); } return c; };
const talk = files.filter(x => x.dir === 'bot/src').map(x => ({ id: x.f, g: grams((nodes.get(x.f).about + '\n').repeat(6) + x.src.split('\n').filter(l => /^\s*\/\/[\/!]/.test(l)).join('\n')) }));
const rules = parts.filter(p => p.id.startsWith('tip/rules.md')).map(p => ({ id: p.id, g: grams((p.title + '\n').repeat(6) + p.text) }));
const seen = new Map(); for (const d of [...talk, ...rules]) for (const g of d.g.keys()) seen.set(g, (seen.get(g) ?? 0) + 1);
for (const d of [...talk, ...rules]) { let s = 0; for (const [g, n] of d.g) { const w = (1 + Math.log(n)) * Math.log((talk.length + rules.length) / seen.get(g)); d.g.set(g, w); s += w * w; } d.size = Math.sqrt(s) || 1; }
for (const r of rules) talk.map(t => { let s = 0; for (const [g, w] of r.g) s += w * (t.g.get(g) ?? 0); return [t.id, s / r.size / t.size]; }).sort((a, b) => b[1] - a[1]).slice(0, 3).filter(a => a[1] > .1).forEach(([id, s]) => link(r.id, id, 'tells', 'guess', `用字相似 ${s.toFixed(2)}`));

// ---------- 分群：檔案之間呼叫越多越靠近（Louvain，每次把一個檔搬到最合得來的那群）
const edges = [...links.values()], fileOf = id => nodes.get(id).file;
const between = new Map(), degree = new Map();
for (const e of edges) { const a = fileOf(e.from), b = fileOf(e.to); if (e.kind === 'has' || a === b || !a.endsWith('.rs') || !b.endsWith('.rs')) continue; const k = [a, b].sort().join('>'); between.set(k, (between.get(k) ?? 0) + 1); }
const pull = new Map(files.map(x => [x.f, new Map()])); for (const [k, n] of between) { const [a, b] = k.split('>'), w = Math.sqrt(n); pull.get(a).set(b, w); pull.get(b).set(a, w); }
const mass = f => [...pull.get(f).values()].reduce((a, b) => a + b, 0), total = files.reduce((s, x) => s + mass(x.f), 0) || 1;
const group = new Map(files.map(x => [x.f, x.f]));
for (let r = 0, moved = true; moved && r < 50; r++) {
  moved = false;
  for (const { f } of files) {
    const sum = new Map(), near = new Map(); for (const [g, c] of group) if (g !== f) sum.set(c, (sum.get(c) ?? 0) + mass(g));
    for (const [g, w] of pull.get(f)) near.set(group.get(g), (near.get(group.get(g)) ?? 0) + w);
    const gain = c => (near.get(c) ?? 0) - 1.15 * mass(f) * (sum.get(c) ?? 0) / total;
    let best = group.get(f), score = gain(best); for (const c of [...near.keys()].sort()) if (gain(c) > score + 1e-9) { best = c; score = gain(c); }
    if (best !== group.get(f)) { group.set(f, best); moved = true; }
  }
}
for (const e of edges) for (const id of [e.from, e.to]) if (e.kind !== 'has') degree.set(id, (degree.get(id) ?? 0) + 1);
const wide = new Map(files.map(x => [x.f, pull.get(x.f).size]));
const packs = [...Map.groupBy(files.map(x => x.f), f => group.get(f)).values()].map(all => all.sort((a, b) => mass(b) - mass(a))).sort((a, b) => b.length - a.length || mass(b[0]) - mass(a[0]));
const big = packs.filter(p => p.length > 1), alone = packs.filter(p => p.length === 1).flat();
const groups = big.map(p => ({ name: p.slice(0, 3).map(f => nodes.get(f).name).join('、'), files: p }));
if (alone.length) groups.push({ name: '單獨的檔案', files: alone });
groups.push({ name: '文件', files: docs, doc: true });
groups.forEach((g, i) => { for (const f of g.files) nodes.get(f).group = i; });
for (const n of nodes.values()) { n.group ??= nodes.get(n.file).group; n.links = degree.get(n.id) ?? 0; }

// ---------- 位置：先排檔案，再把函式一圈圈放在檔案旁邊。每次跑都一樣
const spots = [...files.map(x => x.f), ...docs], kids = Map.groupBy([...nodes.values()].filter(n => n.id !== n.file), n => n.file);
const wideOf = f => 26 + 7.4 * Math.sqrt(kids.get(f)?.length ?? 0);
const pos = new Map(spots.map((f, i) => { const g = nodes.get(f).group / groups.length * 2 * Math.PI, a = i * 2.4; return [f, { x: Math.cos(g) * 620 + Math.cos(a) * 160, y: Math.sin(g) * 460 + Math.sin(a) * 160 }]; }));
const tie = []; for (const [k, n] of between) tie.push([...k.split('>'), Math.log2(1 + n)]);
{ const m = new Map(); for (const e of edges) { const a = fileOf(e.from), b = fileOf(e.to); if (e.kind !== 'has' && a !== b && (nodes.get(a).kind === 'doc' || nodes.get(b).kind === 'doc')) m.set(a + '>' + b, (m.get(a + '>' + b) ?? 0) + .15); } for (const [k, w] of m) tie.push([...k.split('>'), w]); }
for (let t = 0; t < 900; t++) {
  const hot = 1 - t / 900, push = new Map(spots.map(f => [f, { x: 0, y: 0 }]));
  for (let i = 0; i < spots.length; i++) for (let j = i + 1; j < spots.length; j++) {
    const a = pos.get(spots[i]), b = pos.get(spots[j]), dx = a.x - b.x, dy = (a.y - b.y) * 1.35, d = Math.hypot(dx, dy) || 1, room = wideOf(spots[i]) + wideOf(spots[j]) + 26;
    const same = nodes.get(spots[i]).group === nodes.get(spots[j]).group, f = 5200 / (d * d) * (same ? 1 : 2.2) + (d < room ? (room - d) * .3 : 0), p = push.get(spots[i]), q = push.get(spots[j]);
    p.x += dx / d * f; p.y += dy / d * f; q.x -= dx / d * f; q.y -= dy / d * f;
  }
  for (const [a, b, w] of tie) { const p = pos.get(a), q = pos.get(b), dx = q.x - p.x, dy = q.y - p.y, k = .0016 * w * (nodes.get(a).group === nodes.get(b).group ? 3 : .7); push.get(a).x += dx * k; push.get(a).y += dy * k; push.get(b).x -= dx * k; push.get(b).y -= dy * k; }
  for (const f of spots) { const p = pos.get(f), d = push.get(f); d.x -= p.x * .004; d.y -= p.y * .007; const l = Math.hypot(d.x, d.y) || 1, s = Math.min(l, 26 * hot + 1) / l; p.x += d.x * s; p.y += d.y * s; }
}
for (const f of spots) {
  const p = pos.get(f); Object.assign(nodes.get(f), { x: Math.round(p.x), y: Math.round(p.y) });
  (kids.get(f) ?? []).sort((a, b) => b.links - a.links).forEach((n, i) => { const r = 19 + 7.4 * Math.sqrt(i), a = i * 2.39996; n.x = +(p.x + Math.cos(a) * r).toFixed(1); n.y = +(p.y + Math.sin(a) * r).toFixed(1); });
}

// ---------- 寫出去
const stamp = [...nodes.values()], count = k => stamp.filter(n => n.kind === k).length, found = edges.filter(e => e.kind !== 'has' && e.how === 'found').length, guess = edges.filter(e => e.how === 'guess').length;
const graph = { groups: groups.map(({ name, files, doc }) => ({ name, files, ...(doc && { doc }) })), nodes: stamp, links: edges };
fs.writeFileSync(path.join(__dirname, 'graph.json'), `{"groups":${JSON.stringify(graph.groups)},\n"nodes":[\n${stamp.map(n => JSON.stringify(n)).join(',\n')}\n],\n"links":[\n${edges.map(n => JSON.stringify(n)).join(',\n')}\n]}\n`);

const callers = new Map(); for (const e of edges) if (e.kind === 'calls' && e.how === 'found') callers.set(e.to, new Set([...(callers.get(e.to) ?? []), fileOf(e.from)]));
const one = s => (s || '').split('\n')[0].replace(/\|/g, '｜').slice(0, 80), show = n => `\`${n.kind === 'fn' || n.kind === 'type' ? nodes.get(n.file).name + '::' : ''}${n.name}\``;
const godFile = files.map(x => nodes.get(x.f)).sort((a, b) => wide.get(b.id) - wide.get(a.id) || b.links - a.links).slice(0, 8);
const godFn = stamp.filter(n => n.kind === 'fn').sort((a, b) => (callers.get(b.id)?.size ?? 0) - (callers.get(a.id)?.size ?? 0) || b.links - a.links).slice(0, 12);
// 兩個不同群的檔案之間只靠一條線連著，而且兩邊平常都連很多別的檔
const rare = edges.filter(e => e.kind === 'calls' && e.how === 'found' && fileOf(e.from) !== fileOf(e.to) && nodes.get(e.from).group !== nodes.get(e.to).group && between.get([fileOf(e.from), fileOf(e.to)].sort().join('>')) === 1)
  .map(e => ({ e, s: 1 / (1 + (callers.get(e.to)?.size ?? 0)) + 1 / (1 + Math.min(wide.get(fileOf(e.from)), wide.get(fileOf(e.to)))) })).sort((a, b) => b.s - a.s);
const odd = []; for (const r of rare) if (odd.filter(o => fileOf(o.e.to) === fileOf(r.e.to)).length < 1 && odd.length < 8) odd.push(r);
const edgesTo = new Set(edges.filter(e => e.kind === 'calls').map(e => e.to));
const lonely = stamp.filter(n => n.kind === 'fn' && !edgesTo.has(n.id) && !/(^|::)(main|fmt|default|from|drop|next|deref|deref_mut|build)$/.test(n.name));
const mute = stamp.filter(n => n.kind === 'fn' && !n.about && n.links >= 6).sort((a, b) => b.links - a.links);
const loops = [...between.keys()].filter(k => { const [a, b] = k.split('>'); const has = (p, q) => edges.some(e => e.kind !== 'has' && e.how === 'found' && fileOf(e.from) === p && fileOf(e.to) === q); return has(a, b) && has(b, a); });
const tight = loops.sort((a, b) => between.get(b) - between.get(a)).slice(0, 6), nm = f => '`' + (f.startsWith('bot/') || !files.some(y => y.f !== f && y.mod === nodes.get(f).name) ? nodes.get(f).name : f) + '`';
const doubt = edges.filter(e => e.kind === 'tells' && e.how === 'guess');
const bare2 = files.filter(x => x.dir === 'bot/src' && !doubt.some(e => e.to === x.f)).map(x => x.f);
fs.writeFileSync(path.join(__dirname, 'GRAPH_REPORT.md'), `# 專案關聯圖

由 \`node tip/graph.js\` 產生，不要手改。可以點的圖用瀏覽器開 [graph.html](graph.html)，資料在 [graph.json](graph.json)。格式參考 [graphify](https://github.com/Graphify-Labs/graphify)。

- ${files.length} 個程式檔、${count('fn')} 個函式、${count('type')} 個型別、${count('part')} 節文件。測試不算。
- ${found.toLocaleString('en')} 條找到的關係（程式或文件裡真的寫著），${guess} 條推測的（用名字或用字猜的，可能錯）。

## 大家都靠它

改這些檔最容易影響別的地方。

| 檔案 | 連到幾個檔 | 做什麼 |
|---|--:|---|
${godFile.map(n => `| ${show(n)} | ${wide.get(n.id)} | ${one(n.about)} |`).join('\n')}

| 函式 | 幾個檔在用 | 做什麼 |
|---|--:|---|
${godFn.map(n => `| ${show(n)} | ${callers.get(n.id)?.size ?? 0} | ${one(n.about) || '（沒寫說明）'} |`).join('\n')}

## 分成幾群

呼叫越多的檔案越會分在同一群，群名是裡面連最多的三個檔。

${groups.filter(g => !g.doc).map(g => `- **${g.name}**：${g.files.map(nm).join('、')}`).join('\n')}

## 想不到的關係

這兩個檔不同群，中間只有這一條。

${odd.map(({ e }) => `- ${show(nodes.get(e.from))} → ${show(nodes.get(e.to))}${one(nodes.get(e.to).about) ? '：' + one(nodes.get(e.to).about) : ''}`).join('\n')}

## 互相呼叫的檔案

兩邊都用到對方，改一邊要看另一邊。連最多的六對，一共 ${loops.length} 對。

${tight.map(k => { const [a, b] = k.split('>'); return `- ${nm(a)} 和 ${nm(b)}：${between.get(k)} 條`; }).join('\n')}

## 規則和程式的對應（推測）

看 \`tip/rules.md\` 的每一節和哪些檔的說明用字最像。

${[...Map.groupBy(doubt, e => e.from)].map(([p, all]) => `- ${nodes.get(p).name}：${all.map(e => nm(e.to)).join('、')}`).join('\n')}

## 可以問的問題

${[`為什麼 ${show(godFile[0])} 連到 ${wide.get(godFile[0].id)} 個檔？要不要拆開？`, `${nm(tight[0].split('>')[0])} 和 ${nm(tight[0].split('>')[1])} 互相呼叫，能不能只留一個方向？`, odd[0] && `${show(nodes.get(odd[0].e.from))} 為什麼要用 ${show(nodes.get(odd[0].e.to))}？`, mute[0] && `${mute.slice(0, 3).map(show).join('、')} 很多地方在用，但沒寫說明，它們做什麼？`, lonely.length && `有 ${lonely.length} 個函式找不到誰在用（可能是函式庫呼叫的，或用我認不出的寫法），像 ${lonely.slice(0, 3).map(show).join('、')}，還需要嗎？`, bare2.length && `${bare2.slice(0, 5).map(nm).join('、')} 對不到規則的哪一節，規則漏寫了嗎？`].filter(Boolean).map((q, i) => `${i + 1}. ${q}`).join('\n')}
`);

const slim = { g: graph.groups, n: stamp.map(n => ({ i: n.id, k: n.kind, t: n.name, f: n.file, l: n.line, a: n.about, g: n.group, d: n.links, x: n.x, y: n.y })) };
const at = new Map(stamp.map((n, i) => [n.id, i])); slim.e = edges.filter(e => e.kind !== 'has').map(e => [at.get(e.from), at.get(e.to), e.how === 'found' ? 0 : 1, e.why ?? 0]);
fs.writeFileSync(path.join(root, 'docs/graph-data.js'), `GRAPH(${JSON.stringify(slim)})\n`);
console.log(`檔 ${files.length}、函式 ${count('fn')}、型別 ${count('type')}、文件 ${count('part')} 節、找到 ${found}、推測 ${guess}、群 ${groups.length}、沒人用 ${lonely.length}`);

// 重播頁的「目前進度」：從 plan.md 的階段表和「正在做」「最近完成」產生，所以只要改 plan.md
{
  const plan = fs.readFileSync(path.join(__dirname, 'plan.md'), 'utf8').replaceAll('\r', ''), plain = s => s.replace(/\[([^\]]*)\]\([^)]*\)/g, '$1').replace(/\*\*|`/g, '');
  const list = name => [...(plan.split(name + '：\n')[1] ?? '').trimStart().split('\n\n')[0].matchAll(/^- (?:\*\*(.+?)\*\*：)?(.+)$/gm)].map(m => [plain(m[1] ?? ''), plain(m[2])]);
  const steps = [...plan.matchAll(/^\| (\d+)\. (.+?) \| (.+?) \|$/gm)].map(m => [plain(m[2]), plain(m[3])]);
  if (!steps.length || !list('正在做').length || !list('最近完成').length) throw new Error('plan.md 的進度讀不出來');
  fs.writeFileSync(path.join(__dirname, '../docs/progress.js'), 'window.PROGRESS=' + JSON.stringify({ steps, doing: list('正在做'), done: list('最近完成') }) + '\n');
}
