/* Makes the answers of the approved page for the songs of write_the_songs in ../tests.rs.
 *
 *   node page.cjs PRINT_DIR counterpoint.json --poses    the numbers behind forty pictures, into poses.bin
 *   node page.cjs PRINT_DIR counterpoint.json [OUT_DIR]  four pictures, into page.bin; OUT_DIR also gets them whole
 *
 * PRINT_DIR is the folder of the browser version that the scene was designed as, which is not in this repository.
 * The pictures need Chromium, and playwright-core at the
 * path in PLAYWRIGHT. Nothing opens on the desktop, and nothing is played. */
'use strict'
const fs = require('fs'), path = require('path'), vm = require('vm'), {pathToFileURL} = require('url')
const [, , print, json, out] = process.argv
const dir = path.resolve(print), data = JSON.parse(fs.readFileSync(json, 'utf8'))
const ROWS = ['loudness', 'sub', 'bass', 'lowmid', 'mid', 'presence', 'air', 'onset', 'brightness', 'width']
const W = 960, H = 600, CELL = 6, BAR = 110

function poses() {
  const source = fs.readFileSync(path.join(dir, 'listen.js'), 'utf8')
  const take = name => {
    const found = source.match(new RegExp('^function ' + name + '\\([\\s\\S]*?^}$', 'm'))
    if (!found) throw Error('no function ' + name)
    return found[0]
  }
  const seen = []
  const context = vm.createContext({Math, Float32Array, seen})
  vm.runInContext(`
    const clamp=x=>Math.max(0,Math.min(x,1)), reduce={matches:false}
    let music, drive, scoreData
    const draw=(id,progress,drive,power,beat,air,smooth)=>seen.push({progress,drive,power,beat,air,smooth:Array.from({length:11},(_,n)=>smooth(n))})
    ${['band', 'score', 'refresh', 'prepare'].map(take).join('\n')}
    function ask(m,seconds){
      music=m
      const p=prepare(m.track);drive=p.drive;scoreData=p.keys
      for(const t of seconds){m.position=t;refresh()}
    }`, context)
  for (const song of data.songs) context.ask(player(song), song.seconds)
  const numbers = seen.flatMap(({progress, drive, power, beat, air, smooth: s}) => {
    // sky.js: the uniforms of render, and what the program makes of them for every pixel alike.
    const x = s[8] + 1, y = -s[9] + .5, z = s[10] - .9, {sin, cos} = Math
    const low = sin(1.34 * x), mid = sin(1.55 * y + 1.6), high = sin(1.43 * z + 2.7)
    const tilt = cos(1.31 * x), rock = cos(1.41 * y + 1.6), roll = cos(1.57 * z + 2.7)
    const sheen = page => 1.91 * y + page * (x - .54 * z)
    return [progress, power, beat, air, drive, s[0] + s[1], s[2], s[3], s[4] + s[5], s[6],
      low, mid, high, tilt, rock, roll, .49 * tilt + 1.04 * x, 2.1 * z, 1.85 * x,
      sheen(-1), sheen(1), sheen(0), sheen(0)]
  })
  const bytes = Buffer.alloc(numbers.length * 8)
  numbers.forEach((v, i) => bytes.writeDoubleLE(v, i * 8))
  fs.writeFileSync(path.join(__dirname, 'poses.bin'), bytes)
  console.log(seen.length, 'poses')
}

// Answers as the kit of the page does.
function player(song) {
  const bytes = Buffer.from(song.rows, 'hex'), rows = {}
  ROWS.forEach((name, i) => { rows[name] = Uint8Array.from(bytes.subarray(i * song.frames, (i + 1) * song.frames)) })
  return {
    record: {id: 'one'}, track: {data: rows, length: song.length}, duration: song.length, position: 0,
    at(name, t) {
      const d = rows[name], x = Math.max(0, Math.min(t * 60, d.length - 1)), i = Math.floor(x), a = d[i]
      return (a + ((d[i + 1] ?? a) - a) * (x - i)) / 255
    }
  }
}

