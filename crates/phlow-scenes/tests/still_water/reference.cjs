/* Draws the shots of ../still_water.rs with the approved page, into reference.bin.
 *
 *   cargo test -p phlow-scenes --test all -- --ignored write_the_scenes
 *   node reference.cjs APPROVED_DIR TARGET/still-water/scenes.json [OUT_DIR]
 *
 * APPROVED_DIR is the folder of the browser version that the scene was designed as, which is not in this repository.
 * OUT_DIR also gets the pictures whole. It
 * needs Chromium, and playwright-core at the path in PLAYWRIGHT. Nothing opens on the desktop, and
 * nothing is played. */
'use strict'
const fs = require('fs'), path = require('path'), {pathToFileURL} = require('url')
const [, , approved, json, out] = process.argv
const dir = path.resolve(approved), data = JSON.parse(fs.readFileSync(json, 'utf8')), CELL = 6

// Where the app leaves the approved picture on purpose: other stars, rings that move evenly, drops
// in perspective, and a small reflection that does not sparkle.
const CHANGES = [
  ['fract(sin(vec3(dot(i,vec2(12.9,78.2)),dot(i,vec2(39.3,11.1)),dot(i,vec2(73.1,52.2))))*43758.5)', 'texelFetch(grain,ivec2(i)&127,0).rgb'],
  ['tau*60.+frac+.5', 'tau*60.+1.-frac+.5'],
  ['vec4(X,y*2.-1.,0,1)', 'vec4(X*z,(y*2.-1.)*z,0,z)'],
  ['l=k*2.4', 'l=max(k*2.4,log2(512./(max(b.x,b.y)*px.y)))']
]

// The calmer lake, the same numbers as in ../../src/still_water/calm.rs:
// longer rings at 30 values a second, one drop in six to ten seconds, slower wind, clouds, glow
// and weather. Applied after CHANGES.
const PACE = {
  lake: [
    ['SIG = 256', 'SIG = 330'],
    ['float tau=max(rr,0.)/4.6;', 'float tau=max(rr,0.)/1.8;'],
    ['tau*60.+1.-frac+.5', 'tau*30.+1.-frac+.5'],
    ['float R=.62*d.z+.35;', 'float R=.28*d.z+.35;'],
    ['d.z<3.2', 'd.z<7.'],
    ['w=.055+.07*a,u=(r-.62*a)/w;', 'far=.28*a,w=.055+.113*far,u=(r-far)/w;'],
    ['exp(-a*1.5)*smoothstep(3.2,2.4,a)', 'exp(-far*2.42)*smoothstep(7.,5.25,a)']
  ],
  app: [
    ['SIG = 256, signal', 'SIG = 330, signal'],
    ['let frac = 0,', 'let steps = 0, frac = 0,'],
    ['for (let i = SIG - 1; i >= 0; i--) { const u = t - i / 60;', 'steps = 0;\n    for (let i = SIG * 2 + 600 - 1; i >= 0; i--) { const u = t - i / 60;'],
    ['push += (v - push) * (v > push ? .34 : .085); phase += mix(.95, 2.15, storm)', 'push += (v - push) * (1 - Math.exp(-1 / 60 / (v > push ? .7 : 2.5))); phase += mix(.24, .38, storm)'],
    ['signal.copyWithin(1, 0); signal[0]', 'if (++steps < 2) return;\n    steps = 0; signal.copyWithin(1, 0); signal[0]'],
    ['push * Math.sin(phase) * .15', 'push * Math.sin(phase) * .05'],
    ['Math.exp(-dt / 1.6)', 'Math.exp(-dt / 6)'],
    ['(l > breath ? .16 : .7)', '(l > breath ? 2 : 4)'],
    ['(.55 + 1.5 * storm); drift += dt * alive * (1 + 2.2 * storm)', '(.20 + .25 * storm); drift += dt * alive * (.5 + .4 * storm)'],
    ['chop: mix(.10, mix(.30, 1.75, storm), alive)', 'chop: mix(.10, mix(.22, .70, storm), alive)'],
    ['rough: mix(.10, mix(.12, 1, storm), alive)', 'rough: mix(.10, mix(.10, .50, storm), alive)'],
    ['dropClock = .09; const many = 1 + Math.round(o * 2 * storm);\n        for (let i = 0; i < many; i++) {', '{'],
    ['(.5 + .9 * force(l))); }', '(.5 + .9 * force(l))); } dropClock = 6 + 4 * rnd();'],
    ['> 3.2) spots.splice', '> 7) spots.splice'],
    ['signal, frac, hy', 'signal, frac: (steps + frac) / 2, hy']
  ]
}

