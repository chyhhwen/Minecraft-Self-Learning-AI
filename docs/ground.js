// 重播的底圖：從上面看下來的方塊。每 64×64 格一個檔，由 bot/src/chart.rs 記，一天最多一份。
// 公開的網站用平均顏色；自己的電腦有 tiles.js（node tip/tiles.js 產生）就用真的材質
const ground = (() => {
  const SIDE = 64, days = new Map(), tiles = new Map(), arts = new Map(), pics = {}; let color = {}, count = 0;
  window.MAPS = all => { for (const n of all) { const [l, x, z, d] = n.split('_'), k = `${l}_${x}_${z}`; days.set(k, [...days.get(k) ?? [], +d]); } };
  window.COLORS = c => color = c;
  const spread = a => { const o = new Int16Array(SIDE * SIDE); let n = 0; for (let i = 0; i < a.length; i += 2) { o.fill(a[i], n, n + a[i + 1]); n += a[i + 1]; } return o; };
  window.TILE = ([name, names, top, high]) => tiles.set(name, { names, top: spread(top), high: spread(high) });
  window.TEXTURES = t => { for (const id in t) { const img = new Image(), ready = new Promise(ok => img.onload = img.onerror = ok); img.src = t[id][0]; pics[id] = { img, tint: t[id][1], ready }; } };
  /** 台灣時間的第幾天，跟 bot 一樣 */
  const day = s => Math.floor((s + 28800) / 86400), label = d => { const t = new Date(d * 864e5); return `${t.getUTCMonth() + 1}/${t.getUTCDate()}`; };
  /** 那天的樣子：當天或之前最新的，沒有就用最早的 */
  const pick = (key, d) => { const all = days.get(key); return all && (all.filter(n => n <= d).at(-1) ?? all[0]); };
  // 沒有顏色的新方塊，用名字決定一個灰色
  const paint = id => color[id] ?? Array(3).fill(110 + [...id].reduce((n, c) => n + c.charCodeAt(), 0) % 60);
  const THIN = /^(wheat|carrots|potatoes|beetroots|leaf_litter|vine|bush|sugar_cane|bamboo|sweet_berry_bush|lily_of_the_valley|poppy|dandelion|cornflower|azure_bluet|oxeye_daisy|allium|lilac|peony|rose_bush|wildflowers|pink_petals|sunflower|blue_orchid|cactus)$|_tulip$|_sapling$|_mushroom$/, CROP = /^(wheat|carrots|potatoes|beetroots)$/;
  const tile = (id, S) => {
    const p = pics[id]; if (!p?.img.naturalWidth) return null;
    if (p.art) return p.art;
    const c = p.art = document.createElement('canvas'), x = c.getContext('2d'), w = p.img.naturalWidth; c.width = c.height = S; x.imageSmoothingEnabled = false;
    // 會動的圖是一長條，只要第一格
    x.drawImage(p.img, 0, 0, w, Math.min(w, p.img.naturalHeight), 0, 0, S, S);
    if (p.tint) { const o = document.createElement('canvas'); o.width = o.height = S; o.getContext('2d').drawImage(c, 0, 0); x.globalCompositeOperation = 'multiply'; x.fillStyle = p.tint; x.fillRect(0, 0, S, S); x.globalCompositeOperation = 'destination-in'; x.drawImage(o, 0, 0); }
    return c;
  };
  /** 畫好一塊。S 是一格幾點：1 只有顏色，16 是材質 */
  const draw = (name, S) => {
    const key = `${name} ${S}`, old = arts.get(key); if (old) { arts.delete(key); arts.set(key, old); return old; }
    const t = tiles.get(name), c = document.createElement('canvas'), x = c.getContext('2d'); c.width = c.height = SIDE * S; x.imageSmoothingEnabled = false;
    for (let i = 0; i < SIDE * SIDE; i++) {
      const id = t.names[t.top[i]]; if (!id) continue;
      const a = i % SIDE, b = i / SIDE | 0, up = b ? t.high[i - SIDE] : t.high[i], known = !b || t.top[i - SIDE], step = known ? Math.sign(t.high[i] - up) : 0, pic = S > 1 && tile(id, S);
      if (pic) {
        if (THIN.test(id)) { const base = tile(CROP.test(id) ? 'farmland' : 'grass_block', S); if (base) x.drawImage(base, a * S, b * S); }
        x.drawImage(pic, a * S, b * S);
        if (step) { x.fillStyle = step > 0 ? '#ffffff24' : '#00000047'; x.fillRect(a * S, b * S, S, S); }
      } else { const k = step > 0 ? 1.13 : step < 0 ? .8 : 1; x.fillStyle = `rgb(${paint(id).map(v => Math.min(255, v * k | 0))})`; x.fillRect(a * S, b * S, S, S); }
    }
    arts.set(key, c); if (arts.size > 90) arts.delete(arts.keys().next().value);
    return c;
  };
  /** 把看得到的那幾塊畫到地圖上。還沒讀的先去讀，讀到了叫 again */
  const show = ({ x, sx, sz, k, W, H, again }, layer, when) => {
    const d = day(when), real = Object.keys(pics).length > 0 && k * (window.devicePixelRatio || 1) >= 5; x.imageSmoothingEnabled = false;
    for (const key of days.keys()) {
      const [l, a, b] = key.split('_'); if (l !== layer) continue;
      const [p, q, r, s] = [sx(a * SIDE), sz(b * SIDE), sx((+a + 1) * SIDE), sz((+b + 1) * SIDE)]; if (r < 0 || s < 0 || p > W || q > H) continue;
      const name = `${key}_${pick(key, d)}`;
      if (tiles.has(name)) { const [m, n] = [Math.round(p), Math.round(q)]; x.drawImage(draw(name, real ? 16 : 1), m, n, Math.round(r) - m, Math.round(s) - n); }
      else { tiles.set(name, { names: [''], top: new Int16Array(SIDE * SIDE), high: new Int16Array(SIDE * SIDE) }); const old = tiles.get(name); load(`map/${name}.js?${d >= day(Date.now() / 1000) ? count || (count = Date.now()) : 1}`).then(() => { if (tiles.get(name) !== old) { arts.delete(name + ' 1'); arts.delete(name + ' 16'); again(); } }, () => {}); }
    }
    x.imageSmoothingEnabled = true;
  };
  /** 她站的那塊是哪一天的 */
  const from = (layer, px, pz, when) => { const d = pick(`${layer}_${Math.floor(px / SIDE)}_${Math.floor(pz / SIDE)}`, day(when)); return d && label(d); };
  const start = () => Promise.all(['map/index.js', 'map/colors.js'].map(f => load(`${f}?${Date.now()}`).catch(() => {})).concat(load('tiles.js').then(() => Promise.race([Promise.all(Object.values(pics).map(p => p.ready)), new Promise(ok => setTimeout(ok, 3000))])).catch(() => {})));
  return { show, from, start, any: () => days.size > 0, has: layer => [...days.keys()].some(k => k[0] === layer) };
})();
