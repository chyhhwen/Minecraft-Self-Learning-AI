// 程式關聯圖：每個大點是一個檔案，小點是裡面的函式和型別。資料由 tip/graph.js 產生
let G_;
window.GRAPH = d => {
  d.near = d.n.map(() => []);
  d.e.forEach(([a, b, guess, why]) => { d.near[a].push({ to: b, out: true, guess, why }); d.near[b].push({ to: a, out: false, guess, why }); });
  d.at = new Map(d.n.map((n, i) => [n.i, i])); d.own = d.n.map(n => d.at.get(n.f));
  // 檔案跟檔案之間合成一條，越多越粗
  const m = new Map(); for (const [a, b] of d.e) { const p = d.own[a], q = d.own[b]; if (p !== q) { const k = p < q ? p + ',' + q : q + ',' + p; m.set(k, (m.get(k) ?? 0) + 1); } }
  d.wires = [...m].map(([k, w]) => [...k.split(',').map(Number), w]); G_ = d;
};
/** 前七群一群一色，其他灰色。顏色只是輔助，每個檔都寫著名字 */
const HUES = [['#257de0', '#338ced'], ['#f47230', '#e76624'], ['#00b894', '#00a888'], ['#f2a600', '#d28e05'], ['#ee7fac', '#e24d8b'], ['#008a17', '#0aac23'], ['#6a4ce2', '#9887ef']];
const KIND = { file: '檔案', fn: '函式', type: '型別', doc: '文件', part: '文件的一節' }, SOURCE = 'https://github.com/chyhhwen/Minecraft-Self-Learning-AI/blob/main/';

