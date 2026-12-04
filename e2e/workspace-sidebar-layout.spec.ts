import { expect, test, type Page } from '@playwright/test'

import { mockLocalWorkspaceApi } from './helpers/mockApi'

const WIDTH_KEY = 'kition.document.sidebar.width.v1'

/** A browser workspace with more files than the sidebar shows at once. */
async function openLongWorkspace(page: Page) {
  await mockLocalWorkspaceApi(page)
  await page.addInitScript(() => {
    if (sessionStorage.getItem('sidebar-layout-seeded')) return
    sessionStorage.setItem('sidebar-layout-seeded', '1')
    const documents: Record<string, { updated_at: string; content: string }> = {}
    for (let index = 0; index < 40; index += 1) {
      documents[`note-${String(index).padStart(2, '0')}.md`] = { updated_at: '2026-12-01T00:00:00Z', content: `# Note ${index}\n` }
    }
    localStorage.setItem('kition.workspace.documents.v1', JSON.stringify(documents))
  })
  await page.goto('/documents')
  await expect(page.getByTestId('document-tree')).toBeVisible()
  await expect(page.locator('.document-tree-row', { hasText: 'note-39' })).toHaveCount(1)
}

/** The last tree row, scrolled to the end of the tree, is whole and on top, above the footer. */
async function expectLastRowClearOfFooter(page: Page) {
  const scroll = page.getByTestId('document-tree-drop-zone')
  await scroll.evaluate((element) => { element.scrollTop = element.scrollHeight })
  const lastRow = page.locator('.document-tree-row', { hasText: 'note-39' })
  await expect(lastRow).toBeVisible()
  const footer = await page.locator('.document-agent-section').boundingBox()
  const row = await lastRow.boundingBox()
  const area = await scroll.boundingBox()
  expect(footer && row && area).toBeTruthy()
  expect(area!.y + area!.height).toBeLessThanOrEqual(footer!.y + 0.5)
  expect(row!.y + row!.height).toBeLessThanOrEqual(footer!.y)
  expect(row!.y).toBeGreaterThanOrEqual(area!.y)
  // Nothing paints over the row: its bottom edge is hit-tested to the row itself.
  const onTop = await lastRow.evaluate((element) => {
    const box = element.getBoundingClientRect()
    const hit = document.elementFromPoint(box.left + box.width / 2, box.bottom - 2)
    return Boolean(hit && element.contains(hit))
  })
  expect(onTop).toBe(true)
}

test.use({ viewport: { width: 1400, height: 600 } })

