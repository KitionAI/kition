import { expect, test, type Page } from '@playwright/test'

import { mockLocalWorkspaceApi } from './helpers/mockApi'

async function openWorkspace(page: Page) {
  await mockLocalWorkspaceApi(page)
  await page.addInitScript(() => {
    // The note's frame shares this page's storage: seed once, from the window itself.
    if (window !== window.top || sessionStorage.getItem('tree-keyboard-seeded')) return
    sessionStorage.setItem('tree-keyboard-seeded', '1')
    const note = (title: string) => ({ updated_at: '2026-12-01T00:00:00Z', content: `# ${title}\n` })
    localStorage.setItem('kition.workspace.documents.v1', JSON.stringify({
      'Plans/inner.md': note('Inner'),
      'alpha.md': note('Alpha'),
      'zulu.md': note('Zulu'),
    }))
    localStorage.setItem('kition.workspace.folders.v1', JSON.stringify(['Plans']))
  })
  await page.goto('/documents')
  await expect(page.getByTestId('document-tree')).toBeVisible()
}

const row = (page: Page, name: string) => page.locator('.document-tree-row', { hasText: name })

test('Enter and Space on a file tree row open the file, and open and close the folder', async ({ page }) => {
  await openWorkspace(page)
  const activeTab = page.locator('.document-tab-list .document-tab.is-active')

  await row(page, 'alpha').focus()
  await page.keyboard.press('Enter')
  await expect(activeTab).toHaveAttribute('data-tab-title', 'alpha')
  await row(page, 'zulu').focus()
  await page.keyboard.press('Space')
  await expect(activeTab).toHaveAttribute('data-tab-title', 'zulu')

  await expect(row(page, 'inner')).toHaveCount(0)
  await row(page, 'Plans').focus()
  await page.keyboard.press('Enter')
  await expect(row(page, 'inner')).toHaveCount(1)
  await page.keyboard.press('Space')
  await expect(row(page, 'inner')).toHaveCount(0)
})

test('a file tree row menu takes the keyboard and gives it back to the row', async ({ page }) => {
  await openWorkspace(page)
  const zulu = row(page, 'zulu')
  const menu = page.locator('.document-tree-menu')
  const items = menu.getByRole('button')

  // Shift+F10 on the row: the first item has the keyboard, which Tab and the arrows keep in the menu.
  await zulu.focus()
  await page.keyboard.press('Shift+F10')
  await expect(items.first()).toBeFocused()
  await page.keyboard.press('ArrowDown')
  await expect(items.nth(1)).toBeFocused()
  await page.keyboard.press('Tab')
  await expect(items.nth(2)).toBeFocused()
  await page.keyboard.press('ArrowUp')
  await page.keyboard.press('Shift+Tab')
  await expect(items.first()).toBeFocused()
  await page.keyboard.press('Shift+Tab')
  await expect(items.last()).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(menu).toHaveCount(0)
  await expect(zulu).toBeFocused()

  // The same from the row's More actions button; Rename, left with Escape, keeps the name.
  await zulu.getByRole('button', { name: 'More actions' }).focus()
  await page.keyboard.press('Enter')
  await expect(items.first()).toBeFocused()
  await menu.getByRole('button', { name: 'Rename' }).focus()
  await page.keyboard.press('Enter')
  const input = page.locator('.document-tree-rename-input')
  await expect(input).toBeFocused()
  await input.fill('yankee')
  await page.keyboard.press('Escape')
  await expect(input).toHaveCount(0)
  await expect(zulu).toBeFocused()

  // Move to…: its own menu takes the keyboard.
  await page.keyboard.press('Shift+F10')
  await menu.getByRole('button', { name: 'Move to...' }).focus()
  await page.keyboard.press('Enter')
  await expect(page.locator('.document-tree-move-menu').getByRole('button').first()).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(menu).toHaveCount(0)
  await expect(zulu).toBeFocused()

  // Change icon: the icons take the keyboard, Escape and a choice give it back.
  const icons = page.locator('.document-emoji-popover').getByRole('button')
  for (const key of ['Escape', 'Enter']) {
    await page.keyboard.press('Shift+F10')
    await menu.getByRole('button', { name: 'Change icon' }).focus()
    await page.keyboard.press('Enter')
    await expect(icons.first()).toBeFocused()
    await page.keyboard.press(key)
    await expect(icons).toHaveCount(0)
    await expect(zulu).toBeFocused()
  }
})
