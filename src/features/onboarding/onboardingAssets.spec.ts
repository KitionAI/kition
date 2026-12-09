import { describe, it, expect } from 'vitest'
import { readFileSync, existsSync, readdirSync } from 'node:fs'
import { relative, resolve } from 'node:path'
import { inflateRawSync } from 'node:zlib'

const dir = resolve(__dirname, '../../../public/onboarding')

type PackFile = { asset: string; filename: string }
type Pack = { id: string; name: string; summary: string; folder: string; firstRun?: boolean; files: PackFile[] }

const SAMPLE_PROJECT_FILES = [
  'Opening brief.md',
  'Launch tasks.ktable',
  'Opening plan.kboard',
  'Loan proposal.docx',
  'First-year budget.xlsx',
  'Opening pitch.pptx',
  'Catering order form.pdf',
  'Landing page.html',
  'Opening poster.psd',
  'Logo.kvector',
  'Menu.klayout',
  'Ordering app.kdesign',
  'Opening teaser.kfilm',
  'Logo reveal.kmotion',
  'Floor plan.dxf',
  'Espresso cup.kscene',
]

const TABLE_TEMPLATES: PackFile[] = [
  { asset: 'templates/task-tracker.ktable', filename: 'Task Tracker.ktable' },
  { asset: 'templates/thumbnail-generator.ktable', filename: 'YouTube & TikTok Thumbnail Generator.ktable' },
  { asset: 'templates/receipt-ocr-table.ktable', filename: 'Receipt OCR Table.ktable' },
  { asset: 'templates/leads-landing-page.ktable', filename: 'Leads Landing Page.ktable' },
  { asset: 'templates/sdr-cold-call-manager.ktable', filename: 'SDR Cold Call Manager.ktable' },
  { asset: 'templates/product-launch-website.ktable', filename: 'Product Launch Website.ktable' },
  { asset: 'templates/batch-product-designer.ktable', filename: 'Batch Product Designer.ktable' },
  { asset: 'templates/simple-client-crm.ktable', filename: 'Simple Client CRM.ktable' },
  { asset: 'templates/restaurant-operations.ktable', filename: 'Restaurant Operations.ktable' },
  { asset: 'templates/business-analytics-dashboard.ktable', filename: 'Business Analytics Dashboard.ktable' },
  { asset: 'templates/project-gantt-planner.ktable', filename: 'Project Gantt Planner.ktable' },
]

/** The leading bytes of each file kind whose signature is simple to check. */
const SIGNATURES: Record<string, string> = {
  '.pdf': '%PDF',
  '.docx': 'PK\u0003\u0004',
  '.xlsx': 'PK\u0003\u0004',
  '.pptx': 'PK\u0003\u0004',
  '.psd': '8BPS',
  '.ktable': 'PK\u0003\u0004',
}

const MB = 1024 * 1024

/** A file's bytes from a ZIP container (a Kition document file), by its local file header. */
function containerEntry(bytes: Buffer, name: string) {
  for (let at = 0; bytes.readUInt32LE(at) === 0x04034b50; ) {
    const method = bytes.readUInt16LE(at + 8)
    const size = bytes.readUInt32LE(at + 18)
    const nameLength = bytes.readUInt16LE(at + 26)
    const extraLength = bytes.readUInt16LE(at + 28)
    const start = at + 30 + nameLength + extraLength
    if (bytes.subarray(at + 30, at + 30 + nameLength).toString('utf8') === name) {
      const data = bytes.subarray(start, start + size)
      return method === 0 ? data : inflateRawSync(data)
    }
    at = start + size
  }
  throw new Error(`no ${name} in the container`)
}

function readManifest() {
  return JSON.parse(readFileSync(resolve(dir, 'manifest.json'), 'utf8')) as {
    version: number
    folder: string
    welcome: { filename: string; asset: string; folder?: string }
    images: PackFile[]
    packs: Pack[]
    [key: string]: unknown
  }
}

function extension(filename: string) {
  const dot = filename.lastIndexOf('.')
  return dot > 0 ? filename.slice(dot).toLowerCase() : ''
}

