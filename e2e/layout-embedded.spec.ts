import { expect, test } from '@playwright/test'
import { kitEngine, openInKitFrame } from './helpers/embeddedKit'

type NodeLayoutDocument = { save(): Uint8Array; execute(command: string, params: string): string; free(): void }
const engine = kitEngine<{ LayoutDocument: { create(name: string, width: number, height: number): NodeLayoutDocument } }>('layout', 'kition_layout_kit')

/** A real layout made by the same engine the page runs: one page with a text frame. */
async function flyerFixture() {
  const sdk = await engine.load()
  const doc = sdk.LayoutDocument.create('Flyer.klayout', 612, 792)
  doc.execute('frame.add', JSON.stringify({ frame: { x: 54, y: 72, width: 504, height: 128 }, content: 'text', caret: true }))
  doc.execute('text.insert', JSON.stringify({ text: 'Spring concert' }))
  doc.execute('text.exitToFrame', '{}')
  doc.execute('edit.deselectAll', '{}')
  const bytes = doc.save()
  doc.free()
  return Buffer.from(bytes)
}

test('opens a layout in the Layout kit’s own editor, edits it there, and saves it through Kition', async ({ page, baseURL }, testInfo) => {
  test.skip(!engine.built, 'the Layout kit editor is not built into public/kits/layout-ui')
  test.setTimeout(120_000)
  const { host, saves, kit } = await openInKitFrame(page, baseURL!, 'Flyer.klayout', await flyerFixture(), {}, { modes: { 'kit.layout': 'menus' } })
  try {
    await expect(kit.getByTestId('layout-status')).toHaveText('1 page', { timeout: 60_000 })
    await expect(kit.getByTestId('layout-menu-Layout')).toHaveText('Layout')
    // In a frame narrower than 1360 px the dock is one column: Pages and Layers share a tab group.
    await kit.getByTestId('layout-dock-tab-pages').click()
    await expect(kit.getByTestId('layout-spread-0')).toBeVisible()
    await expect(page.getByTestId('kit-opening')).toHaveCount(0)

    // A page from the Pages panel, and a layer from the Layers panel.
    await kit.getByTestId('layout-add-page').click()
    await expect(kit.getByTestId('layout-status')).toHaveText('2 pages')
    await expect(kit.getByTestId('layout-unsaved')).toBeVisible()
    await kit.getByTestId('layout-dock-tab-layers').click()
    await kit.getByTestId('layout-new-layer').click()
    await expect(kit.getByTestId('layout-layers').getByText('Layer 2')).toBeVisible()
    await page.screenshot({ path: testInfo.outputPath('layout-embedded.png') })

    await kit.getByTestId('layout-save').click()
    await expect(kit.getByTestId('layout-unsaved')).toHaveCount(0)
    expect(saves.map((save) => save.path)).toEqual(['Flyer.klayout'])
  } finally {
    await host.dispose()
  }
})