function swap(text, pairs) {
  for (const [from, to] of pairs) {
    if (text.split(from).length !== 2) throw Error('not there exactly once: ' + from)
    text = text.split(from).join(to)
  }
  return text
}

function source() {
  const lake = swap(swap(fs.readFileSync(path.join(dir, 'lake.js'), 'utf8'), CHANGES), PACE.lake)
  const app = swap(fs.readFileSync(path.join(dir, 'app.js'), 'utf8'), PACE.app)
  const page = fs.readFileSync(path.join(dir, 'index.html'), 'utf8')
    .replace(/<script src="\.\.\/\.\.\/data[^>]*><\/script>/g, '')      // the kit of real records
    .replace('<meta charset="utf-8">', () => `<meta charset="utf-8"><base href="${pathToFileURL(dir)}/">`)
    .replace('<script src="lake.js"></script>', () => `<script>${lake}</script>`)
    .replace('<script src="app.js"></script>', () => `<script>${app}</script>`)
  if (/listening-kit/.test(page) || /src="(lake|app)/.test(page)) throw Error('the page is not as expected')
  return page
}

// In the page, before its own scripts. Answers as the kit of the page does.
function kit({shot, data}) {
  const hex = text => Uint8Array.from({length: text.length / 2}, (_, i) => parseInt(text.substr(i * 2, 2), 16))
  const rows = {}
  for (const name in data.rows) rows[name] = hex(data.rows[name])
  const [index, many] = shot.place
  window.LISTENING_INDEX = shot.covers.map(({size: [w, h], rgba}, n) => {
    const paper = document.createElement('canvas')
    paper.width = w; paper.height = h
    paper.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(hex(rgba)), w, h), 0, 0)
    const tracks = Array.from({length: many}, (_, i) => ({n: i + 1, title: 'Song', artist: 'Nobody', length: data.length, data: rows, waveform: data.shape}))
    // The first four digits say where the clouds start.
    return {id: data.id + n, title: 'Record', artist: 'Nobody', cover: paper.toDataURL(), tracks}
  })
  const calls = {}, music = {
    here: '', index: window.LISTENING_INDEX, record: null, track: null, trackIndex: index, position: 0, duration: data.length, playing: false, volume: 1, bar: null,
    load: async () => {},
    row: name => rows[name],
    at(name, t = music.position) {
      const d = rows[name], x = Math.min(d.length - 1, Math.max(0, t * 60)), i = Math.floor(x), a = d[i]
      return (a + ((d[i + 1] ?? a) - a) * (x - i)) / 255
    },
    on(name, f) { calls[name] = f; return music }
  }
  for (const name of ['open', 'play', 'pause', 'toggle', 'seek', 'next', 'previous', 'setVolume', 'rest', 'queue', 'paint']) music[name] = () => {}
  window.createListening = () => music
  let kept = null
  window.requestAnimationFrame = f => { kept = f; return 1 }

  window.runTheShot = async () => {
    let stamp = 1000
    const canvas = document.getElementById('lake')
    for (const leg of shot.legs) {
      const record = window.LISTENING_INDEX[leg.record], old = music.record
      music.position = leg.from
      music.playing = leg.playing
      if (record !== old) {
        music.record = record; music.track = record.tracks[index]
        await calls.track({record: old, track: old?.tracks[index]})
        if (!document.querySelector('.art.on')) throw Error('no cover')
      } else calls.state()
      if (leg.press) canvas.dispatchEvent(new PointerEvent('pointerdown', {clientX: leg.press[0], clientY: leg.press[1], button: 0, bubbles: true}))
      for (let i = 1; i <= leg.pictures; i++) {
        if (leg.playing) music.position = leg.from + i / 60
        stamp += 1000 / 60
        const f = kept
        kept = null
        if (f) f(stamp)
        else if (leg.playing) throw Error('it does not ask for picture ' + i)
      }
      // The canvas keeps its picture only until the end of this task.
      if (leg === shot.legs.at(-1)) return canvas.toDataURL()
    }
  }
}

