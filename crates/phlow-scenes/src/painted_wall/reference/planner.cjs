/* Makes planner.bin: the palettes and strokes of six made-up songs, from the approved painter.
   APPROVED_FOLDER is the folder of the browser version that the scene was designed as, which is not in this repository.
   node planner.cjs APPROVED_FOLDER [OUT]
   Each stroke throws its own dice here, so that one hit more or less leaves the others in place.
   The replacements below are the definition of that change. */
'use strict';
const fs = require('fs'), path = require('path'), vm = require('vm'), assert = require('assert');
const [folder, out = path.join(__dirname, 'planner.bin')] = process.argv.slice(2);
if (!folder) throw Error('node planner.cjs APPROVED_FOLDER [OUT]');
const read = name => fs.readFileSync(path.join(folder, name), 'utf8');

// The calmer pace: fewer and slower strokes. The same numbers as in
// ../calm.rs.
const PACE = [
  ['gap = mix(2.3, .62, clamp((l - .5) / .4)) * mix(.72, 1.7, calm)', 'gap = mix(4.0, 1.8, clamp((l - .5) / .4)) * mix(.9, 1.15, calm)'],
  ['gap * mix(1.25, .7, v / 255)', 'gap * mix(1.2, .85, v / 255)'],
  ['while (s.t - from > 5) { from += 3 + r() * 1.4; if (s.t - from > 1)', 'while (s.t - from > 8) { from += 5 + r() * 1.6; if (s.t - from > 2)'],
  ['clamp(hold * 1.5, 1.5, 4.2)', 'clamp(hold * 1.5, 2.5, 4.25)'],
];
const DICE = [
  ['const seed = hash(record.id + track.title), r = random(seed),', 'let r = random(hash(record.id + track.title)); const seed = hash(record.id + track.title), own = n => random((seed ^ Math.imul(n + 1, 0x9E3779B1)) >>> 0),'],
  ['from += 5 + r() * 1.6', 'from += 5 + own(Math.round(from * rate))() * 1.6'],
  ['.sort((p, q) => (apart(q, first) + r() * .25) - (apart(p, first) + r() * .25))[0]', '.map(c => [c, apart(c, first) + r() * .25]).sort((p, q) => q[1] - p[1])[0]?.[0]'],
  ['let part = 0, q = r() * 50 | 0,', 'const q0 = r() * 50 | 0; let part = 0, q = 0, five = -1, nth = 0,'],
  ['const newPart = () => {', 'const newPart = () => { const r = own(1e6 + part);'],
  ['const i = s.t * rate,', 'r = own(Math.round(s.t * rate)); const g = Math.floor(s.t / 5); nth = g === five ? nth + 1 : 0; five = g; const i = s.t * rate,'],
  ['do { q++;', 'do { q = q0 + g * 42 + nth + 977 * tries;'],
];
// The app hands the cover over as f32.
const COVER = [['grid.push(toLab(d[4 * i], d[4 * i + 1], d[4 * i + 2]))', 'grid.push(toLab(d[4 * i], d[4 * i + 1], d[4 * i + 2]).map(Math.fround))']];
const swap = (text, pairs) => pairs.reduce((s, [a, b]) => { assert.equal(s.split(a).length, 2, 'not exactly once: ' + a); return s.replace(a, () => b); }, text);

function painter(strokes) {
  let pixels;
  const canvas = {getContext: () => ({drawImage() {}, getImageData: () => ({data: pixels})})};
  const box = {document: {createElement: () => canvas}}; box.window = box; vm.createContext(box);
  vm.runInContext(swap(read('palette.js'), COVER), box); vm.runInContext(strokes, box);
  return {palette: p => { pixels = p; return box.readPalette(null); }, ground: box.planGround, song: box.planSong, rgb: box.lab.toRgb};
}
const paced = swap(read('strokes.js'), PACE), fresh = painter(swap(paced, DICE)), old = painter(paced);

