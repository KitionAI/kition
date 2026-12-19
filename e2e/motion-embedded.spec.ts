import fs from 'node:fs/promises'
import path from 'node:path'
import { expect, test } from '@playwright/test'
import { kitEngine, kitPackageHasKdmStateInfo, openInKitFrame, openTreeFile, kdmStateVersion } from './helpers/embeddedKit'
import { dismissFirstRunActivation } from './helpers/onboarding'
import { canReadBlobBodies } from './helpers/requestBody'

type NodeMotionDocument = { save(): Uint8Array; execute(command: string, params: string): string; inspect(): string; free(): void }
const engine = kitEngine<{ MotionDocument: { create(name: string, width: number, height: number): NodeMotionDocument } }>('motion', 'kition_motion_kit')

test.beforeAll(() => {
  expect(engine.built, 'Build or fetch public/kits/motion-ui before running the Motion gate').toBe(true)
  expect(kitPackageHasKdmStateInfo('motion', 'kition_motion_kit'), 'The Motion package must support kdmState/info').toBe(true)
})

const SECOND = 254_016_000_000

/** A real project made by the same engine the page runs: a 2-second composition with a fading solid. */
async function introFixture() {
  const sdk = await engine.load()
  const doc = sdk.MotionDocument.create('Intro.kmotion', 640, 360)
  // Times are ticks, 254016000000 a second.
  doc.execute('comp.settings', JSON.stringify({ duration: 2 * SECOND }))
  doc.execute('layer.newSolid', JSON.stringify({ name: 'Red', color: { rgb: '#FF0000' } }))
  const layer = (JSON.parse(doc.inspect()) as { info: { layers: Array<{ id: number }> } }).info.layers[0].id
  doc.execute('prop.addKey', JSON.stringify({ layer, path: 'transform/opacity', time: 0, value: 0 }))
  doc.execute('prop.addKey', JSON.stringify({ layer, path: 'transform/opacity', time: SECOND, value: 1 }))
  doc.execute('layer.select', JSON.stringify({ layers: [] }))
  const bytes = doc.save()
  doc.free()
  return Buffer.from(bytes)
}

test('opens a motion project in the Motion kit’s own editor, animates it, and renders through Kition', async ({ page, baseURL, browserName }, testInfo) => {
  test.setTimeout(180_000)
  const { host, saves, kit } = await openInKitFrame(page, baseURL!, 'Intro.kmotion', await introFixture())
  try {
    await expect(kit.getByTestId('motion-status')).toContainText('1 layer', { timeout: 60_000 })
    await expect(kit.getByTestId('motion-menu-Composition')).toHaveText('Composition')
    await expect(page.getByTestId('kit-opening')).toHaveCount(0)

    // Scrub to the middle; a new text layer from the transport's menu.
    const ruler = (await kit.getByTestId('motion-ruler').boundingBox())!
    await page.mouse.click(ruler.x + ruler.width / 2, ruler.y + ruler.height / 2)
    await expect(kit.getByTestId('motion-timecode')).not.toHaveText('0:00:00:00')
    await kit.getByTestId('motion-new-layer').click()
    await kit.getByTestId('motion-new-text').click()
    await expect(kit.getByTestId('motion-status')).toContainText('2 layers')
    await expect(kit.getByTestId('motion-unsaved')).toBeVisible()
    await page.screenshot({ path: testInfo.outputPath('motion-embedded.png') })

    // Rendering writes an MP4 beside the project, as a new file (host/write, export), named after the
    // composition ('Comp 1'). File ▸ Export ▸ More Export Options… opens kit-editor's export dialog;
    // its Export button renders with the defaults (whole composition, MP4).
    await kit.getByTestId('motion-menu-File').click()
    await kit.getByTestId('motion-file-export-menu').hover()
    await kit.getByTestId('motion-file-export-more').click()
    await kit.getByTestId('motion-export-dialog-export').click()
    await expect.poll(() => saves.map((save) => save.path), { timeout: 120_000 }).toContain('Comp 1.mp4')

    // The Motion kit saves by itself (its frame has no Save button): the project is written through Kition.
    await expect(kit.getByTestId('motion-unsaved')).toHaveCount(0, { timeout: 30_000 })
    await expect.poll(() => saves.map((save) => save.path), { timeout: 30_000 }).toContain('Intro.kmotion')
    if (canReadBlobBodies(browserName)) expect(saves.find((save) => save.path === 'Comp 1.mp4')!.bytes.subarray(4, 8).toString()).toBe('ftyp')
  } finally {
    await host.dispose()
  }
})

test('keeps a motion project’s KDM state across a save and a reopen, and opens a file changed elsewhere plainly', async ({ page, baseURL }) => {
  test.setTimeout(180_000)
  // A flat name: the document tree's own folder-expand toggle (clicked again on each reopen)
  // would otherwise collapse a folder a previous open already expanded.
  const name = 'Replica.kmotion'
  const { host, kit } = await openInKitFrame(page, baseURL!, name, await introFixture(), {}, { persist: true })
  const reopen = async () => {
    await page.reload({ waitUntil: 'domcontentloaded' })
    await dismissFirstRunActivation(page)
    return openTreeFile(page, name)
  }
  try {
    await expect(kit.getByTestId('motion-status')).toContainText('1 layer', { timeout: 60_000 })
    // A new text layer, then save.
    await kit.getByTestId('motion-new-layer').click()
    await kit.getByTestId('motion-new-text').click()
    await expect(kit.getByTestId('motion-status')).toContainText('2 layers')
    await kit.getByTestId('motion-save').click()
    await expect(kit.getByTestId('motion-unsaved')).toHaveCount(0, { timeout: 30_000 })

    // The KDM state sits in the document store under the file's identity, with the saved file's stamp.
    const store = path.join(host.root, '.kition', 'data')
    const readJson = async (file: string) => JSON.parse(await fs.readFile(path.join(store, file), 'utf8').catch(() => '{}'))
    await expect.poll(async () => (await readJson('index.json')).entries?.[name] ?? null, { timeout: 15_000 }).not.toBeNull()
    const fileId = (await readJson('index.json')).entries[name] as string
    await expect.poll(async () => (await readJson(`${fileId}/meta.json`)).meta?.kit ?? null).toBe('kit.motion')
    const saved = await kdmStateVersion(page, name)
    expect(saved).not.toBe('')

    // Reopened, the project is the KDM state it was saved with: the text layer survives.
    const reopened = await reopen()
    await expect(reopened.getByTestId('motion-status')).toContainText('2 layers', { timeout: 60_000 })
    await expect.poll(() => kdmStateVersion(page, name).catch(() => ''), { timeout: 15_000 }).toBe(saved)
    await expect(reopened.getByTestId('motion-unsaved')).toHaveCount(0)

    // A file changed elsewhere (a new stamp) opens plainly: what the file holds, a new KDM state.
    await fs.writeFile(path.join(host.root, name), await introFixture())
    const changed = await reopen()
    await expect(changed.getByTestId('motion-status')).toContainText('1 layer', { timeout: 60_000 })
    await expect.poll(() => kdmStateVersion(page, name).catch(() => ''), { timeout: 15_000 }).not.toBe('')
    expect(await kdmStateVersion(page, name)).not.toBe(saved)
  } finally {
    await host.dispose()
  }
})
