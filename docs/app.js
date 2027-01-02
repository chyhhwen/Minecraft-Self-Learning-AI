// 真伺服器重播和地獄追蹤，程式關聯圖在 graph.js。沒有編譯步驟：React 和 htm 都在 vendor/，直接點開檔案也能看
const { useState, useEffect, useLayoutEffect, useMemo, useRef, useCallback, memo } = React, html = htm.bind(React.createElement);
const two = n => String(n).padStart(2, '0'), clock = s => `${s >= 3600 ? (s / 3600 | 0) + ':' : ''}${two((s / 60 | 0) % 60)}:${two(s % 60 | 0)}`;
const date = s => { const d = new Date(s * 1000); return `${d.getMonth() + 1}/${d.getDate()} ${two(d.getHours())}:${two(d.getMinutes())}`; };
const span = s => s < 60 ? `${s} 秒` : `${(s / 60).toFixed(1)} 分鐘`;

// ---------- 讀紀錄
// 用 script 載入，用檔案開也行。每個檔都是 L("…")，清單是 LIST({…})
let D, rows = [];
window.L = l => rows.push(l); window.LIST = d => D = d;
const load = src => new Promise((ok, no) => { const s = document.createElement('script'); s.src = src; s.onload = () => { s.remove(); ok(); }; s.onerror = () => { s.remove(); no(new Error(`讀不到 ${src}`)); }; document.head.append(s); });
// 一次只讀一場，不然兩場的紀錄會混在一起
let queue = Promise.resolve();
const game = n => queue = queue.catch(() => {}).then(async () => { rows = []; await load(`games/${D.games[n].start}.js?${D.games[n].secs}`); return parse(rows); });
// 一筆：t 秒數、x y z、hp、food、hell、doing、mind、jump 是傳送過來的
function parse(lines) {
  const P = [], marks = []; let o = null;
  for (const l of lines) {
    const w = l.split('\t');
    if (l[0] === '#') continue;
    if (w[0] === '!') marks.push({ t: +w[1], what: w[2] });
    else if (w.length > 8) {
      const p = { t: +w[0], x: +w[1], y: +w[2], z: +w[3], hp: +w[4], food: w[5] === '' ? o?.food ?? null : +w[5], hell: w[6] === '1', doing: w[7] || o?.doing || '', mind: w[8] || o?.mind || '' };
      const far = o ? Math.hypot(p.x - o.x, p.z - o.z) : 0;
      // 舊紀錄兩筆隔很久，回家或逃跑時一下子差很遠就是傳送
      p.jump = !!o && (p.hell !== o.hell || far > 10 * (p.t - o.t) + 14 || far > 40 && /回家|逃離/.test(o.doing)); P.push(p); o = p;
    }
  }
  const Y = P.map(p => p.y);
  return { P, marks, end: Math.max(P.at(-1)?.t ?? 0, marks.at(-1)?.t ?? 0), hp: Math.max(20, Math.ceil(Math.max(...P.map(p => p.hp)))), low: Math.min(...Y, 60), high: Math.max(...Y, 70), events: events(P, marks) };
}
const result = k => {
  const s = k.find(m => m.startsWith('成績')), e = k.find(m => m.startsWith('這場結束'));
  return [s && (s.includes('過關') ? '過關' : '滿 1 小時，沒過關'), e && e.replace('這場結束：', '')].filter(Boolean).join('，') || '沒有寫結果';
};
// 她去做的大事。回過家才算下一趟
const WENT = { 地底狩獵: '去地底狩獵', 探險: '去探險', 往地底找岩漿: '往地底找岩漿', 做黑曜石: '去做黑曜石', 挖蓋東西的石頭: '到地底挖石頭', 挖沙子: '去挖沙子', 挖土: '去外面挖土', 砍木頭: '去砍木頭', 回收工作台和熔爐: '去收以前放的工作台和熔爐', 找材料: '出門找花和材料', 釣魚: '去釣魚', 養動物: '去顧動物', 跟村民交易: '跟村民交易', 練等級: '去練等級' };
const went = doing => WENT[doing] ?? (/^去(地獄|終界)/.test(doing) ? doing : undefined);
// 事情：成績和結束、躲怪物、血很少。連在一起的合成一件。bad 是危險
function events(P, marks) {
  // 每次回家都會記還差幾格，跟上一次一樣就不再列
  let same = '';
  const news = marks.filter(m => { if (!m.what.startsWith('蓋房子：')) return true; const again = m.what === same; same = m.what; return !again; });
  const E = news.map(m => ({ ...m, bad: /死了/.test(m.what) })); let was = -99, built = -999, low = false, did = '';
  P.forEach((p, i) => {
    if (/^(保命|逃離)/.test(p.doing)) { if (p.t - was > 20) E.push({ t: p.t, what: p.doing.replace('保命：', '') }); was = p.t; }
    // 蓋莊園、蓋城鎮、整地會一直輪流，十分鐘內都算同一件
    if (/^(蓋莊園|蓋城鎮|整地)$/.test(p.doing)) { if (p.t - built > 600) E.push({ t: p.t, what: '蓋房子和整地' }); built = p.t; }
    const what = went(p.doing); if (what && p.doing !== did) E.push({ t: p.t, what }); if (what || p.doing === '回家') did = p.doing;
    const l = p.hp <= 8; if (l && !low) E.push({ t: p.t, what: `血只剩 ${p.hp}`, bad: true }); low = l;
    const old = P[i - 1]?.hell; if (p.hell && !old) E.push({ t: p.t, what: '進地獄' }); if (!p.hell && old) E.push({ t: p.t, what: '從地獄回來' });
  });
  return E.sort((a, b) => a.t - b.t);
}
/** 最後一個 t 不超過 now 的 */
const at = (P, now) => { let a = 0, b = P.length - 1; while (a < b) { const m = a + b + 1 >> 1; P[m].t <= now ? a = m : b = m - 1; } return a; };