// In the page, before its own scripts.
function kit({picture, song, names, bar}) {
  const hex = text => Uint8Array.from({length: text.length / 2}, (_, i) => parseInt(text.substr(i * 2, 2), 16))
  const [w, h] = picture.cover.size, paper = document.createElement('canvas')
  paper.width = w; paper.height = h
  paper.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(hex(picture.cover.rgba)), w, h), 0, 0)
  const all = hex(song.rows), rows = {}
  names.forEach((name, i) => { rows[name] = all.slice(i * song.frames, (i + 1) * song.frames) })
  const track = {n: 1, title: 'Song', artist: 'Nobody', length: song.length, data: rows}
  const record = {id: 'one', title: 'Record', artist: 'Nobody', cover: paper.toDataURL(), tracks: [track]}
  const calls = {}
  const music = {
    here: '', index: [{id: 'one', title: 'Record', artist: 'Nobody', coverSize: [w, h], tracks: [track]}],
    record: null, track: null, trackIndex: 0, position: picture.second, duration: song.length, playing: false, volume: 1,
    load: async () => record,
    at(name, t) {
      const d = rows[name], x = Math.max(0, Math.min(t * 60, d.length - 1)), i = Math.floor(x), a = d[i]
      return (a + ((d[i + 1] ?? a) - a) * (x - i)) / 255
    },
    on(name, f) { calls[name] = f; return music },
    bar: {offsetHeight: bar}, rest() {}, queue() {}, open() {}, toggle() {}, seek() {}, next() {}, previous() {}, setVolume() {}
  }
  window.createListening = () => music
  window.startKit = () => {
    music.record = record; music.track = track
    calls.track({record: null, track: null}); calls.state()
  }
}

async function pictures() {
  const {chromium} = require(process.env.PLAYWRIGHT || 'playwright-core')
  const page_of = fs.readFileSync(path.join(dir, 'index.html'), 'utf8')
    .replace(/<script src="\.\.\/\.\.\/data[^>]*><\/script>/g, '')      // the kit of real records
    .replace('<head>', '')
    .replace('<meta charset="utf-8">', `<meta charset="utf-8"><base href="${pathToFileURL(dir)}/">`)
    .replace('</html>', '<style>#label{visibility:hidden}</style></html>')
  if (/listening-kit/.test(page_of)) throw Error('the kit is still in the page')
  const work = fs.mkdtempSync(path.join(process.env.TMPDIR || path.dirname(path.resolve(json)), 'counterpoint-'))
  const file = path.join(work, 'page.html')
  fs.writeFileSync(file, page_of)
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM || '/usr/bin/chromium', headless: true, timeout: 60000,
    env: {...process.env, DRI_PRIME: 'pci-0000_03_00_0!'},
    args: ['--headless=new', '--use-angle=vulkan', '--enable-features=Vulkan', '--ignore-gpu-blocklist', '--enable-gpu',
      '--no-sandbox', '--mute-audio', '--disable-dev-shm-usage', '--force-color-profile=srgb']
  })
  const parts = []
  try {
    for (const [i, picture] of data.pictures.entries()) {
      if (picture.window.join() !== [W, H].join()) throw Error('another window')
      const context = await browser.newContext({viewport: {width: W, height: H}, deviceScaleFactor: 1, reducedMotion: 'no-preference'})
      const page = await context.newPage()
      page.setDefaultTimeout(30000)
      const errors = []
      page.on('pageerror', e => errors.push(e))
      await page.addInitScript(kit, {picture, song: data.songs[picture.song], names: ROWS, bar: BAR})
      await page.goto(pathToFileURL(file).href)
      await page.evaluate(() => startKit())
      await page.waitForFunction(() => draw.look('one') && sleeve.complete && sleeve.naturalWidth)
      const rect = await page.evaluate(async () => {
        await document.fonts.ready
        resize()                                         // the bar's height is known only now
        await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))
        measure()
        const r = sleeve.getBoundingClientRect()
        return [r.x, r.y, r.width, r.height]
      })
      await page.waitForTimeout(300)
      if (errors.length) throw errors[0]
      const png = await page.screenshot()
      if (out) fs.writeFileSync(path.join(out, `page-${i}.png`), png)
      const means = await page.evaluate(async ({src, W, H, CELL}) => {
        const image = new Image()
        image.src = src
        await image.decode()
        const paper = document.createElement('canvas')
        paper.width = W; paper.height = H
        const pen = paper.getContext('2d', {willReadFrequently: true})
        pen.drawImage(image, 0, 0)
        const px = pen.getImageData(0, 0, W, H).data, means = []
        for (let y = 0; y < H; y += CELL) for (let x = 0; x < W; x += CELL) for (let c = 0; c < 3; c++) {
          let sum = 0
          for (let j = 0; j < CELL; j++) for (let i = 0; i < CELL; i++) sum += px[((y + j) * W + x + i) * 4 + c]
          means.push(Math.round(sum / CELL / CELL))
        }
        return means
      }, {src: 'data:image/png;base64,' + png.toString('base64'), W, H, CELL})
      const head = Buffer.alloc(16)
      rect.forEach((v, i) => head.writeFloatLE(v, i * 4))
      parts.push(head, Buffer.from(means))
      console.log('picture', i, 'sleeve', rect.map(v => v.toFixed(1)).join(' '))
      await context.close()
    }
  } finally {
    await browser.close()
    fs.rmSync(work, {recursive: true, force: true})
  }
  fs.writeFileSync(path.join(__dirname, 'page.bin'), Buffer.concat(parts))
}

if (out === '--poses') poses()
else pictures().catch(e => { console.error(e); process.exitCode = 1 })