async function cells({src, CELL}) {
  const image = new Image()
  image.src = src
  await image.decode()
  const {naturalWidth: W, naturalHeight: H} = image, paper = document.createElement('canvas')
  paper.width = W; paper.height = H
  const pen = paper.getContext('2d', {willReadFrequently: true})
  pen.drawImage(image, 0, 0)
  const px = pen.getImageData(0, 0, W, H).data, means = []
  for (let y = 0; y < H; y += CELL) for (let x = 0; x < W; x += CELL) for (let c = 0; c < 3; c++) {
    let sum = 0
    for (let j = 0; j < CELL; j++) for (let i = 0; i < CELL; i++) sum += px[((y + j) * W + x + i) * 4 + c]
    means.push(Math.round(sum / CELL / CELL))
  }
  return {size: [W, H], means}
}

async function main() {
  const {chromium} = require(process.env.PLAYWRIGHT || 'playwright-core')
  const work = fs.mkdtempSync(path.join(process.env.TMPDIR || path.dirname(path.resolve(json)), 'still-water-'))
  const file = path.join(work, 'page.html'), parts = []
  let browser
  try {
    fs.writeFileSync(file, source())
    browser = await chromium.launch({
      executablePath: process.env.CHROMIUM || '/usr/bin/chromium', headless: true, timeout: 60000,
      env: {...process.env, DRI_PRIME: 'pci-0000_03_00_0!'},
      args: ['--headless=new', '--use-angle=vulkan', '--enable-features=Vulkan', '--ignore-gpu-blocklist', '--enable-gpu',
        '--no-sandbox', '--mute-audio', '--disable-dev-shm-usage', '--force-color-profile=srgb']
    })
    for (const [i, shot] of data.shots.entries()) {
      const [width, height] = shot.window
      const context = await browser.newContext({viewport: {width, height}, deviceScaleFactor: 1, reducedMotion: 'no-preference'})
      const page = await context.newPage(), errors = []
      page.setDefaultTimeout(60000)
      page.on('pageerror', e => errors.push(e))
      await page.addInitScript(kit, {shot, data: {...data, shots: undefined}})
      await page.goto(pathToFileURL(file).href)
      const card = await page.evaluate(() => {
        const gl = document.createElement('canvas').getContext('webgl2'), info = gl?.getExtension('WEBGL_debug_renderer_info')
        return info ? gl.getParameter(info.UNMASKED_RENDERER_WEBGL) : 'none'
      })
      if (/swiftshader|llvmpipe|none/i.test(card)) throw Error('drawn without the card: ' + card)
      const src = await page.evaluate(() => runTheShot())
      if (errors.length) throw errors[0]
      const {size, means} = await page.evaluate(cells, {src, CELL})
      if (size.join() !== shot.window.join()) throw Error('another size: ' + size)
      if (out) fs.writeFileSync(path.join(out, `page-${i + 1}.png`), Buffer.from(src.split(',')[1], 'base64'))
      parts.push(Buffer.from(means))
      console.log('picture', i + 1, card)
      await context.close()
    }
  } finally {
    await browser?.close()
    fs.rmSync(work, {recursive: true, force: true})
  }
  fs.writeFileSync(path.join(__dirname, 'reference.bin'), Buffer.concat(parts))
}
main().catch(e => { console.error(e); process.exitCode = 1 })