// ---------- 地獄的每一趟
const far = t => { const o = D.nether.gate ?? t.path[0].slice(1, 4); return Math.round(Math.max(...t.path.map(p => Math.hypot(p[1] - o[0], p[3] - o[2])))); };
const took = t => t.path.at(-1)[0] - t.path[0][0], low = t => Math.min(...t.path.map(p => p[4]));
// 一連上就在地獄、又離門很遠：上一趟斷線後接著的，不算新的一趟
const rest = t => t.path[0][0] < 10 && !!D.nether.gate && Math.hypot(t.path[0][1] - D.nether.gate[0], t.path[0][3] - D.nether.gate[2]) > 16;
const ended = t => t.end ?? (rest(t) ? '上一趟斷線，重連後回家' : '沒有記原因'), died = t => /死了/.test(t.end ?? '') || low(t) <= 0;

// ---------- 地圖
const wide = () => innerWidth > 900;
/** 沒被面板蓋住的地方，寬的畫面左邊和下面有東西 */
const clear = (W, H, foot) => wide() ? { l: 372, t: 48, r: W - 60, b: H - foot - 32 } : { l: 0, t: 30, r: W - 40, b: H };
const theme = () => { const s = getComputedStyle(document.documentElement); return n => s.getPropertyValue('--' + n).trim(); };
/** 一張可以拖、可以放大的地圖。paint 畫內容，spots 是要全部看得到的點，key 變了就重新對準，lock 是要跟著的點 */
function Map_({ name, paint, spots, fresh, lock, free, foot, tools, tap, hover, hint = '上面是北。', to }) {
  const ref = useRef(), view = useRef({ x: 0, z: 0, k: 1 }), drag = useRef(new Map()), draw = useRef();
  const fit = useCallback(() => {
    const r = ref.current.getBoundingClientRect(), c = clear(r.width, r.height, foot), X = spots.map(p => p[0]), Z = spots.map(p => p[1]);
    if (!X.length) return;
    const [a, b, d, e] = [Math.min(...X), Math.max(...X), Math.min(...Z), Math.max(...Z)];
    view.current = { x: (a + b) / 2, z: (d + e) / 2, k: Math.max(.05, Math.min(10, (c.r - c.l - 70) / (b - a + 1), (c.b - c.t - 50) / (e - d + 1))) };
  }, [spots, foot]);
  draw.current = () => {
    const c = ref.current, r = c.getBoundingClientRect(), d = devicePixelRatio || 1, [W, H] = [r.width, r.height], x = c.getContext('2d'), v = view.current, col = theme(), m = clear(W, H, foot);
    if (c.width !== Math.round(W * d) || c.height !== Math.round(H * d)) { c.width = Math.round(W * d); c.height = Math.round(H * d); }
    if (lock) { v.x = lock[0]; v.z = lock[1]; }
    const mx = (m.l + m.r) / 2, mz = (m.t + m.b) / 2, sx = n => (n - v.x) * v.k + mx, sz = n => (n - v.z) * v.k + mz;
    x.setTransform(d, 0, 0, d, 0, 0); x.fillStyle = col('land'); x.fillRect(0, 0, W, H); x.font = '12px ' + getComputedStyle(document.body).fontFamily;
    const step = [10, 20, 50, 100, 200, 500, 1000, 2000, 5000].find(s => s * v.k >= 90) ?? 10000;
    const lines = map => {
      x.lineWidth = 1; x.strokeStyle = map ? '#0000001f' : col('grid'); x.fillStyle = map ? col('ink') : col('dim');
      const mark = (n, a, b) => { if (map) { x.save(); x.lineJoin = 'round'; x.lineWidth = 3; x.strokeStyle = col('land'); x.strokeText(n, a, b); x.restore(); } x.fillText(n, a, b); };
      for (let n = Math.ceil((v.x - mx / v.k) / step) * step; sx(n) < W; n += step) { x.beginPath(); x.moveTo(sx(n), 0); x.lineTo(sx(n), H); x.stroke(); if (sx(n) > m.l && sx(n) < m.r - 20) mark(n, sx(n) + 4, m.b - 4); }
      for (let n = Math.ceil((v.z - mz / v.k) / step) * step; sz(n) < H; n += step) { x.beginPath(); x.moveTo(0, sz(n)); x.lineTo(W, sz(n)); x.stroke(); if (sz(n) > m.t + 12 && sz(n) < m.b - 24) mark(n, m.l + 4, sz(n) - 4); }
    };
    const word = (s, a, b, left = a > m.r - 110) => { x.textAlign = left ? 'right' : 'left'; const o = left ? -12 : 12; x.font = '600 ' + x.font.replace('600 ', ''); x.lineJoin = 'round'; x.lineWidth = 4; x.strokeStyle = col('land'); x.strokeText(s, a + o, b + 4); x.fillStyle = col('ink'); x.fillText(s, a + o, b + 4); x.textAlign = 'left'; };
    const dot = (a, b, c, r = 7) => { x.beginPath(); x.arc(a, b, r + 3, 0, 7); x.fillStyle = '#fff'; x.shadowColor = '#0006'; x.shadowBlur = 6; x.fill(); x.shadowBlur = 0; x.beginPath(); x.arc(a, b, r, 0, 7); x.fillStyle = c; x.fill(); };
    const cross = (a, b) => { x.lineCap = 'round'; for (const [c, w] of [[col('land'), 7], [col('red'), 3.5]]) { x.strokeStyle = c; x.lineWidth = w; x.beginPath(); x.moveTo(a - 6, b - 6); x.lineTo(a + 6, b + 6); x.moveTo(a + 6, b - 6); x.lineTo(a - 6, b + 6); x.stroke(); } x.lineCap = 'butt'; };
    paint({ x, sx, sz, k: v.k, W, H, col, lines, word, dot, cross, again: () => draw.current() });
  };
  useLayoutEffect(() => { fit(); draw.current(); }, [fresh]);
  // 移到指定的地方：to 是 [x, z, 至少放多大]
  useLayoutEffect(() => { if (to) { const v = view.current; v.x = to[0]; v.z = to[1]; v.k = Math.max(v.k, to[2]); draw.current(); } }, [to]);
  /** 畫面上的一點在圖上的哪裡 */
  const spot = e => { const r = ref.current.getBoundingClientRect(), m = clear(r.width, r.height, foot), v = view.current; return [(e.clientX - r.left - (m.l + m.r) / 2) / v.k + v.x, (e.clientY - r.top - (m.t + m.b) / 2) / v.k + v.z, v.k]; };
  const down = useRef();
  useLayoutEffect(() => draw.current());
  useEffect(() => {
    const c = ref.current, again = () => draw.current(), dark = matchMedia('(prefers-color-scheme:dark)'), see = new ResizeObserver(again);
    see.observe(c); dark.addEventListener('change', again);
    // React 的 wheel 不能擋捲動，所以自己掛
    const wheel = e => { e.preventDefault(); const r = c.getBoundingClientRect(); zoom.current(Math.exp(-e.deltaY * .0015), e.clientX - r.left, e.clientY - r.top); };
    c.addEventListener('wheel', wheel, { passive: false });
    return () => { see.disconnect(); dark.removeEventListener('change', again); c.removeEventListener('wheel', wheel); };
  }, []);
  // 在 (a, b) 那點放大，那點不動。跟著她的時候中心不動
  const zoom = useRef(); zoom.current = (by, a, b) => {
    const r = ref.current.getBoundingClientRect(), m = clear(r.width, r.height, foot), v = view.current, k = Math.min(40, Math.max(.05, v.k * by));
    if (!lock && a !== undefined) { const [p, q] = [a - (m.l + m.r) / 2, b - (m.t + m.b) / 2]; v.x += p / v.k - p / k; v.z += q / v.k - q / k; }
    v.k = k; draw.current();
  };
  const slide = (a, b) => { free?.(); view.current.x -= a / view.current.k; view.current.z -= b / view.current.k; draw.current(); };
  const move = e => {
    const all = drag.current, was = all.get(e.pointerId); if (!was) return hover?.(...spot(e));
    const two = [...all.entries()].find(([i]) => i !== e.pointerId)?.[1], r = ref.current.getBoundingClientRect();
    if (two) { const d = p => Math.hypot(p[0] - two[0], p[1] - two[1]); zoom.current(d([e.clientX, e.clientY]) / Math.max(1, d(was)), (e.clientX + two[0]) / 2 - r.left, (e.clientY + two[1]) / 2 - r.top); }
    else slide(e.clientX - was[0], e.clientY - was[1]);
    all.set(e.pointerId, [e.clientX, e.clientY]);
  };
  const key = e => { const d = { ArrowLeft: [60, 0], ArrowRight: [-60, 0], ArrowUp: [0, 60], ArrowDown: [0, -60] }[e.key]; if (d) { e.preventDefault(); slide(...d); } else if (e.key === '+' || e.key === '=') zoom.current(1.4); else if (e.key === '-') zoom.current(1 / 1.4); };
  return html`<canvas ref=${ref} className="map" tabIndex="0" role="application" aria-label=${`${name}，${hint}方向鍵移動，加減鍵縮放`} onKeyDown=${key}
      onPointerLeave=${() => hover?.()} onPointerDown=${e => { down.current = drag.current.size ? null : [e.clientX, e.clientY]; drag.current.set(e.pointerId, [e.clientX, e.clientY]); e.currentTarget.setPointerCapture(e.pointerId); }} onPointerMove=${move}
      onPointerUp=${e => { drag.current.delete(e.pointerId); const d = down.current; if (d && Math.hypot(e.clientX - d[0], e.clientY - d[1]) < 5) tap?.(...spot(e)); }} onPointerCancel=${e => drag.current.delete(e.pointerId)}></canvas>
    <div className="tools card"><${Icon} name="放大" d="M12 5v14M5 12h14" onClick=${() => zoom.current(1.4)} /><${Icon} name="縮小" d="M5 12h14" onClick=${() => zoom.current(1 / 1.4)} />
      <${Icon} name="看全部" d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" onClick=${() => { free?.(); fit(); draw.current(); }} />${tools}</div>`;
}
const Icon = ({ name, d, on, onClick, disabled, className = '' }) => html`<button className=${`icon ${className}`} aria-label=${name} title=${name} aria-pressed=${on} disabled=${disabled} onClick=${onClick}><svg viewBox="0 0 24 24" aria-hidden="true"><path d=${d} /></svg></button>`;
const Seg = ({ name, all, now, pick }) => html`<div className="seg" role="group" aria-label=${name}>${all.map(([k, s]) => html`<button key=${k} aria-pressed=${k === now} onClick=${() => pick(k)}>${s}</button>`)}</div>`;
const Facts = ({ all }) => html`<dl className="facts num">${all.filter(Boolean).map(([k, v]) => html`<${React.Fragment} key=${k}><dt>${k}</dt><dd>${v}</dd><//>`)}</dl>`;