// Made-up songs and covers.
const N = 48, ROWS = ['loudness', 'sub', 'bass', 'lowmid', 'mid', 'presence', 'air', 'onset', 'brightness', 'width'];
const chance = (a, b = 0) => { let h = Math.imul(a + 1, 0x9E3779B1) ^ Math.imul(b + 1, 0x85EBCA6B); h = Math.imul(h ^ h >>> 15, 0xC2B2AE35); return ((h ^ h >>> 13) >>> 0) / 4294967296; };
const byte = v => Math.max(0, Math.min(255, Math.round(v)));
function rows(kind, seconds, {beat, loud, bright, quiet = [0, 0]}) {
  const n = seconds * 60, data = Object.fromEntries(ROWS.map(name => [name, new Uint8Array(n)]));
  for (let i = 0; i < n; i++) {
    const t = i / 60, b = beat ? Math.floor(t / beat) : 0, since = beat ? t - b * beat : 9, none = !beat || t >= quiet[0] && t < quiet[1], swell = Math.sin(t * .21 + kind) * .5 + .5, lead = Math.floor(chance(b, kind) * 6);
    data.loudness[i] = byte(loud + 22 * swell - 14 * Math.min(since, 1) + 5 * chance(i, kind));
    ROWS.slice(1, 7).forEach((name, j) => data[name][i] = byte(50 + 60 * swell * chance(j, kind) + 14 * chance(i, j) + (none ? 0 : (j === lead ? 150 : 45) * Math.exp(-since * 6))));
    const power = 110 + 140 * chance(b, 77 + kind), frames = Math.round((since) * 60);
    data.onset[i] = none ? byte(6 * chance(i, 5)) : byte(frames < 4 && b ? power * [1, .6, .3, .12][frames] : 5 * chance(i, 5));
    data.brightness[i] = byte(bright + 40 * swell + 12 * chance(i, 9));
    data.width[i] = byte(60 + 90 * swell);
  }
  return data;
}
function cover(kind) {   // rgba, n by n
  const tones = [[[196, 52, 38], [38, 58, 148], [236, 206, 60], [18, 20, 26], [214, 206, 190]], [[34, 66, 74], [92, 130, 126], [206, 190, 150], [20, 26, 34], [150, 84, 60]], [[120, 40, 130], [240, 130, 40], [30, 30, 60], [90, 170, 160], [230, 225, 220]], [[86, 40, 34]]][kind], d = [];
  for (let j = 0; j < N; j++) for (let i = 0; i < N; i++) {
    const at = tones.length === 1 ? 0 : (Math.floor(i / 14) + Math.floor(j / 11) * 2 + (Math.hypot(i - 30, j - 20) < 9 ? 3 : 0)) % tones.length;
    d.push(...tones[at].map(v => byte(v + (tones.length === 1 ? 0 : 14 * (chance(i, j) - .5)))), 255);
  }
  return d;
}
const f = Math.fround, wall = (w, h, cy, sw, sh) => ({w: f(w), h: f(h), cy: f(cy), sw: f(sw), sh: f(sh)});
const WIDE = wall(1600 / 591, 1000 / 591, .4075, 1, 1), LONG = wall(1600 / 591, 1000 / 591, .39, 1.25, .8), TALL = wall(420 / 336, 880 / 336, .431, 1, 1);
const CASES = [
  {title: 'driving', seconds: 180, cover: 0, wall: WIDE, nth: 1, parts: [0, 31.5, 62.25, 97, 101, 140], even: true, sound: {beat: .75, loud: 212, bright: 130}},
  {title: 'still', seconds: 120, cover: 1, wall: LONG, nth: 0, parts: [0, 44], even: true, sound: {beat: 2.4, loud: 120, bright: 70}},
  {title: 'gap', seconds: 100, cover: 2, wall: WIDE, nth: 5, parts: [0, 40, 52], sound: {beat: .8, loud: 190, bright: 160, quiet: [40, 52]}},
  {title: 'no hits', seconds: 70, cover: 1, wall: WIDE, nth: 2, parts: [0], sound: {beat: 0, loud: 150, bright: 90}},
  {title: 'one colour', seconds: 80, cover: 3, wall: WIDE, nth: 3, parts: [0, 20, 60], even: true, sound: {beat: .65, loud: 200, bright: 110}},
  {title: 'narrow', seconds: 90, cover: 0, wall: TALL, nth: 4, parts: [0, 30], even: true, sound: {beat: .55, loud: 205, bright: 150}},
];

