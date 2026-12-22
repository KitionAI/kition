// For check-webkit-errno.sh only: opens `PAGES` WebKit pages, each in its own web process, that
// make garbage and draw on canvases (so Skia compiles shaders while the collector suspends the
// thread), and prints how many stopped answering.
import { webkit } from 'playwright'

const PAGES = Number(process.env.PAGES ?? 18)
const AT_ONCE = 3

function draw() {
  const canvas = (size) => Object.assign(document.body.appendChild(document.createElement('canvas')), { width: size, height: size })
  const modes = ['source-over', 'multiply', 'screen', 'overlay', 'color-dodge', 'hard-light', 'difference', 'hue', 'luminosity', 'xor']
  const filters = ['none', 'blur(3px)', 'grayscale(0.5)', 'hue-rotate(40deg)', 'drop-shadow(2px 2px 3px red)']
  let frame = 0
  let kept = []
  window.frames_drawn = 0
  const step = () => {
    // Garbage, some of it kept a while, so full collections run beside the drawing.
    for (let i = 0; i < 40000; i += 1) kept.push({ i, text: `n${i}`, list: [i] })
    if (kept.length > 400000) kept = []
    const target = canvas(300)
    const c = target.getContext('2d')
    const gradient = frame % 3 === 0 ? c.createLinearGradient(0, 0, 300, 300) : frame % 3 === 1 ? c.createRadialGradient(150, 150, 10, 150, 150, 150) : c.createConicGradient(1, 150, 150)
    for (let i = 0; i <= 2 + (frame % 7); i += 1) gradient.addColorStop(i / (2 + (frame % 7)), `hsl(${i * 47} 80% 50% / 0.8)`)
    c.globalCompositeOperation = modes[frame % modes.length]
    c.filter = filters[frame % filters.length]
    c.fillStyle = gradient
    c.fillRect(0, 0, 300, 300)
    c.beginPath(); c.arc(150, 150, 90, 0, 5); c.fill()
    c.font = '40px sans-serif'; c.strokeText(`Frame ${frame}`, 20, 150)
    const pixels = c.getImageData(0, 0, 300, 300)
    c.putImageData(pixels, 3, 3)
    target.style.cssText = `border-radius: ${frame % 40}px; filter: ${filters[(frame + 1) % filters.length]}; mix-blend-mode: ${modes[1 + (frame % 8)]}; transform: rotate(${frame}deg)`
    if (document.querySelectorAll('canvas').length > 6) document.querySelector('canvas').remove()
    frame += 1
    window.frames_drawn = frame
    requestAnimationFrame(step)
  }
  requestAnimationFrame(step)
}

const within = (promise, ms) => Promise.race([promise, new Promise((done) => setTimeout(() => done(null), ms))])

const browser = await webkit.launch()
let stopped = 0
let frames = 0
async function one() {
  const context = await browser.newContext()
  const page = await context.newPage()
  await page.goto('data:text/html,<body></body>')
  await page.evaluate(draw)
  await new Promise((done) => setTimeout(done, 4000))
  const drawn = await within(page.evaluate(() => window.frames_drawn).catch(() => null), 15000)
  if (drawn === null) stopped += 1
  else frames += drawn
  await within(context.close().catch(() => null), 15000)
}
for (let i = 0; i < PAGES; i += AT_ONCE) await Promise.all(Array.from({ length: Math.min(AT_ONCE, PAGES - i) }, one))
console.log(`pages=${PAGES} stopped=${stopped} frames=${frames}`)
await within(browser.close().catch(() => null), 15000)
process.exit(0)