// ---------- 一場的重播
const Events = memo(({ all, near, go }) => {
  const box = useRef();
  // 播到哪一件，那件就捲進來。只捲清單，不捲整頁
  useEffect(() => { const b = box.current, e = b?.querySelector('.at'); if (!e || !wide()) return; const [p, q] = [b.getBoundingClientRect(), e.getBoundingClientRect()]; if (q.top < p.top + 40 || q.bottom > p.bottom) b.scrollTop += q.top - p.top - p.height / 3; }, [near]);
  return html`<div className="scroll" ref=${box}><h2>發生的事</h2>${all.length ? html`<ul>${all.map((e, i) => html`<li key=${i}><button className=${`row num${i === near ? ' at' : ''}${e.bad ? ' bad' : ''}`} aria-current=${i === near ? 'true' : undefined} onClick=${() => go(e.t)}><time>${clock(e.t)}</time><span>${e.bad ? '⚠ ' : ''}${e.what}</span></button></li>`)}</ul>` : html`<p className="empty">這場沒有特別的事</p>`}</div>`;
});
/** 血量和高度畫成階梯，一格寬是一秒 */
const steps = (P, key, lo, hi, end) => { const y = v => (44 - (v - lo) / (hi - lo || 1) * 42).toFixed(1); return `M0 ${y(P[0][key])}` + P.slice(1).map(p => `H${p.t}V${y(p[key])}`).join('') + `H${end}`; };
const Lines = memo(({ g }) => html`<${React.Fragment}>${[['hp', 0, g.hp], ['y', g.low, g.high]].map(([k, lo, hi]) => html`<svg key=${k} viewBox=${`0 0 ${g.end || 1} 46`} preserveAspectRatio="none" aria-hidden="true"><path className="base" d=${`M0 45H${g.end}`} /><path d=${steps(g.P, k, lo, hi, g.end)} /></svg>`)}
  <div className="ticks">${g.events.filter(e => e.bad).map((e, i) => html`<i key=${i} style=${{ left: `${e.t / (g.end || 1) * 100}%` }}></i>`)}</div><//>`);
