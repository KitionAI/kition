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

  test('the footer row: one size for every icon button, the workspace group at the start and Settings at the end', async ({ page }) => {
    await openLongWorkspace(page)
    const nav = page.getByTestId('workspace-sidebar-nav')
    await expect(page.getByTestId('workspace-settings-nav-button')).toBeVisible()
    const buttons = nav.locator('button.document-agent-settings')
    const names = await buttons.evaluateAll((elements) => elements.map((element) => element.getAttribute('aria-label')))
    expect(names.at(-1)).toBe('Settings')
    expect(names).not.toContain('Community')
    const boxes = await buttons.evaluateAll((elements) => elements.map((element) => {
      const box = element.getBoundingClientRect()
      return { x: box.x, y: box.y, width: box.width, height: box.height }
    }))
    for (const box of boxes) {
      expect(box.width).toBeGreaterThan(20)
      expect(box.width).toBe(boxes[0].width)
      expect(box.height).toBe(boxes[0].height)
      expect(box.width).toBe(box.height)
      expect(box.y).toBe(boxes[0].y)
    }
    // Settings sits at the row's end; the start group's buttons sit side by side.
    const row = (await nav.boundingBox())!
    const settings = boxes.at(-1)!
    expect(row.x + row.width - (settings.x + settings.width)).toBeLessThanOrEqual(12)
    for (let index = 1; index < boxes.length - 1; index += 1) {
      expect(boxes[index].x - (boxes[index - 1].x + boxes[index - 1].width)).toBe(4)
    }
    // Every icon is drawn the same size and in the same muted colour.
    const icons = await buttons.evaluateAll((elements) => elements.map((element) => {
      const svg = element.querySelector('svg')!.getBoundingClientRect()
      return `${svg.width}x${svg.height} ${getComputedStyle(element).color}`
    }))
    expect(new Set(icons).size).toBe(1)
  })

  test('GitHub, Discord, Reddit and Sponsor sit at the top left: in the sidebar header while it is open, in the top bar while it is collapsed', async ({ page }) => {
    await openLongWorkspace(page)
    await page.locator('.document-tree-row', { hasText: 'note-01' }).click()
    const titles = ['Star Kition on GitHub', 'Join the Discord', 'Kition on Reddit', 'Sponsor Kition']
    const inSidebar = page.getByTestId('community-links-sidebar').locator('button')
    await expect(inSidebar).toHaveCount(4)
    expect(await inSidebar.evaluateAll((elements) => elements.map((element) => element.getAttribute('title')))).toEqual(titles)
    await expect(page.getByTestId('community-links-topbar')).toBeHidden()
    const collapse = (await page.getByRole('button', { name: 'Collapse sidebar' }).boundingBox())!
    const sidebarMarks = await inSidebar.evaluateAll((elements) => elements.map((element) => element.getBoundingClientRect().toJSON() as DOMRect))
    for (const mark of sidebarMarks) {
      expect(mark.width).toBe(mark.height)
      expect(mark.x + mark.width).toBeLessThanOrEqual(collapse.x)
      expect(Math.abs(mark.y + mark.height / 2 - (collapse.y + collapse.height / 2))).toBeLessThanOrEqual(1)
    }
    expect(await page.locator('[data-testid="community-github-stars"]').count()).toBe(0)

    await page.getByRole('button', { name: 'Collapse sidebar' }).click()
    await expect(page.locator('html')).toHaveAttribute('data-sidebar-collapsed', 'true')
    const inTopbar = page.getByTestId('community-links-topbar').locator('button')
    await expect(inTopbar.first()).toBeVisible()
    expect(await inTopbar.evaluateAll((elements) => elements.map((element) => element.getAttribute('title')))).toEqual(titles)
    const expand = (await page.getByTestId('workspace-sidebar-expand').boundingBox())!
    const topbar = (await page.locator('.app-topbar').boundingBox())!
    const topbarMarks = await inTopbar.evaluateAll((elements) => elements.map((element) => element.getBoundingClientRect().toJSON() as DOMRect))
    for (const mark of topbarMarks) {
      expect(mark.x + mark.width).toBeLessThanOrEqual(expand.x)
      expect(mark.y).toBeGreaterThanOrEqual(topbar.y)
      expect(mark.y + mark.height).toBeLessThanOrEqual(topbar.y + topbar.height)
    }
    expect(topbarMarks[0].x - topbar.x).toBeLessThanOrEqual(16)
  })
})
