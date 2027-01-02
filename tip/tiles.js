// 重播地圖的方塊長什麼樣子。用法：node tip/tiles.js
// docs/map/colors.js：每種方塊從上面看的平均顏色，會公開。
// docs/tiles.js：真的材質圖，從你裝的 Minecraft 和伺服器材質包拿的。有版權，不進 git，只有自己的電腦看得到。
const fs = require('fs'), path = require('path'), zlib = require('zlib'), root = path.join(__dirname, '..');
/** 打開 zip，照名字拿檔案 */
function unzip(file) {
  const b = fs.readFileSync(file); let e = b.length - 22; while (e >= 0 && b.readUInt32LE(e) !== 0x06054b50) e--;
  const all = new Map(); let p = b.readUInt32LE(e + 16);
  for (let n = b.readUInt16LE(e + 10); n > 0 && b.readUInt32LE(p) === 0x02014b50; n--) {
    const len = b.readUInt16LE(p + 28); all.set(b.toString('utf8', p + 46, p + 46 + len), [b.readUInt32LE(p + 42), b.readUInt32LE(p + 20), b.readUInt16LE(p + 10)]);
    p += 46 + len + b.readUInt16LE(p + 30) + b.readUInt16LE(p + 32);
  }
  return name => { const f = all.get(name); if (!f) return null; const s = f[0] + 30 + b.readUInt16LE(f[0] + 26) + b.readUInt16LE(f[0] + 28), d = b.subarray(s, s + f[1]); return f[2] ? zlib.inflateRawSync(d) : d; };
}
const newest = dir => fs.existsSync(dir) ? fs.readdirSync(dir).map(f => path.join(dir, f)).filter(f => f.endsWith('.zip')).sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs) : [];
const vers = path.join(process.env.APPDATA, '.minecraft/versions');
const jar = fs.readdirSync(vers).map(v => path.join(vers, v, v + '.jar')).filter(f => fs.existsSync(f) && fs.statSync(f).size > 1e7).sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs)[0];
if (!jar) throw new Error('找不到你裝的 Minecraft');
const game = unzip(jar), zips = [...newest(path.join(root, 'runs/pack')).map(f => { try { return unzip(f); } catch { return () => null; } }), game];
const find = name => { for (const z of zips) { try { const d = z('assets/minecraft/' + name); if (d) return d; } catch { } } return null; };
const json = name => { try { return JSON.parse(find(name + '.json')); } catch { return null; } }, short = s => s.replace(/^minecraft:/, '');
const model = name => { const m = json('models/' + name) ?? {}, up = m.parent ? model(short(m.parent)) : {}; return { tex: { ...up.tex, ...m.textures }, parts: m.elements ?? up.parts }; };
const look = (tex, ref) => { for (let n = 0; n < 9 && ref?.[0] === '#'; n++) { ref = tex[ref.slice(1)]; ref = ref?.sprite ?? ref; } return ref && ref[0] !== '#' ? short(ref) : null; };
const TINT = [[/birch_leaves/, 0x80a755], [/spruce_leaves/, 0x619961], [/(azalea|cherry|pale_oak)_leaves/, 0], [/leaves|vine/, 0x77ab2f], [/lily_pad/, 0x208030], [/leaf_litter/, 0xa17448], [/water/, 0x3f76e4], [/./, 0x91bd59]];
/** 從上面看是哪張圖、要不要染色 */
function above(id) {
  if (/^(water|bubble_column|kelp|kelp_plant|seagrass|tall_seagrass)$/.test(id)) return ['block/water_still', 0x3f76e4];
  if (id === 'lava') return ['block/lava_still', 0];
  const def = json('blockstates/' + id); if (!def) return null;
  // 農作物用長好的那種
  const use = def.multipart ? def.multipart[0].apply : Object.entries(def.variants).at(/age=\d/.test(Object.keys(def.variants)[0]) ? -1 : 0)[1], m = model(short([use].flat()[0].model));
  const flat = (m.parts ?? []).filter(p => p.faces?.up).sort((a, b) => b.to[1] - a.to[1] || (b.to[0] - b.from[0]) * (b.to[2] - b.from[2]) - (a.to[0] - a.from[0]) * (a.to[2] - a.from[2]))[0]?.faces.up;
  const side = (m.parts ?? []).flatMap(p => Object.values(p.faces ?? {}))[0], face = flat ?? side, t = look(m.tex, face?.texture) ?? look(m.tex, '#particle') ?? look(m.tex, Object.values(m.tex)[0]);
  return t && [t, face && 'tintindex' in face ? TINT.find(t => t[0].test(id))[1] : 0];
}
/** 解開 png，只算平均顏色。看不懂的格式就沒有 */
function mean(png) {
  const w = png.readUInt32BE(16), full = png.readUInt32BE(20), bits = png[24], type = png[25]; let p = 8, pal, clear; const dat = [];
  while (p < png.length) { const n = png.readUInt32BE(p), t = png.toString('latin1', p + 4, p + 8), d = png.subarray(p + 8, p + 8 + n); if (t === 'IDAT') dat.push(d); if (t === 'PLTE') pal = d; if (t === 'tRNS') clear = d; p += n + 12; }
  const chan = [1, 0, 3, 1, 2, 0, 4][type], row = Math.ceil(w * chan * bits / 8), bpp = Math.max(1, chan * bits >> 3), raw = zlib.inflateSync(Buffer.concat(dat)), h = Math.min(w, full), sum = [0, 0, 0]; let old = Buffer.alloc(row), n = 0;
  if (png[28]) return null;
  for (let y = 0; y < h; y++) {
    const f = raw[y * (row + 1)], c = Buffer.from(raw.subarray(y * (row + 1) + 1, (y + 1) * (row + 1)));
    for (let i = 0; i < row; i++) { const a = i < bpp ? 0 : c[i - bpp], b = old[i], q = i < bpp ? 0 : old[i - bpp], e = a + b - q, [x, z, v] = [Math.abs(e - a), Math.abs(e - b), Math.abs(e - q)]; c[i] += [0, a, b, a + b >> 1, x <= z && x <= v ? a : z <= v ? b : q][f]; }
    for (let x = 0; x < w; x++) {
      const v = k => bits === 8 ? c[x * chan + k] : bits === 16 ? c[(x * chan + k) * 2] : c[x * bits >> 3] >> 8 - bits - x * bits % 8 & (1 << bits) - 1, g = type === 0 ? v(0) * 255 / ((1 << Math.min(bits, 8)) - 1) : v(0);
      const [r, gg, b, a] = type === 3 ? [pal[g * 3], pal[g * 3 + 1], pal[g * 3 + 2], clear?.[g] ?? 255] : type === 0 ? [g, g, g, clear && v(0) === clear[1] ? 0 : 255] : type === 4 ? [g, g, g, v(1)] : [v(0), v(1), v(2), type === 6 ? v(3) : 255];
      if (a > 100) { sum[0] += r; sum[1] += gg; sum[2] += b; n++; }
    }
    old = c;
  }
  return n ? sum.map(s => s / n) : null;
}
const list = [...new Set(fs.readdirSync(path.join(root, 'docs/map')).filter(f => /^[oun]_/.test(f)).flatMap(f => JSON.parse(fs.readFileSync(path.join(root, 'docs/map', f), 'utf8').trim().slice(5, -1))[1]).filter(Boolean))];
// 常見的方塊先算好，以後遇到新的才不會沒有顏色
const more = 'stone deepslate cobblestone cobbled_deepslate dirt coarse_dirt podzol grass_block sand red_sand gravel clay mud water lava ice snow snow_block granite diorite andesite tuff calcite sandstone moss_block netherrack soul_sand soul_soil basalt blackstone magma_block nether_bricks crimson_nylium warped_nylium glowstone nether_wart_block warped_wart_block obsidian bedrock coal_ore iron_ore copper_ore gold_ore diamond_ore redstone_ore lapis_ore wheat carrots potatoes beetroots farmland dirt_path hay_block sugar_cane bamboo melon pumpkin oak_leaves birch_leaves spruce_leaves jungle_leaves acacia_leaves dark_oak_leaves cherry_leaves mangrove_leaves azalea_leaves leaf_litter vine lily_pad moss_carpet cactus poppy dandelion cornflower azure_bluet oxeye_daisy allium lilac peony rose_bush pink_petals glass white_wool stone_bricks bricks quartz_block smooth_stone polished_deepslate deepslate_bricks deepslate_tiles crafting_table furnace chest barrel oak_planks oak_log oak_slab oak_stairs oak_fence oak_fence_gate oak_door oak_trapdoor birch_planks birch_log spruce_planks spruce_log cobblestone_slab cobblestone_stairs cobblestone_wall cobbled_deepslate_slab cobbled_deepslate_stairs cobbled_deepslate_wall bookshelf enchanting_table lantern pointed_dripstone dripstone_block amethyst_block sculk iron_block gold_block nether_quartz_ore nether_gold_ore ancient_debris shroomlight bone_block gilded_blackstone crying_obsidian crimson_stem warped_stem crimson_hyphae warped_hyphae polished_basalt smooth_basalt nether_portal nether_wart red_nether_bricks cracked_nether_bricks chiseled_nether_bricks nether_brick_fence nether_brick_stairs nether_brick_slab polished_blackstone polished_blackstone_bricks spawner end_stone'.split(' ');
const color = {}, tiles = {}, lost = [];
for (const id of [...new Set([...list, ...more])].sort()) {
  const a = above(id), png = a && find(`textures/${a[0]}.png`); let c = null; try { c = png && mean(png); } catch { }
  if (!c) { lost.push(id); continue; }
  const tint = a[1] ? [a[1] >> 16, a[1] >> 8 & 255, a[1] & 255] : null;
  color[id] = c.map((v, i) => Math.round(tint ? v * tint[i] / 255 : v)); tiles[id] = [`data:image/png;base64,${png.toString('base64')}`, tint ? `rgb(${tint})` : 0];
}
fs.writeFileSync(path.join(root, 'docs/map/colors.js'), `COLORS(${JSON.stringify(color)})\n`);
fs.writeFileSync(path.join(root, 'docs/tiles.js'), `TEXTURES(${JSON.stringify(tiles)})\n`);
console.log(`${Object.keys(color).length} 種方塊，沒有圖的 ${lost.length}：${lost.join(' ')}`);