function Timeline({ g, p, now, go }) {
  const [tip, setTip] = useState(null), q = tip === null ? null : g.P[at(g.P, tip)], left = t => `${t / (g.end || 1) * 100}%`;
  const over = e => { const r = e.currentTarget.getBoundingClientRect(); setTip(Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)) * g.end); };
  return html`<div className="time num"><div className="names"><span>血量<b>${p.hp}</b></span><span>高度<b>${p.y}</b></span></div>
    <div className="lines" onPointerMove=${over} onPointerLeave=${() => setTip(null)}><${Lines} g=${g} /><div className="head" style=${{ left: left(now) }}></div>
      <input type="range" min="0" max=${g.end} step="1" value=${now | 0} aria-label="時間" aria-valuetext=${`${clock(now)}，血量 ${p.hp}，高度 ${p.y}`} onChange=${e => go(+e.target.value)} />
      ${q && html`<div className="hair" style=${{ left: left(tip) }}></div><div className="tip" style=${{ left: `clamp(110px, ${left(tip)}, calc(100% - 110px))` }}><strong>血 ${q.hp}　高度 ${q.y}</strong>　${clock(tip)}</div>`}</div></div>`;
}
function Table({ g, close }) {
  const ref = useRef(); useEffect(() => { ref.current.showModal(); }, []);
  return html`<dialog ref=${ref} onClose=${close} onClick=${e => e.target === ref.current && ref.current.close()} aria-label="每分鐘一筆"><header><h2>每分鐘一筆</h2><button className="text" onClick=${() => ref.current.close()}>完成</button></header>
    <div tabIndex="0"><table className="num"><thead><tr>${['時間', '座標', '血量', '飽食', '在做什麼'].map(h => html`<th key=${h} scope="col">${h}</th>`)}</tr></thead><tbody>${Array.from({ length: Math.floor(g.end / 60) + 1 }, (_, m) => { const p = g.P[at(g.P, m * 60)]; return html`<tr key=${m}><td>${clock(m * 60)}</td><td>${p.x} ${p.y} ${p.z}</td><td>${p.hp}</td><td>${p.food ?? '—'}</td><td>${p.doing}</td></tr>`; })}</tbody></table></div></dialog>`;
}
/** 做到哪裡，內容由 tip/graph.js 從 plan.md 產生 */
function Progress({ close }) {
  const ref = useRef(), P = window.PROGRESS; useEffect(() => { ref.current.showModal(); }, []);
  const list = (name, all) => html`<h3>${name}</h3><dl>${all.map(([a, b]) => html`<div key=${a}><dt>${a}</dt><dd>${b}</dd></div>`)}</dl>`;
  return html`<dialog ref=${ref} onClose=${close} onClick=${e => e.target === ref.current && ref.current.close()} aria-label="目前進度"><header><h2>目前進度</h2><button className="text" onClick=${() => ref.current.close()}>完成</button></header>
    <div className="plan" tabIndex="0">${list('最近完成', P.done)}${list('正在做', P.doing)}${list('階段', P.steps)}</div></dialog>`;
}
/** 她最近一次穿的和帶的，bot 每 5 分鐘存一次 docs/gear.js */
function Gear({ close }) {
  const ref = useRef(), G = window.GEAR; useEffect(() => { ref.current.showModal(); }, []);
  const name = s => s.name ?? s.id.replaceAll('_', ' ');
  const item = (s, where, k) => html`<div key=${k}><dt>${where && html`<small>${where}</small>`}${s ? name(s) : '沒有'}${s?.n > 1 ? ` ×${s.n}` : ''}</dt><dd>${s?.ench && html`<p className="ench">${s.ench.map(([a, n]) => html`<span key=${a}>${a} ${n}</span>`)}</p>`}${s?.plus && html`<p>${s.plus.join('、')}</p>`}${s?.most && html`<p>還能用 ${s.left ?? 0} / ${s.most} 次</p>`}${s?.lore && html`<details><summary>伺服器寫的說明</summary>${s.lore.map((l, i) => html`<p key=${i}>${l}</p>`)}</details>`}</dd></div>`;
  const good = G.bag.filter(s => s.ench || s.most || s.name), rest = G.bag.filter(s => !good.includes(s));
  return html`<dialog ref=${ref} onClose=${close} onClick=${e => e.target === ref.current && ref.current.close()} aria-label="她的裝備"><header><h2>她的裝備</h2><button className="text" onClick=${() => ref.current.close()}>完成</button></header>
    <div className="plan" tabIndex="0"><p className="when">${date(G.at)} 的樣子</p><h3>穿著的</h3><dl>${G.worn.map((s, i) => item(s, ['頭', '身體', '腿', '腳', '左手'][i], i))}</dl>${good.length > 0 && html`<h3>背包裡的工具和武器</h3><dl>${good.map((s, i) => item(s, '', i))}</dl>`}${rest.length > 0 && html`<h3>其他</h3><p className="when">${rest.map(s => `${name(s)} ×${s.n}`).join('、')}</p>`}</div></dialog>`;
}
/** 到現在打了幾場、打倒幾隻，精英怪另外算 */
const fights = (marks, now) => { const all = marks.filter(m => m.t <= now && m.what.startsWith('打架：')), won = all.filter(m => m.what.endsWith('打倒了')), elite = won.filter(m => m.what.startsWith('打架：精英')).length; return all.length ? `${all.length} 場，打倒 ${won.length} 隻${elite ? `（精英怪 ${elite}）` : ''}` : ''; };
/** 上一次回家時算的：莊園和外面還差幾格 */
const owed = (marks, now) => marks.filter(m => m.t <= now).map(m => m.what.match(/要挖 (\d+) 格、放 (\d+) 格，外面還有 (\d+) 格/)).filter(Boolean).at(-1);
function Replay({ n, pick, tabs, start }) {
  const [g, setG] = useState(null), [bad, setBad] = useState(''), [now, setNow] = useState(0), [on, setOn] = useState(false), [fast, setFast] = useState(60), [follow, setFollow] = useState(false), [table, setTable] = useState(false), [map, setMap] = useState(true);
  useEffect(() => { let live = true; setOn(false); setBad(''); game(n).then(a => { if (!live) return; if (a.P.length < 2) return setBad('這場太短，沒有路線可以看'); setG({ ...a, n }); setNow(Math.min(start ?? 0, a.end)); }, e => live && setBad(e.message)); return () => { live = false; }; }, [n, start]);
  useEffect(() => { if (!on || !g) return; let last = performance.now(), id; const tick = t => { const d = Math.min(t - last, 100); last = t; setNow(v => Math.min(g.end, v + d / 1000 * fast)); id = requestAnimationFrame(tick); }; id = requestAnimationFrame(tick); return () => cancelAnimationFrame(id); }, [on, fast, g]);
  useEffect(() => { if (g && now >= g.end) setOn(false); }, [now, g]);
  const go = useCallback(t => { setNow(t); setOn(false); }, []), i = g ? at(g.P, now) : 0, p = g?.P[i];
  const spots = useMemo(() => g ? g.P.filter(q => q.hell === p.hell).map(q => [q.x, q.z]) : [], [g, p?.hell]);
  const near = useMemo(() => g ? g.events.findLastIndex(e => e.t <= now) : -1, [g, now | 0]);
  // 在地底就把地面壓暗，上面畫她那一層
  const deep = !!p && !p.hell && p.y < 56, land = map && ground.any() && !!g, layer = p?.hell ? 'n' : deep ? 'u' : 'o', when = g ? D.games[g.n].start + now : 0;
  const paint = ({ x, sx, sz, k, W, H, col, lines, word, dot, cross, again }) => {
    if (land) {
      const at = { x, sx, sz, k, W, H, again }; if (!p.hell) ground.show(at, 'o', when);
      if (layer !== 'o') { if (deep) { x.fillStyle = '#000000a6'; x.fillRect(0, 0, W, H); } ground.show(at, layer, when); }
    }
    lines(land); if (!g) return;
    const path = (from, to, color, w) => { for (const jump of [false, true]) { x.beginPath(); x.strokeStyle = color; x.lineWidth = jump ? 1.5 : w; x.setLineDash(jump ? [4, 6] : []); x.lineJoin = 'round'; for (let n = from + 1; n <= to; n++) { const a = g.P[n - 1], b = g.P[n]; if (a.hell !== p.hell || b.hell !== p.hell || b.jump !== jump) continue; x.moveTo(sx(a.x), sz(a.z)); x.lineTo(sx(b.x), sz(b.z)); } x.stroke(); } x.setLineDash([]); };
    if (land) { path(i, g.P.length - 1, '#ffffffb3', 1.5); path(0, i, '#fff', 5); path(0, i, '#0a60c9', 2.5); } else { path(i, g.P.length - 1, col('soon'), 1.5); path(0, i, col('blue'), 2.5); }
    if (D.home && !p.hell) { const a = sx(D.home[0]), b = sz(D.home[2]); x.fillStyle = col('ink'); x.strokeStyle = col('land'); x.lineWidth = 3; x.beginPath(); x.moveTo(a - 9, b - 1); x.lineTo(a, b - 10); x.lineTo(a + 9, b - 1); x.lineTo(a + 6, b - 1); x.lineTo(a + 6, b + 7); x.lineTo(a - 6, b + 7); x.lineTo(a - 6, b - 1); x.closePath(); x.stroke(); x.fill(); word('現在的家', a, b); }
    const e = g.marks.find(m => /死了/.test(m.what)), z = g.P.at(-1);
    if (e && z.hell === p.hell) { const a = sx(z.x), b = sz(z.z); cross(a, b); word(e.t - z.t > 5 ? '最後記到這裡，之後死了' : '死在這裡', a, b + 14); }
    dot(sx(p.x), sz(p.z), col('blue'));
  };
  const left = g && owed(g.marks, now), fought = g && fights(g.marks, now), G = D.games;
  return html`<${Map_} name="她走過的路線" paint=${paint} spots=${spots} fresh=${g ? `${g.n} ${start} ${p.hell}` : ''} lock=${follow && p ? [p.x, p.z] : null} free=${() => setFollow(false)} foot=${178} tools=${html`<${Icon} name="跟著她" d="M20 4 4 11l7 2 2 7z" on=${follow} onClick=${() => setFollow(!follow)} />${ground.any() && html`<${Icon} name="底圖" d="M9 4 3 6v14l6-2 6 2 6-2V4l-6 2zM9 4v14M15 6v14" on=${map} onClick=${() => setMap(!map)} />`}`} />
    <p className=${`where${land ? ' on land' : ''}`}><span><i></i>走過的</span><span><i className="later"></i>之後會走的</span><span><i className="jump"></i>傳送</span>${p?.hell && html`<span>這裡是地獄</span>`}${land && html`<span>${deep ? '在地底，' : ''}${ground.from(layer, p.x, p.z, when) ? `地圖是 ${ground.from(layer, p.x, p.z, when)} 的樣子` : '這裡還沒有地圖'}</span>`}</p>
    ${g && html`<section className="play card" aria-label="播放"><div className="bar">
      <${Icon} className="go" name=${on ? '暫停' : '播放'} d=${on ? 'M8 5v14M16 5v14' : 'M8 5l11 7-11 7z'} onClick=${() => { if (!on && now >= g.end) setNow(0); setOn(!on); }} />
      <p className="clock num">${clock(now)} <small>/ ${clock(g.end)}</small></p><span className="space"></span><button className="text" onClick=${() => { setOn(false); setTable(true); }}>用表格看</button>
      <${Seg} name="播放速度" all=${[[10, '10 倍'], [60, '60 倍'], [300, '300 倍']]} now=${fast} pick=${setFast} /></div>
      <${Timeline} g=${g} p=${p} now=${now} go=${go} /></section>`}
    <aside className="side card"><div className="top">${tabs}<div className="pick">
        <${Icon} name="前一場" d="M15 5l-7 7 7 7" disabled=${n >= G.length - 1} onClick=${() => pick(n + 1)} />
        <select value=${n} aria-label="哪一場" onChange=${e => pick(+e.target.value)}>${G.map((a, k) => html`<option key=${a.start} value=${k}>${date(a.start)}　${Math.round(a.secs / 60)} 分鐘　${result(a.marks)}</option>`)}</select>
        <${Icon} name="後一場" d="M9 5l7 7-7 7" disabled=${n <= 0} onClick=${() => pick(n - 1)} /></div></div>
      ${bad ? html`<p className="now" role="status">${bad}</p>` : !g ? html`<p className="now" role="status">讀取中…</p>` : html`<div className="now"><h1>${p.doing || '沒有記'}</h1><p className="mind">${p.mind && `「${p.mind}」`}</p>
        <${Facts} all=${[['飽食', p.food === null ? '這時沒記' : `${p.food} / 20`], ['座標', `${p.x} / ${p.y} / ${p.z}`], left && ['莊園還差', `${+left[1] + +left[2]} 格`], left && ['外面還差', `${(+left[3]).toLocaleString()} 格`], fought && ['打架', fought], ['這場結果', result(g.marks.map(m => m.what))]]} /></div>
      <${Events} all=${g.events} near=${near} go=${go} />`}</aside>
    ${table && html`<${Table} g=${g} close=${() => setTable(false)} />`}`;
}