describe('onboarding static assets', () => {
  it('manifest references files that all exist on disk', () => {
    const manifest = readManifest()
    expect(manifest.version).toBe(21)
    expect(manifest.folder).toBe('Getting Started')
    expect(typeof manifest.welcome.filename).toBe('string')
    expect(manifest.welcome.asset).toBe('welcome.md')
    expect(manifest.welcome.folder).toBe('Getting Started')
    expect(existsSync(resolve(dir, manifest.welcome.asset))).toBe(true)
    expect(Object.keys(manifest).sort()).toEqual(['folder', 'images', 'packs', 'version', 'welcome'])
    expect(manifest.images).toEqual([
      { asset: 'logo.png', filename: 'logo.png' },
    ])
    expect(existsSync(resolve(dir, manifest.images[0].asset))).toBe(true)
    expect(manifest.guides).toBeUndefined()
    expect(existsSync(resolve(dir, 'demos'))).toBe(false)

    expect(manifest.packs.map((pack) => pack.id)).toEqual(['lantern-coffee', 'table-templates'])
    expect(manifest.packs.map((pack) => pack.name)).toEqual(['Lantern Coffee', 'Table templates'])
    expect(manifest.packs.map((pack) => pack.folder)).toEqual(['Lantern Coffee', 'Table templates'])
    expect(manifest.packs.map((pack) => pack.firstRun === true)).toEqual([true, false])
    for (const pack of manifest.packs) {
      expect(Object.keys(pack).every((key) => ['id', 'name', 'summary', 'folder', 'firstRun', 'files'].includes(key))).toBe(true)
      expect(pack.summary.length).toBeGreaterThan(0)
    }

    const [project, templates] = manifest.packs
    expect(project.files).toEqual(SAMPLE_PROJECT_FILES.map((filename) => ({ asset: `project/${filename}`, filename })))
    expect(templates.files).toEqual(TABLE_TEMPLATES)
    // Nothing is built into the project folder that the manifest does not ship.
    expect(readdirSync(resolve(dir, 'project')).sort()).toEqual([...SAMPLE_PROJECT_FILES].sort())

    for (const pack of manifest.packs) {
      for (const file of pack.files) {
        const path = resolve(dir, file.asset)
        expect(existsSync(path), file.asset).toBe(true)
        const bytes = readFileSync(path)
        expect(bytes.byteLength, file.asset).toBeGreaterThan(0)
        const signature = SIGNATURES[extension(file.filename)]
        if (signature) {
          expect(bytes.subarray(0, signature.length).toString('latin1'), file.asset).toBe(signature)
        }
      }
    }
    const html = readFileSync(resolve(dir, 'project/Landing page.html'), 'utf8')
    expect(html.slice(0, 15).toLowerCase()).toBe('<!doctype html>')

    // A table template is a Table document file (a ZIP container whose content.json is the
    // document) that holds its sample records.
    for (const table of templates.files) {
      const content = containerEntry(readFileSync(resolve(dir, table.asset)), 'content.json')
      expect(content.includes(Buffer.from('"$type":"Record"')), table.asset).toBe(true)
      if ([
        'Batch Product Designer.ktable',
        'Receipt OCR Table.ktable',
        'YouTube & TikTok Thumbnail Generator.ktable',
      ].includes(table.filename)) {
        expect(content.includes(Buffer.from('kition-bundled:/templates/'))).toBe(true)
        expect(content.includes(Buffer.from('image/webp'))).toBe(true)
        expect(content.includes(Buffer.from('image/png'))).toBe(false)
      }
    }
  })

  it('keeps the first-run sample project small', () => {
    const manifest = readManifest()
    let total = 0
    for (const pack of manifest.packs.filter((each) => each.firstRun)) {
      for (const file of pack.files) {
        const size = readFileSync(resolve(dir, file.asset)).byteLength
        expect(size, file.asset).toBeLessThanOrEqual(1.5 * MB)
        total += size
      }
    }
    expect(total).toBeGreaterThan(0)
    expect(total).toBeLessThan(6 * MB)
  })

  it('keeps every first-run file inside Getting Started', () => {
    const manifest = readManifest()
    expect(manifest.folder).toBe('Getting Started')
    expect(manifest.welcome).toMatchObject({
      filename: 'Welcome to Kition.md',
      folder: 'Getting Started',
    })
    const firstRun = manifest.packs.filter((pack) => pack.firstRun)
    expect(firstRun.map((pack) => pack.folder)).toEqual(['Lantern Coffee'])
    // A pack folder and a file name are one plain name each, so every file lands in
    // Getting Started/<pack folder>/<file name> and nowhere else.
    const plainName = /^[^/\\]+$/
    for (const pack of manifest.packs) {
      expect(pack.folder).toMatch(plainName)
      expect(pack.folder.startsWith('.')).toBe(false)
      for (const file of pack.files) {
        expect(file.filename).toMatch(plainName)
        expect(file.filename.startsWith('.')).toBe(false)
      }
      expect(new Set(pack.files.map((file) => file.filename.toLowerCase())).size).toBe(pack.files.length)
    }
    for (const image of manifest.images) expect(image.filename).toMatch(plainName)
  })

  it('keeps every optional onboarding guide valid for on-demand import', () => {
    const manifest = JSON.parse(readFileSync(resolve(dir, 'guides.json'), 'utf8'))
    const referenced = new Set(['guides.json'])

    const receiptGuide = manifest.guides.find(
      (guide: { slug: string }) => guide.slug === 'receipt-extraction',
    )
    expect(receiptGuide?.assets).toBeUndefined()
    expect(manifest.guides.map((guide: { displayName: string }) => guide.displayName)).toEqual([
      'Receipt Extraction',
      'Product Content',
    ])

    for (const guide of manifest.guides) {
      expect(guide.slug.toLowerCase()).not.toContain('case')
      expect(guide.displayName.toLowerCase()).not.toContain('case')
      referenced.add(`${guide.slug}/${guide.intro}`)
      expect(guide.seeds).toEqual([])
      expect(existsSync(resolve(dir, guide.slug, 'seeds'))).toBe(false)
      if (guide.tableFile) referenced.add(`${guide.slug}/${guide.tableFile}`)
      for (const seed of guide.seeds) referenced.add(`${guide.slug}/seeds/${seed}`)
      for (const asset of guide.assets ?? []) referenced.add(`${guide.slug}/assets/${asset}`)
    }

    const guideSlugs = new Set(manifest.guides.map((guide: { slug: string }) => guide.slug))
    const actual = readdirSync(dir, { recursive: true, withFileTypes: true })
      .filter((entry) => entry.isFile())
      .map((entry) => relative(dir, resolve(entry.parentPath, entry.name)))
      .filter((path) => path === 'guides.json' || guideSlugs.has(path.split('/')[0]))

    expect(actual.sort()).toEqual([...referenced].sort())
  })

  it('ships one English welcome note that links every file of the sample project', () => {
    const english = readFileSync(resolve(dir, 'welcome.md'), 'utf8')
    expect(english.startsWith('![Kition](logo.png)')).toBe(true)
    expect(english).toMatch(/^# Welcome to Kition/m)
    for (const filename of SAMPLE_PROJECT_FILES) {
      expect(english).toContain(`[[Getting Started/Lantern Coffee/${filename}]]`)
    }
    expect(english).not.toContain('Template Center')
    for (const folder of ['Projects & Planning', 'AI & Creative', 'Sales & Customer', 'Operations & Analytics']) {
      expect(english).not.toContain(`[[Getting Started/${folder}/`)
    }
    // The only table it links is the sample project's.
    expect(english).not.toMatch(/\[\[(?!Getting Started\/Lantern Coffee\/)[^\]]*\.ktable\]\]/)
    expect(english.toLowerCase()).not.toContain('workflow')

    expect(readdirSync(dir).filter((name) => /^welcome\..+\.md$/.test(name))).toEqual([])
  })
})
