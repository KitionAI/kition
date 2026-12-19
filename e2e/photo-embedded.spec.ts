import { createHash } from 'node:crypto'
import fs from 'node:fs/promises'
import path from 'node:path'
import { expect, test } from '@playwright/test'
import { kitEngine, openInKitFrame, openTreeFile, kdmStateVersion } from './helpers/embeddedKit'
import { dismissFirstRunActivation } from './helpers/onboarding'

type NodePhotoDocument = { save(): Uint8Array; execute(command: string, params: string): string; free(): void }
const engine = kitEngine<{ PhotoDocument: { create(name: string, width: number, height: number): NodePhotoDocument } }>('photo', 'kition_photo_kit')

/** A real image made by the same engine the page runs: a background and one pixel layer. */
async function posterFixture(width = 480, height = 320) {
  const sdk = await engine.load()
  const doc = sdk.PhotoDocument.create('Poster.psd', width, height)
  doc.execute('layer.new.layer', JSON.stringify({ name: 'Ink' }))
  const bytes = doc.save()
  doc.free()
  return Buffer.from(bytes)
}

test('opens an image in the Photo kit’s own editor, paints in it, and saves it through Kition', async ({ page, baseURL }, testInfo) => {
  test.skip(!engine.built, 'the Photo kit editor is not built into public/kits/photo-ui')
  test.setTimeout(120_000)
  const { host, saves, kit } = await openInKitFrame(page, baseURL!, 'Poster.psd', await posterFixture())
  try {
    await expect(kit.getByTestId('photo-status')).toContainText('2 layers', { timeout: 60_000 })
    await expect(kit.getByTestId('photo-menu-Image')).toHaveText('Image')
    await expect(page.getByTestId('kit-opening')).toHaveCount(0)
    // Nothing of Kition floats over the kit, whose panels reach the right edge, and the kit's own
    // Ask Agent opens the Agent: the topbar shows no Open AI Chat beside it.
    await expect(kit.locator('[data-kit-ui-id="action:agent"]')).toBeVisible()
    await expect(page.getByTestId('workspace-agent-open')).toHaveCount(0)

    // A brush stroke on the canvas, then a new layer from the Layers panel.
    const region = (await kit.getByTestId('photo-canvas-region').boundingBox())!
    await page.mouse.move(region.x + region.width * 0.4, region.y + region.height * 0.5)
    await page.mouse.down()
    await page.mouse.move(region.x + region.width * 0.4 + 80, region.y + region.height * 0.5 + 30, { steps: 6 })
    await page.mouse.up()
    await expect(kit.getByTestId('photo-unsaved')).toBeVisible()
    await kit.getByTestId('photo-layer-new').click()
    await expect(kit.getByTestId('photo-status')).toContainText('3 layers')
    await page.screenshot({ path: testInfo.outputPath('photo-embedded.png') })

    await kit.getByTestId('photo-save').click()
    await expect(kit.getByTestId('photo-unsaved')).toHaveCount(0, { timeout: 30_000 })
    expect(saves.map((save) => save.path)).toEqual(['Poster.psd'])
  } finally {
    await host.dispose()
  }
})

