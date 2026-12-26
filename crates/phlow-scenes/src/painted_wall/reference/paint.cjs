/* Makes paint.bin: five pictures of 320x200, RGB by rows, that the approved painter makes of the
   first song in paint-strokes.bin (the strokes as they were when the painter was approved).
   `the_paint_is_that_of_the_approved_version` in ../tests.rs draws the same.
   PLAYWRIGHT=PATH node paint.cjs APPROVED_FOLDER [OUT_FOLDER]
   APPROVED_FOLDER is the folder of the browser version that the scene was designed as, which is not in this repository.
   PATH leads to playwright-core. OUT_FOLDER also gets the pictures as PNG. No window, no sound. */
'use strict';
const fs = require('fs'), path = require('path');
const [folder, out] = process.argv.slice(2);
if (!folder) throw Error('PLAYWRIGHT=PATH node paint.cjs APPROVED_FOLDER [OUT_FOLDER]');
const {chromium} = require(process.env.PLAYWRIGHT || 'playwright-core');

// The first case of paint-strokes.bin.
const bin = fs.readFileSync(path.join(__dirname, 'paint-strokes.bin')); let at = 0;
const number = () => { const v = bin.readFloatLE(at); at += 4; return v; }, floats = () => Array.from({length: number()}, number), skip = () => { const n = number(); at += n; };
number(); skip(); skip(); number(); number();
const wall = {w: number(), h: number(), cy: number(), sw: number(), sh: number()};
floats(); for (let i = 0; i < 10; i++) skip(); floats(); floats(); for (let i = 0; i < 5; i++) number();
const strokes = list => Array.from({length: list.length / 20}, (_, i) => {
  const [x0, y0, x1, y1, bend, w, dry, body, ar, ag, ab, band, br, bg, bb, seed, t, d, knife, veil] = list.slice(i * 20, i * 20 + 20);
  return {x0, y0, x1, y1, bend, w, dry, body, a: [ar, ag, ab], band, b: [br, bg, bb], seed, t, d, knife, veil};
});
const ground = strokes(floats()), song = strokes(floats());

// What ../tests.rs has as `GLOW`.
const LIGHT = {words: [100, 150, 120, 14], k: .2, lamp: [70, -8], calm: .4, swell: .5, glow: 1, foot: .8, bands: [.2, .7, .4, .5, .3, .8]};
const BASE = [.42, .31, .27];

function paint({wall, ground, song, LIGHT, BASE}) {
  window.lab = {toRgb: c => c};   // the colours in planner.bin are converted already
  const W = 320, H = 200, canvas = document.createElement('canvas'); canvas.width = W; canvas.height = H;
  const P = createPaint(canvas), unit = W / wall.w, mix = (a, b, t) => a + (b - a) * t;
  const view = [2 / wall.w, 2 / wall.h, 0, 2 * wall.cy - 1], pictures = {};
  const [x, y, w, h] = LIGHT.words, k = LIGHT.k;
  const keep = (name, a, b, now, go, blade) => {
    P.light(a, b, {sleeve: [W / 2, H - wall.cy * H, wall.sw * unit / 2, wall.sh * unit / 2], label: [x + w / 2, H - (y + h / 2), w * .62 + 40 * k, h * .85 + 14 * k],
      lamp: [LIGHT.lamp[0], H - LIGHT.lamp[1], .9], now, drive: mix(.62, .30, LIGHT.calm), relief: (2.9 + mix(1.5, .6, LIGHT.calm) * LIGHT.swell) * Math.max(.8, Math.min(2, unit / 500)),
      glow: LIGHT.glow, foot: LIGHT.foot, hung: 1, unit, band: LIGHT.bands, tint: [1, .93, .84], go, blade});
    const raw = new Uint8Array(W * H * 4), gl = P.gl; gl.readPixels(0, 0, W, H, gl.RGBA, gl.UNSIGNED_BYTE, raw);
    const rows = []; for (let j = H - 1; j >= 0; j--) for (let i = 0; i < W; i++) rows.push(...raw.subarray((j * W + i) * 4, (j * W + i) * 4 + 3));
    pictures[name] = {rows, png: canvas.toDataURL().split(',')[1]};
  };
  const [under, live, scraped] = [0, 1, 2].map(() => P.sheet(W, H));
  const g = P.load(ground), s = P.load(song);
  P.clear(under, BASE); P.lay(under, g, 0, ground.length, -200, 0, view); keep('ground', under, null, 0);
  P.carry(under, live, false, 1, [0, 0, 0]);
  for (let i = 0; i < 600; i++) {
    const from = i / 30, till = (i + 1) / 30;
    let a = 0; while (a < song.length && song[a].t <= from - 6) a++;
    let b = a; while (b < song.length && song[b].t < till) b++;
    P.lay(live, s, a, b - a, from, till, view);
  }
  keep('song', live, null, 20);
  P.carry(live, scraped, true, unit, BASE); keep('scraped', scraped, null, 20);
  keep('knife', live, scraped, 20, .5, true); keep('melt', live, scraped, 20, .5, false);
  const info = P.gl.getExtension('WEBGL_debug_renderer_info');
  return {pictures, error: P.gl.getError(), card: info && P.gl.getParameter(info.UNMASKED_RENDERER_WEBGL)};
}

(async () => {
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM || '/usr/bin/chromium', headless: true, timeout: 60000, env: {...process.env, DRI_PRIME: 'pci-0000_03_00_0!'},
    args: ['--headless=new', '--use-angle=vulkan', '--enable-features=Vulkan', '--ignore-gpu-blocklist', '--enable-gpu', '--no-sandbox', '--mute-audio', '--disable-dev-shm-usage', '--force-color-profile=srgb']
  });
  try {
    const page = await browser.newPage(), said = [];
    page.on('console', m => said.push(m.text())); page.on('pageerror', e => said.push(String(e)));
    await page.addScriptTag({content: fs.readFileSync(path.join(folder, 'paint.js'), 'utf8')});
    const {pictures, error, card} = await page.evaluate(paint, {wall, ground, song, LIGHT, BASE});
    if (error || said.length) throw Error('the painter says: ' + [error, ...said].join('\n'));
    const parts = [];
    for (const [name, {rows, png}] of Object.entries(pictures)) {
      parts.push(Buffer.from(rows)); console.log(name, 'mean', (rows.reduce((a, b) => a + b) / rows.length).toFixed(1));
      if (out) fs.writeFileSync(path.join(out, `approved-${name}.png`), Buffer.from(png, 'base64'));
    }
    fs.writeFileSync(path.join(__dirname, 'paint.bin'), Buffer.concat(parts)); console.log('drawn on', card);
  } finally { await browser.close(); }
})().catch(e => { console.error(e); process.exitCode = 1; });