function Code({ tabs }) {
  const { useState, useEffect, useMemo } = React;
  const [g, setG] = useState(G_), [bad, setBad] = useState(''), [one, setOne] = useState(null), [over, setOver] = useState(null), [pack, setPack] = useState(null), [ask, setAsk] = useState(''), [to, setTo] = useState(null), [whole, setWhole] = useState(0);
  useEffect(() => { if (!G_) load('graph-data.js?' + Date.now()).then(() => setG(G_), e => setBad(e.message)); }, []);
  const spots = useMemo(() => g ? g.n.filter(n => n.k === 'file' || n.k === 'doc').map(n => [n.x, n.y]) : [], [g]);
  const dark = matchMedia('(prefers-color-scheme:dark)').matches, hue = n => HUES[n]?.[dark ? 1 : 0] ?? (dark ? '#8d9487' : '#7c8375');
  const title = n => n.k === 'fn' || n.k === 'type' ? `${g.n[g.at.get(n.f)].t}::${n.t}` : n.t;
  /** 選這個，畫面移過去 */
  const pick = i => { setOne(i); setPack(null); setAsk(''); if (i === null) setWhole(n => n + 1); else setTo([g.n[i].x, g.n[i].y, g.n[i].k === 'file' || g.n[i].k === 'doc' ? .9 : 1.6]); };
  const hit = (a, b, k) => {
    if (a === undefined) return null; let best = null, d = 14 / k;
    g.n.forEach((n, i) => { const big = n.k === 'file' || n.k === 'doc'; if (!big && k < .55) return; const l = Math.hypot(n.x - a, n.y - b) - (big ? 11 : 0); if (l < d) { d = l; best = i; } });
    return best;
  };
  // 選到檔案的話，連它裡面函式的線也算
  const shown = useMemo(() => {
    if (!g || one === null) return null;
    const whole = g.n[one].k === 'file' || g.n[one].k === 'doc', all = new Map();
    const from = whole ? g.n.flatMap((n, i) => g.own[i] === one ? [i] : []) : [one];
    for (const i of from) for (const l of g.near[i]) { const t = whole ? g.own[l.to] : l.to; if (t === one) continue; const k = t + (l.out ? '>' : '<'), o = all.get(k); if (o) { o.n++; o.guess &&= l.guess; } else all.set(k, { ...l, to: t, n: 1 }); }
    const L = [...all.values()].sort((a, b) => a.guess - b.guess || b.n - a.n || g.n[b.to].d - g.n[a.to].d);
    return { uses: L.filter(l => l.out), used: L.filter(l => !l.out), whole, near: new Set([one, ...L.map(l => l.to), ...(whole ? from : [])]) };
  }, [g, one]);
  const paint = ({ x, sx, sz, k, col, word }) => {
    if (!g) return;
    const lit = i => shown ? shown.near.has(i) : pack === null || g.n[i].g === pack, big = n => n.k === 'file' || n.k === 'doc';
    x.lineCap = 'round';
    for (const [a, b, w] of g.wires) { const on = !shown && pack !== null && (g.n[a].g === pack || g.n[b].g === pack); x.globalAlpha = shown ? .12 : pack === null ? .5 : on ? .8 : .1; x.strokeStyle = col('soon'); x.lineWidth = Math.min(5, .5 + Math.log2(w) * .55); x.beginPath(); x.moveTo(sx(g.n[a].x), sz(g.n[a].y)); x.lineTo(sx(g.n[b].x), sz(g.n[b].y)); x.stroke(); }
    if (shown) for (const l of [...shown.uses, ...shown.used]) { const p = g.n[one], q = g.n[l.to]; x.globalAlpha = .85; x.strokeStyle = l.out ? col('blue') : col('ink'); x.lineWidth = Math.min(5, 1.5 + Math.log2(l.n) * .6); x.setLineDash(l.guess ? [5, 6] : []); x.beginPath(); x.moveTo(sx(p.x), sz(p.y)); x.lineTo(sx(q.x), sz(q.y)); x.stroke(); }
    x.setLineDash([]);
    g.n.forEach((n, i) => {
      if (big(n)) return; const r = Math.max(.9, 2.7 * Math.min(k, 2.4));
      x.globalAlpha = lit(i) ? .9 : .16; x.fillStyle = hue(n.g); x.beginPath();
      if (n.k === 'fn') x.arc(sx(n.x), sz(n.y), r, 0, 7); else x.rect(sx(n.x) - r, sz(n.y) - r, r * 2, r * 2); x.fill();
    });
    g.n.forEach((n, i) => {
      if (!big(n)) return; const r = Math.max(5, Math.min(18, 11 * k)), a = sx(n.x), b = sz(n.y);
      x.globalAlpha = lit(i) ? 1 : .25; x.fillStyle = hue(n.g); x.strokeStyle = col('land'); x.lineWidth = 2.5; x.beginPath();
      if (n.k === 'file') x.arc(a, b, r, 0, 7); else x.roundRect(a - r, b - r, r * 2, r * 2, 4); x.fill(); x.stroke();
    });
    // 名字：檔案都寫，選到的和旁邊的也寫；放大才寫全部函式。疊到的不寫，重要的先
    const taken = [], put = (i, must) => {
      const n = g.n[i], a = sx(n.x), b = sz(n.y), f = big(n), w = x.measureText(n.t).width + 16, box = [a - w / 2, b + (f ? 8 : 4), a + w / 2, b + (f ? 26 : 20)];
      if (a < -80 || b < -40 || a > x.canvas.width || b > x.canvas.height || !must && taken.some(t => t[0] < box[2] && t[2] > box[0] && t[1] < box[3] && t[3] > box[1])) return; taken.push(box);
      x.globalAlpha = lit(i) || must ? 1 : .3; x.font = `${f ? 600 : 400} ${f ? 13 : 12}px ${x.font.replace(/^.*?px /, '')}`; x.textAlign = 'center'; x.lineJoin = 'round'; x.lineWidth = 4; x.strokeStyle = col('land'); const y = b + (f ? Math.max(5, Math.min(18, 11 * k)) + 14 : 15); x.strokeText(n.t, a, y); x.fillStyle = col('ink'); x.fillText(n.t, a, y); x.textAlign = 'left';
    };
    if (one !== null) put(one, true); if (over !== null && over !== one) put(over, true);
    const order = g.n.map((_, i) => i).filter(i => big(g.n[i])).sort((a, b) => lit(b) - lit(a) || g.n[b].d - g.n[a].d); order.forEach(i => i !== one && put(i));
    if (shown && !shown.whole) [...shown.near].slice(0, 60).forEach(i => i !== one && !big(g.n[i]) && put(i));
    if (k > 1.7) g.n.forEach((n, i) => !big(n) && lit(i) && put(i));
    x.globalAlpha = 1;
  };
  const found = useMemo(() => { const s = ask.trim().toLowerCase(); return g && s ? g.n.map((n, i) => [i, n.t.toLowerCase() === s ? 3 : n.t.toLowerCase().includes(s) ? 2 : n.a.toLowerCase().includes(s) ? 1 : 0]).filter(a => a[1]).sort((a, b) => b[1] - a[1] || g.n[b[0]].d - g.n[a[0]].d).slice(0, 60).map(a => a[0]) : null; }, [g, ask]);
  const Row = (i, more, key = i) => html`<li key=${key}><button className="row" onClick=${() => pick(i)}><i className=${g.n[i].k === 'doc' || g.n[i].k === 'part' ? 'doc' : ''} style=${{ background: hue(g.n[i].g) }}></i><span>${title(g.n[i])}<span className="sub">${g.n[i].a.split('\n')[0]}</span></span>${more && html`<em>${more}</em>`}</button></li>`;
  const list = (h, L) => L.length > 0 && html`<h2>${h}（${L.length}）</h2><ul>${L.slice(0, 80).map(l => Row(l.to, [l.guess && '推測', l.n > 1 && `${l.n} 處`].filter(Boolean).join('・'), l.to + (l.out ? 'o' : 'i')))}</ul>`;
  const n = g && one !== null ? g.n[one] : null, files = g ? g.n.filter(a => a.k === 'file').length : 0;
  return html`<${Map_} name="程式關聯圖" hint="點一個點看它連到誰。" paint=${paint} spots=${spots} fresh=${g ? 'code' + whole : ''} foot=${0} to=${to} tap=${(...a) => { const i = g ? hit(...a) : null; if (i !== null) pick(i); else setOne(null); }} hover=${(...a) => g && setOver(hit(...a))} />
    <p className="where on">${n ? html`<span><i></i>它用到的</span><span><i style=${{ borderColor: 'var(--ink)' }}></i>誰在用它</span><span><i className="jump"></i>虛線是推測的</span>` : html`<span>大點是檔案，小點是函式。點一下看它連到誰</span>`}</p>
    <aside className="side card"><div className="top">${tabs}<input className="find" type="search" placeholder="找函式、檔案或說明" aria-label="找函式、檔案或說明" value=${ask} onChange=${e => setAsk(e.target.value)} /></div>
      ${bad ? html`<p className="now" role="status">${bad}</p>` : !g ? html`<p className="now" role="status">讀取中…</p>`
        : found ? html`<div className="scroll"><h2>找到 ${found.length}${found.length === 60 ? ' 個以上' : ' 個'}</h2>${found.length ? html`<ul>${found.map(i => Row(i, KIND[g.n[i].k]))}</ul>` : html`<p className="empty">沒有找到，換個字試試</p>`}</div>`
        : n ? html`<div className="now"><h1>${title(n)}</h1><p className="mind">${n.a.split('\n')[0] || '沒有寫說明'}</p><p><code>${KIND[n.k]}　${n.f}:${n.l}</code></p><p><a href=${SOURCE + n.f + (n.f.endsWith('.md') ? '' : '#L' + n.l)} target="_blank" rel="noreferrer">看原始碼</a></p></div>
          <div className="scroll">${list('誰在用它', shown.used)}${list('它用到的', shown.uses)}${!shown.used.length && !shown.uses.length && html`<p className="empty">沒有找到跟它有關的</p>`}<button className="text" onClick=${() => { setTo(null); pick(null); }}>看全部</button></div>`
        : html`<div className="now"><h1>${files} 個檔案，${g.n.filter(a => a.k === 'fn').length.toLocaleString()} 個函式</h1><p className="mind">呼叫越多的檔案，離得越近</p></div>
          <div className="scroll"><h2>分成幾群</h2><ul>${g.g.map((a, i) => html`<li key=${i}><button className=${`row${pack === i ? ' at' : ''}`} aria-pressed=${pack === i} onClick=${() => setPack(pack === i ? null : i)}><i className=${a.doc ? 'doc' : ''} style=${{ background: hue(i) }}></i><span>${a.name}</span><em>${a.files.length} 個</em></button></li>`)}</ul>
            <h2>連最多的檔案</h2><ul>${g.n.map((a, i) => [i, new Set(g.wires.filter(w => w[0] === i || w[1] === i).map(w => w[0] === i ? w[1] : w[0])).size]).filter(a => g.n[a[0]].k === 'file').sort((a, b) => b[1] - a[1]).slice(0, 8).map(([i, c]) => Row(i, `${c} 個檔`))}</ul></div>`}</aside>`;
}
