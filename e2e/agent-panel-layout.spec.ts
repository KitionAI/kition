import { expect, test, type Locator, type Page } from '@playwright/test'
import { openAgentPane } from './helpers/markdownDocument'
import { mockLocalWorkspaceApi } from './helpers/mockApi'

const AGENT_UI_TIMEOUT_MS = 15_000

/**
 * Whether a press at the middle of `locator` reaches it: it is inside the window and nothing is drawn over it. A
 * disabled button takes no presses (`pointer-events: none`), so it is measured as if it took them.
 */
async function reachable(locator: Locator) {
  return locator.evaluate((element) => {
    const target = element as HTMLElement
    const before = target.style.pointerEvents
    target.style.pointerEvents = 'auto'
    const box = target.getBoundingClientRect()
    const x = box.left + box.width / 2
    const y = box.top + box.height / 2
    const inWindow = box.width > 0 && x >= 0 && y >= 0 && x <= window.innerWidth && y <= window.innerHeight
    const hit = inWindow ? document.elementFromPoint(x, y) : null
    target.style.pointerEvents = before
    return hit !== null && target.contains(hit)
  })
}

async function openChat(page: Page, width: number) {
  await mockLocalWorkspaceApi(page)
  await page.setViewportSize({ width, height: 760 })
  await page.goto('/documents')
  await openAgentPane(page)
  const panel = page.locator('.agent-chat-panel').last()
  await expect(panel.locator('textarea').last()).toBeVisible({ timeout: AGENT_UI_TIMEOUT_MS })
  return panel
}

/**
 * In a window `width` wide: the window does not scroll sideways, the pane fits (a column at least 340px wide, or a
 * drawer from the right edge), Send and + take presses, and the + menu opens inside the window.
 */
async function checkFits(page: Page, width: number, drawer: boolean) {
  const panel = await openChat(page, width)

  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)

  const pane = page.locator('.document-right-pane')
  const box = (await pane.boundingBox())!
  expect(box).not.toBeNull()
  expect(box.x).toBeGreaterThanOrEqual(0)
  expect(Math.round(box.x + box.width)).toBeLessThanOrEqual(width)
  if (drawer) {
    // A drawer from the right edge: as wide as the pane is set (408px), at most the window.
    expect(Math.abs(box.x + box.width - width)).toBeLessThanOrEqual(1)
    expect(Math.abs(box.width - Math.min(408, width))).toBeLessThanOrEqual(1)
    expect(await pane.evaluate((element) => getComputedStyle(element).position)).toBe('absolute')
  } else {
    expect(box.width).toBeGreaterThanOrEqual(340)
  }

  const send = panel.locator('.agent-ai-send')
  const add = panel.locator('.agent-context-add__trigger')
  await expect(send).toBeVisible()
  await expect(add).toBeVisible()
  expect(await reachable(send), 'Send is covered or outside the window').toBe(true)
  expect(await reachable(add), '+ is covered or outside the window').toBe(true)

  // The + menu opens inside the window, and its rows take presses.
  await add.click()
  const menu = page.getByTestId('agent-context-add-menu')
  await expect(menu).toBeVisible()
  const menuBox = (await menu.boundingBox())!
  expect(menuBox.x).toBeGreaterThanOrEqual(0)
  expect(menuBox.y).toBeGreaterThanOrEqual(0)
  expect(Math.round(menuBox.x + menuBox.width)).toBeLessThanOrEqual(width)
  expect(Math.round(menuBox.y + menuBox.height)).toBeLessThanOrEqual(760)
  expect(await reachable(menu.getByRole('menuitem').last())).toBe(true)
  await page.keyboard.press('Escape')
  await expect(menu).toHaveCount(0)
  await expect(add).toBeFocused()
}

// The window sizes docs/product-ui-style.md ("Responsive And Small Windows") names: the desktop layout, the right drawer
// over the content (768–1023px), and 768px, the narrowest width at which Send must stay reachable without scrolling
// sideways (below 480px editing is out of scope). The chat column's own 340px minimum is checked at 1280px.
test.describe('AI Chat in a wide window, a narrow one and the narrowest supported one', () => {
  test('1280px: the window does not scroll sideways, the pane is a column that fits, and Send and + take presses', async ({ page }) => {
    await checkFits(page, 1280, false)
  })

  test('1000px: the window does not scroll sideways, the pane is a drawer that fits, and Send and + take presses', async ({ page }) => {
    await checkFits(page, 1000, true)
  })

  test('768px: the window does not scroll sideways, the pane is a drawer that fits, and Send and + take presses', async ({ page }) => {
    await checkFits(page, 768, true)
  })
})

test('a chat tab\'s close button shows when the keyboard reaches it on a chat that is not open', async ({ page }) => {
  await openChat(page, 1280)
  await page.locator('.workspace-agent-topbar-actions').getByRole('button', { name: 'New chat' }).click()
  await expect(page.locator('.workspace-agent-tab')).toHaveCount(2)

  // From the open chat's tab the keyboard goes to the other chat's close button: past the open chat's own close
  // when the other chat comes after it, else straight back to it.
  const openFirst = await page.locator('.workspace-agent-tab').first().evaluate((element) => element.classList.contains('is-active'))
  await page.locator('.workspace-agent-tab.is-active [role="tab"]').focus()
  if (openFirst) {
    await page.keyboard.press('Tab')
    await page.keyboard.press('Tab')
  } else {
    await page.keyboard.press('Shift+Tab')
  }
  const close = page.locator('.workspace-agent-tab:not(.is-active) .workspace-agent-tab-close')
  await expect(close).toBeFocused()
  await expect.poll(() => close.evaluate((element) => getComputedStyle(element).opacity)).toBe('1')
})