// ---------- 地獄追蹤
function Nether({ tabs, watch }) {
  const N = D.nether, T = N.trips, [one, setOne] = useState(0), [map, setMap] = useState(true), have = ground.has('n'), land = map && have, t = T[one], day = ground.from('n', t.path[0][1], t.path[0][3], Date.now() / 1000), n = D.games.findIndex(g => g.start === t.start);
  const spots = useMemo(() => [...T.flatMap(t => t.path.map(p => [p[1], p[3]])), ...(N.fort ? [[N.fort[0], N.fort[2]]] : [])], []);
  const paint = ({ x, sx, sz, k, W, H, col, lines, word, dot, cross, again }) => {
    x.fillStyle = col('seen'); for (const [a, b] of N.seen) x.fillRect(sx(a * 16), sz(b * 16), 16 * k + .5, 16 * k + .5); if (land) ground.show({ x, sx, sz, k, W, H, again }, 'n', Date.now() / 1000); lines(land);
    const path = (t, c, w) => { x.beginPath(); x.strokeStyle = c; x.lineWidth = w; x.lineJoin = 'round'; t.path.forEach((p, n) => x[n ? 'lineTo' : 'moveTo'](sx(p[1]), sz(p[3]))); x.stroke(); };
    T.forEach((t, n) => { if (n !== one) path(t, land ? '#ffffffb3' : col('soon'), 1.5); }); if (land) { path(t, '#fff', 5.5); path(t, '#0a60c9', 3); } else path(t, col('blue'), 3);
    const e = t.path.at(-1), a = sx(e[1]), b = sz(e[3]), o = N.gate && [sx(N.gate[0]), sz(N.gate[2])];
    // 終點在門的右邊就把門的字放左邊，才不會疊在一起
    const box = (a, b, s, left) => { x.fillStyle = col('ink'); x.strokeStyle = col('land'); x.lineWidth = 3; x.beginPath(); x.rect(a - 6, b - 8, 12, 16); x.stroke(); x.fill(); word(s, a, b, left); };
    if (o) box(...o, '傳送門', a > o[0] && a - o[0] < 110); if (N.fort) box(sx(N.fort[0]), sz(N.fort[2]), '要塞');
    if (died(t)) { cross(a, b); word('死在這裡', a, b + 14); } else if (!o || Math.hypot(a - o[0], b - o[1]) > 24) { dot(a, b, col('blue')); word('這趟走到這裡', a, b); }
  };
  return html`<${Map_} name="她在地獄走過的路線" paint=${paint} spots=${spots} fresh="nether" foot=${0} tools=${have && html`<${Icon} name="底圖" d="M9 4 3 6v14l6-2 6 2 6-2V4l-6 2zM9 4v14M15 6v14" on=${map} onClick=${() => setMap(!map)} />`} />
    <p className=${`where${land ? ' on land' : ''}`}><span><i></i>選到的這趟</span><span><i className="later"></i>其他趟</span><span>深色格子是找要塞時看過的地方</span>${!have ? html`<span>還沒有地圖，她下次進地獄就會開始記</span>` : land && html`<span>${day ? `這趟出發的地方是 ${day} 的樣子` : '這趟出發的地方還沒有地圖'}</span>`}</p>
    <aside className="side card"><div className="top">${tabs}</div>
      <div className="now"><h1>${N.fort ? '找到要塞了' : '還沒找到要塞'}</h1><${Facts} all=${[['進去過', `${T.filter(t => !rest(t)).length} 趟`], ['一共待了', span(T.reduce((a, t) => a + took(t), 0))], ['看過的地方', `${N.seen.length} 個區塊`], N.fort && ['要塞在', N.fort.join(' / ')], ['死在那裡', `${T.filter(died).length} 次`]]} /></div>
      <div className="scroll"><h2>每一趟</h2><ul>${T.map((t, k) => html`<li key=${k}><button className=${`row num${k === one ? ' at' : ''}${died(t) ? ' bad' : ''}`} aria-pressed=${k === one} onClick=${() => setOne(k)}><time>${date(t.start + t.path[0][0])}</time><span>${died(t) ? '⚠ ' : ''}${ended(t)}<span className="sub">待了 ${span(took(t))}，離門最遠 ${far(t)} 格，血最低 ${low(t)}</span></span></button></li>`)}</ul>
        ${n >= 0 && html`<button className="text" onClick=${() => watch(n, t.path[0][0])}>看選到的這趟重播</button>`}</div></aside>`;
}

