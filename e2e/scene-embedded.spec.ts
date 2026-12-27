import { expect, test } from '@playwright/test'
import { kitEngine, openInKitFrame, openKitWorkspace, requireKitPackage } from './helpers/embeddedKit'

/**
 * Kition's 3D scenes are `.kscene` files the Scene kit (`kit.scene`, KitionAI/kition-scene) edits
 * in its own editor (KitFrame). This covers what Kition adds around the kit: opening a scene from
 * the tree, editing it, saving through Kition's file API, and the create menu making a new scene
 * with the kit's engine in the page. The editor's own behavior is tested in the kit's repository.
 */

type NodeSceneDocument = { execute(command: string, params: string): string; inspect(): string; savesPackages(): void; save(): Uint8Array; free(): void }
const engine = kitEngine<{ SceneDocument: { create(name: string, width: number, height: number): NodeSceneDocument; open(name: string, bytes: Uint8Array): NodeSceneDocument } }>('scene', 'kition_scene_kit')
const missing = 'the Scene kit is not built into public/kits/scene-ui (scripts/fetch-kits.mjs or scripts/build-kit-ui.sh scene)'

/**
 * A scene made by the engine the page runs: the starter scene and a sphere beside the cube. It carries its
 * meshes, as a copy someone sends does: the workspace it is written to has never kept them.
 */
async function roomFixture() {
  const sdk = await engine.load()
  const doc = sdk.SceneDocument.create('Room.kscene', 1280, 720)
  doc.execute('object.addUvSphere', JSON.stringify({ name: 'Ball', location: [3, 0, 1] }))
  doc.savesPackages()
  const bytes = Buffer.from(doc.save())
  doc.free()
  return bytes
}

/** The object names of a saved scene, as the engine reads it. */
async function objectsOf(bytes: Buffer) {
  const sdk = await engine.load()
  const doc = sdk.SceneDocument.open('Saved.kscene', bytes)
  const names = (JSON.parse(doc.inspect()) as { objects: Array<{ name: string }> }).objects.map((object) => object.name)
  doc.free()
  return names
}

test('opens a scene in the Scene kit’s own editor, edits it, and saves it through Kition', async ({ page, baseURL }, testInfo) => {
  test.skip(!engine.built, missing)
  test.setTimeout(120_000)
  const { host, saves, kit } = await openInKitFrame(page, baseURL!, 'Room.kscene', await roomFixture())
  try {
    await expect(kit.getByTestId('scene-status')).toContainText('4 objects', { timeout: 60_000 })
    await expect(page.getByTestId('kit-opening')).toHaveCount(0)
    await expect(kit.getByTestId('scene-outliner-item').filter({ hasText: 'Ball' })).toBeVisible()

    // Select the cube in the middle of the view and duplicate it. The viewport takes pointer input
    // only once the document is its size (`data-ready`, the kit's regressions/issue-early-viewport-input):
    // a click before then selects nothing new, and the sphere the fixture added last stays selected.
    const outliner = (name: string) => kit.locator(`[data-testid="scene-outliner-item"][data-name="${name}"]`)
    await expect(kit.getByTestId('scene-viewport')).toHaveAttribute('data-ready', 'true', { timeout: 60_000 })
    const viewport = (await kit.getByTestId('scene-viewport').boundingBox())!
    await page.mouse.click(viewport.x + viewport.width / 2, viewport.y + viewport.height / 2)
    await expect(outliner('Cube')).toHaveAttribute('data-selected', 'true')
    await expect(outliner('Ball')).not.toHaveAttribute('data-selected', 'true')
    // Shift+D copies the cube and moves the copy with the pointer; Enter ends the move where it
    // started, and only then is the copy part of the document (a save during the move holds the
    // scene before it).
    await page.keyboard.press('Shift+D')
    await page.keyboard.press('Enter')
    await expect(kit.getByTestId('scene-status')).toContainText('5 objects')
    await page.screenshot({ path: testInfo.outputPath('scene-embedded.png') })

    await page.keyboard.press('ControlOrMeta+s')
    await expect.poll(() => saves.map((save) => save.path), { timeout: 30_000 }).toEqual(['Room.kscene'])
    expect(await objectsOf(saves[0]!.bytes)).toEqual(['Cube', 'Light', 'Camera', 'Ball', 'Cube.001'])
  } finally {
    await host.dispose()
  }
})

test('makes a new scene with the Scene kit’s engine from the create menu and opens it in the kit', async ({ page, baseURL }) => {
  requireKitPackage('scene', engine.built, missing)
  test.setTimeout(120_000)
  const { host, saves } = await openKitWorkspace(page, baseURL!, {}, { persist: true })
  try {
    await page.locator('.document-private-heading .document-create-menu-anchor > button').click()
    await page.getByRole('group', { name: 'Engineering' }).getByTestId('workspace-create-scene').click()
    await expect.poll(() => saves.map((save) => save.path), { timeout: 60_000 }).toEqual(['Untitled scene.kscene'])
    expect(await objectsOf(saves[0]!.bytes)).toEqual(['Cube', 'Light', 'Camera'])
    await expect(page.locator('[data-testid="kit-frame"][data-active="true"]')).toBeVisible()
    const kit = page.frameLocator('[data-testid="kit-frame"][data-active="true"] [data-testid="kit-frame-window"]')
    await expect(kit.getByTestId('scene-status')).toContainText('3 objects', { timeout: 60_000 })
    // The first cube is there to be seen: its mesh is kept beside the file, not in it.
    await kit.locator('[data-testid="scene-outliner-item"][data-name="Cube"]').click()
    await expect(kit.getByTestId('scene-mesh-stats')).toContainText('8 vertices')
  } finally {
    await host.dispose()
  }
})

test('path traces a scene with parallel workers inside Kition’s kit frame', async ({ page, baseURL }) => {
  test.skip(!engine.built, missing)
  test.setTimeout(180_000)
  const { host, kit } = await openInKitFrame(page, baseURL!, 'Room.kscene', await roomFixture())
  try {
    await expect(kit.getByTestId('scene-status')).toContainText('4 objects', { timeout: 60_000 })
    // Render ▸ Render Image (the top bar holds no Render button since the kit frame redesign).
    await kit.getByTestId('scene-menu-Render').click()
    await kit.getByTestId('scene-cmd-render.image').click()
    await expect(kit.getByTestId('scene-render-dialog')).toBeVisible()
    await kit.getByTestId('scene-render-engine-path').click()
    // Path Tracing renders at once: stop that one, unless it ends before the click does.
    await expect(async () => {
      const cancel = kit.getByTestId('scene-render-cancel')
      if (await cancel.isVisible()) await cancel.click({ timeout: 1_000 })
      await expect(kit.getByTestId('scene-render-start')).toBeVisible({ timeout: 1_000 })
    }).toPass({ timeout: 60_000 })
    for (const [field, value] of [['scene-render-samples', '2'], ['scene-render-workers', '2']] as const) {
      const input = kit.getByTestId(field).locator('input')
      await input.fill(value)
      await input.press('Enter')
    }
    await kit.getByTestId('scene-render-start').click()
    // The kit frame lets the editor start its tracing workers: two of them render the picture.
    const progress = kit.getByTestId('scene-render-progress')
    await expect(progress).toHaveAttribute('data-state', 'done', { timeout: 150_000 })
    await expect(progress).toHaveAttribute('data-workers', '2')
    await expect(kit.getByTestId('scene-render-image')).toBeVisible()
  } finally {
    await host.dispose()
  }
})