test('keeps a PSD’s KDM state across a save and a reopen, and opens a file changed elsewhere plainly', async ({ page, baseURL }) => {
  test.skip(!engine.built, 'the Photo kit editor is not built into public/kits/photo-ui')
  test.setTimeout(180_000)
  const name = 'Replica.psd'
  const { host, kit } = await openInKitFrame(page, baseURL!, name, await posterFixture(96, 64), {}, { persist: true })
  const reopen = async () => {
    await page.reload({ waitUntil: 'domcontentloaded' })
    await dismissFirstRunActivation(page)
    return openTreeFile(page, name)
  }
  try {
    await expect(kit.getByTestId('photo-status')).toContainText('2 layers', { timeout: 60_000 })
    await kit.getByTestId('photo-layer-new').click()
    await expect(kit.getByTestId('photo-status')).toContainText('3 layers')
    await kit.getByTestId('photo-save').click()
    await expect(kit.getByTestId('photo-unsaved')).toHaveCount(0, { timeout: 30_000 })

    // The KDM state sits in the document store under the file's identity, with the saved file's stamp.
    const store = path.join(host.root, '.kition', 'data')
    const readJson = async (file: string) => JSON.parse(await fs.readFile(path.join(store, file), 'utf8').catch(() => '{}'))
    await expect.poll(async () => (await readJson('index.json')).entries?.[name] ?? null, { timeout: 15_000 }).not.toBeNull()
    const fileId = (await readJson('index.json')).entries[name] as string
    await expect.poll(async () => (await readJson(`${fileId}/meta.json`)).meta?.kit ?? null).toBe('kit.photo')
    // The KDM state's blobs, one content-addressed file each.
    expect((await fs.stat(path.join(store, fileId, 'blobs'))).isDirectory()).toBe(true)
    const saved = await kdmStateVersion(page, name)
    expect(saved).not.toBe('')
    // The manifest (store format 3) names the snapshot in state.bin by its hash, and the version it holds.
    const manifest = async () => {
      const meta = await readJson(`${fileId}/meta.json`)
      const state = await fs.readFile(path.join(store, fileId, 'state.bin')).catch(() => Buffer.alloc(0))
      return { format: meta.format, version: Buffer.from(meta.version ?? '', 'base64').toString('hex'), stateMatches: meta.state?.sha256 === createHash('sha256').update(state).digest('hex') }
    }
    await expect.poll(manifest, { timeout: 15_000 }).toEqual({ format: 3, version: saved, stateMatches: true })

    // Reopened, the image is the KDM state it was saved with.
    const reopened = await reopen()
    await expect(reopened.getByTestId('photo-status')).toContainText('3 layers', { timeout: 60_000 })
    await expect.poll(() => kdmStateVersion(page, name).catch(() => ''), { timeout: 15_000 }).toBe(saved)
    await expect(reopened.getByTestId('photo-unsaved')).toHaveCount(0)

    // A second save replaces the stored snapshot whole with one of both edits; reopened, the image is both.
    await reopened.getByTestId('photo-layer-new').click()
    await expect(reopened.getByTestId('photo-status')).toContainText('4 layers')
    await reopened.getByTestId('photo-save').click()
    await expect(reopened.getByTestId('photo-unsaved')).toHaveCount(0, { timeout: 30_000 })
    const appended = await kdmStateVersion(page, name)
    expect(appended).not.toBe(saved)
    await expect.poll(manifest, { timeout: 15_000 }).toEqual({ format: 3, version: appended, stateMatches: true })
    const again = await reopen()
    await expect(again.getByTestId('photo-status')).toContainText('4 layers', { timeout: 60_000 })
    await expect.poll(() => kdmStateVersion(page, name).catch(() => ''), { timeout: 15_000 }).toBe(appended)

    // A file changed elsewhere (a new stamp) opens plainly: what the file holds, a new KDM state.
    await fs.writeFile(path.join(host.root, name), await posterFixture(96, 64))
    const changed = await reopen()
    await expect(changed.getByTestId('photo-status')).toContainText('2 layers', { timeout: 60_000 })
    await expect.poll(() => kdmStateVersion(page, name).catch(() => ''), { timeout: 15_000 }).not.toBe('')
    expect(await kdmStateVersion(page, name)).not.toBe(saved)
  } finally {
    await host.dispose()
  }
})

test("Photo's File menu saves its current image through Desktop's Save As service", async ({ page, baseURL }) => {
  const original = await posterFixture(64, 64)
  const { host, kit } = await openInKitFrame(page, baseURL!, 'Poster.psd', original, {}, { persist: true })
  try {
    await expect(kit.getByTestId('photo-status')).toContainText('2 layers')
    await kit.getByTestId('photo-layer-new').click()
    await expect(kit.getByTestId('photo-status')).toContainText('3 layers')
    await kit.getByTestId('photo-menu-File').click()
    await kit.getByTestId('photo-file-save-as').click()
    await page.getByTestId('kit-file-picker-name').fill('Second.psd')
    await page.getByTestId('kit-file-picker-confirm').click()
    await expect(page.locator('[data-active="true"][data-testid="kit-frame"]')).toHaveAttribute('data-path', 'Second.psd')
    await expect(kit.getByTestId('photo-status')).toContainText('3 layers')
    expect(await fs.readFile(path.join(host.root, 'Poster.psd'))).toEqual(original)
  } finally {
    await host.dispose()
  }
})