function App() {
  const hell = !!D?.nether?.trips.length, [tab, setTab] = useState(location.hash === '#code' || !D?.games.length ? 2 : hell && location.hash === '#nether' ? 1 : 0), [what, setWhat] = useState({ n: 0, start: 0 }), [plan, setPlan] = useState(false);
  const turn = t => { history.replaceState(null, '', ['#', '#nether', '#code'][t]); setTab(t); };
  const tabs = html`<${Seg} name="看什麼" all=${[D?.games.length && [0, '每場重播'], hell && [1, '地獄追蹤'], [2, '程式關聯圖']].filter(Boolean)} now=${tab} pick=${turn} /><div className="more">${window.PROGRESS && html`<button className="text" onClick=${() => setPlan('plan')}>目前進度</button>`}${window.GEAR && html`<button className="text" onClick=${() => setPlan('gear')}>她的裝備</button>`}</div>`;
  return html`<main className="app">${tab === 2 ? html`<${Code} tabs=${tabs} />` : tab ? html`<${Nether} tabs=${tabs} watch=${(n, start) => { setWhat({ n, start }); turn(0); }} />` : html`<${Replay} ...${what} pick=${n => setWhat({ n, start: 0 })} tabs=${tabs} />`}${plan === 'plan' && html`<${Progress} close=${() => setPlan(false)} />`}${plan === 'gear' && html`<${Gear} close=${() => setPlan(false)} />`}</main>`;
}
// 沒有場次紀錄還是看得到程式關聯圖
Promise.all(['list.js', 'progress.js', 'gear.js'].map(f => load(f + '?' + Date.now()).catch(() => {})).concat(ground.start())).then(() => ReactDOM.createRoot(document.getElementById('root')).render(html`<${App} />`));