/** Cells of the wall outside the sleeve that the strokes reach. */
function reached(list, w) {
  let n = 0;
  for (let j = 0; j < 16; j++) for (let i = 0; i < 24; i++) {
    const x = ((i + .5) / 24 - .5) * w.w, y = ((j + .5) / 16 - w.cy) * w.h;
    if (Math.abs(x) < w.sw / 2 && Math.abs(y) < w.sh / 2) continue;
    if (list.some(s => { const dx = s.x1 - s.x0, dy = s.y1 - s.y0, t = Math.max(0, Math.min(1, ((x - s.x0) * dx + (y - s.y0) * dy) / (dx * dx + dy * dy))); return Math.hypot(s.x0 + dx * t - x, s.y0 + dy * t - y) < s.w / 2; })) n++;
  }
  return n;
}

const parts = [], floats = list => parts.push(Buffer.from(Float32Array.from(list).buffer)), long = list => { floats([list.length]); floats(list); };
const bytes = list => { floats([list.length]); parts.push(Buffer.from(list)); };
floats([CASES.length]);
let was = 0, is = 0;
CASES.forEach((c, kind) => {
  const run = p => {
    const track = {title: '/' + c.title, length: c.seconds, parts: c.parts.map(f), data: rows(kind, c.seconds, c.sound)};
    const record = {id: 'made up ' + c.cover, rate: 60, tracks: Array(c.nth + 1).fill(null)}; record.tracks[c.nth] = track;
    const pal = p.palette(cover(c.cover));
    return {track, record, pal, ground: p.ground(record, pal, c.wall), song: p.song(record, track, pal, c.wall)};
  };
  const a = run(old), b = run(fresh);
  if (c.even) {
    const same = l => l.map(s => [s.t, s.d, s.body]);
    assert.deepStrictEqual(JSON.stringify(same(b.song)), JSON.stringify(same(a.song)), c.title); assert.equal(b.song.calm, a.song.calm);
  }
  const [x, y] = [a, b].map(r => reached(r.song, c.wall)); was += x; is += y;
  console.log(c.title.padEnd(12), 'strokes', a.song.length, b.song.length, 'cells', x, y, 'calm', b.song.calm.toFixed(2), 'colours', b.pal.colours.length);
  const {track, record, pal} = b, flat = l => l.flatMap(s => [s.x0, s.y0, s.x1, s.y1, s.bend, s.w, s.dry, s.body, ...fresh.rgb(s.a), s.band, ...fresh.rgb(s.b), s.seed, s.t, s.d, s.knife, s.veil]);
  bytes(Buffer.from(record.id + track.title)); bytes(Buffer.from(record.id)); floats([c.nth, c.seconds, c.wall.w, c.wall.h, c.wall.cy, c.wall.sw, c.wall.sh]);
  long(pal.grid.flat()); ROWS.forEach(name => bytes(track.data[name])); long(track.parts);
  long(pal.colours.flatMap(q => [...q.lab, q.share, q.chroma])); floats([pal.colours.indexOf(pal.accent), ...pal.mean, b.song.calm]);
  long(flat(b.ground)); long(flat(b.song));
});
console.log('mean cells, old and new', was / CASES.length, is / CASES.length); assert(is >= .9 * was, 'the wall fills less evenly');
fs.writeFileSync(out, Buffer.concat(parts));