test.describe('workspace sidebar layout', () => {
  test('every tree row scrolls fully into view above the footer, and the editor reaches the window bottom', async ({ page }) => {
    await openLongWorkspace(page)
    await expectLastRowClearOfFooter(page)

    const viewport = page.viewportSize()!
    const footer = await page.locator('.document-agent-section').boundingBox()
    expect(Math.round(footer!.y + footer!.height)).toBe(viewport.height)

    // Collapsed: the editor (where a kit frame sits) spans to the bottom edge, covered by nothing.
    await page.getByRole('button', { name: 'Collapse sidebar' }).click()
    await expect(page.locator('html')).toHaveAttribute('data-sidebar-collapsed', 'true')
    const editor = page.locator('.document-editor-panel')
    await expect.poll(async () => Math.round((await editor.boundingBox())!.x)).toBe(0)
    const editorBox = (await editor.boundingBox())!
    expect(Math.round(editorBox.y + editorBox.height)).toBe(viewport.height)
    const editorOnTop = await editor.evaluate((element) => {
      const box = element.getBoundingClientRect()
      const hit = document.elementFromPoint(box.left + box.width / 2, box.bottom - 4)
      return Boolean(hit && element.contains(hit))
    })
    expect(editorOnTop).toBe(true)

    await page.getByTestId('workspace-sidebar-expand').click()
    await expect(page.locator('html')).toHaveAttribute('data-sidebar-collapsed', 'false')
    await expectLastRowClearOfFooter(page)
  })

  test('dragging the sidebar edge over a kit frame follows the pointer once per frame and stores the width once', async ({ page }) => {
    await openLongWorkspace(page)
    // A frame over the editor, as a kit's frame is: it would swallow the pointer moves.
    await page.locator('.document-editor-panel').evaluate((panel) => {
      const frame = document.createElement('iframe')
      frame.srcdoc = '<body style="margin:0;height:100vh"></body>'
      frame.dataset.testid = 'test-kit-frame'
      frame.style.cssText = 'position:absolute;inset:0;width:100%;height:100%;border:0;z-index:5'
      panel.style.position = 'relative'
      panel.appendChild(frame)
    })
    await page.evaluate((key) => {
      const state = window as typeof window & { __widthWrites?: string[] }
      state.__widthWrites = []
      const setItem = Storage.prototype.setItem
      Storage.prototype.setItem = function (name: string, value: string) {
        if (name === key) state.__widthWrites!.push(value)
        return setItem.call(this, name, value)
      }
    }, WIDTH_KEY)

    const sidebar = page.locator('.document-sidebar')
    const handle = page.locator('.document-sidebar-resizer')
    const startWidth = Math.round((await sidebar.boundingBox())!.width)
    const handleBox = (await handle.boundingBox())!
    const y = handleBox.y + handleBox.height / 2
    const x = handleBox.x + handleBox.width / 2

    await page.mouse.move(x, y)
    await page.mouse.down()
    await expect(page.getByTestId('pane-resize-shield')).toHaveCount(1)
    await expect(handle).toHaveAttribute('data-dragging', 'true')

    // Many moves in one task: nothing is written until the next frame, then the last one is.
    const batched = await page.evaluate(async (target) => {
      const root = document.documentElement
      const before = root.style.getPropertyValue('--app-sidebar-width')
      for (let step = 1; step <= 20; step += 1) {
        window.dispatchEvent(new PointerEvent('pointermove', { pointerId: 1, clientX: target.x + step * 5, clientY: target.y, bubbles: true }))
      }
      const sameTask = root.style.getPropertyValue('--app-sidebar-width')
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
      return { before, sameTask, nextFrame: root.style.getPropertyValue('--app-sidebar-width') }
    }, { x, y })
    expect(batched.sameTask).toBe(batched.before)
    expect(batched.nextFrame).toBe(`${startWidth + 100}px`)

    // Real pointer moves across the frame: the sidebar follows them.
    const frameBox = (await page.getByTestId('test-kit-frame').boundingBox())!
    const targetX = x + 160
    expect(targetX).toBeGreaterThan(frameBox.x)
    await page.mouse.move(targetX, y, { steps: 12 })
    await expect.poll(async () => Math.round((await sidebar.boundingBox())!.width)).toBe(startWidth + 160)
    await page.mouse.up()

    await expect(page.getByTestId('pane-resize-shield')).toHaveCount(0)
    await expect(handle).not.toHaveAttribute('data-dragging', 'true')
    const writes = await page.evaluate(() => (window as typeof window & { __widthWrites?: string[] }).__widthWrites)
    expect(writes).toEqual([String(startWidth + 160)])
    const handleAfter = (await handle.boundingBox())!
    expect(Math.round(handleAfter.x + handleAfter.width / 2)).toBe(startWidth + 160)

    // Clamped as before: past the maximum, the sidebar stops at 480px.
    await page.mouse.move(handleAfter.x + handleAfter.width / 2, y)
    await page.mouse.down()
    await page.mouse.move(1300, y, { steps: 8 })
    await page.mouse.up()
    await expect.poll(async () => Math.round((await sidebar.boundingBox())!.width)).toBe(480)
    expect(await page.evaluate((key) => localStorage.getItem(key), WIDTH_KEY)).toBe('480')

    // The width survives a reload.
    await page.reload()
    await expect(page.getByTestId('document-tree')).toBeVisible()
    await expect.poll(async () => Math.round((await sidebar.boundingBox())!.width)).toBe(480)
  })
})
