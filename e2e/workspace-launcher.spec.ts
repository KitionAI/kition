import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'

import { expect, test, type Page } from '@playwright/test'

import { installDesktopHost } from './helpers/desktopHost'
import { dismissFirstRunActivation } from './helpers/onboarding'

/**
 * The first launch: with no workspace, the launcher offers Open folder…, New workspace… and Try
 * the sample workspace, the app language, and no recent list until there is one.
 */

const WELCOME = path.join('Getting Started', 'Welcome to Kition.md')
const RELEASE_PLAN = path.join('Getting Started', 'Examples', 'Release plan.md')

async function exists(target: string) {
  return fs.access(target).then(() => true, () => false)
}

/** Every file under `folder`, with its bytes, so two looks at it can be compared. */
async function snapshot(folder: string): Promise<Record<string, string>> {
  const files: Record<string, string> = {}
  async function walk(current: string) {
    for (const entry of await fs.readdir(current, { withFileTypes: true })) {
      const absolute = path.join(current, entry.name)
      if (entry.isDirectory()) await walk(absolute)
      else files[path.relative(folder, absolute)] = (await fs.readFile(absolute)).toString('base64')
    }
  }
  await walk(folder)
  return files
}

/** The first-run decision for the open workspace is made (seeded, or found not empty) once its marker is set. */
async function waitForFirstRunDecision(page: Page) {
  await expect.poll(() => page.evaluate(() => Object.keys(localStorage).some(
    (key) => key.startsWith('kition.workspace.') && key.endsWith('.seeded') && localStorage.getItem(key) === '1',
  )), { timeout: 30_000 }).toBe(true)
}

test('a first launch offers three ways in, no recent list, and switches the language at once', async ({ page, baseURL }) => {
  const host = await installDesktopHost(page, { launcher: { recent: false } })
  try {
    await page.goto(baseURL!, { waitUntil: 'domcontentloaded' })
    const launcher = page.getByTestId('workspace-launcher')
    await expect(launcher).toBeVisible()
    await expect(page.getByTestId('workspace-launcher-open')).toContainText('Open folder…')
    await expect(page.getByTestId('workspace-launcher-new')).toContainText('New workspace…')
    await expect(page.getByTestId('workspace-launcher-sample')).toContainText('Try the sample workspace')
    await expect(page.getByTestId('workspace-launcher-note')).toHaveText('No sign-in or AI setup needed to start editing.')
    await expect(page.getByTestId('workspace-launcher-recent')).toHaveCount(0)

    const language = page.getByTestId('workspace-launcher-language')
    await expect(language).toHaveValue('en-US')
    await language.selectOption('zh-CN')
    await expect(page.getByTestId('workspace-launcher-sample')).toContainText('试用示例工作区')
    await expect(page.getByTestId('workspace-launcher-note')).toHaveText('无需登录或设置 AI，即可开始编辑。')
    // The choice is Settings › General › Language: it is saved, and the next launch keeps it.
    await expect.poll(() => host.secureValues.get('kition.desktop.settings.v1') || '').toContain('"language":"zh-CN"')
    await page.reload({ waitUntil: 'domcontentloaded' })
    await expect(page.getByTestId('workspace-launcher-new')).toContainText('新建工作区…')
    await expect(page.getByTestId('workspace-launcher-language')).toHaveValue('zh-CN')
  } finally {
    await host.dispose()
  }
})

test('the launcher lists recent workspaces when there are some', async ({ page, baseURL }) => {
  const host = await installDesktopHost(page, { launcher: { recent: true } })
  try {
    await page.goto(baseURL!, { waitUntil: 'domcontentloaded' })
    const recent = page.getByTestId('workspace-launcher-recent')
    await expect(recent).toBeVisible()
    await expect(recent.getByRole('button', { name: path.basename(host.root) })).toBeVisible()
  } finally {
    await host.dispose()
  }
})

test('New workspace… creates the folder and opens it, and never writes into a folder that has files', async ({ page, baseURL }) => {
  test.setTimeout(60_000)
  const host = await installDesktopHost(page, { launcher: { recent: false } })
  try {
    const taken = path.join(host.home, 'Plans')
    await fs.mkdir(taken)
    await fs.writeFile(path.join(taken, 'mine.md'), 'my notes')
    host.directoryPath = host.home
    await page.goto(baseURL!, { waitUntil: 'domcontentloaded' })
    await page.getByTestId('workspace-launcher-new').click()

    const dialog = page.getByTestId('workspace-create-dialog')
    await expect(dialog.getByTestId('workspace-create-name')).toHaveValue('My workspace')
    await dialog.getByTestId('workspace-create-submit').click()
    await expect(dialog.getByTestId('workspace-create-error')).toHaveText('Choose a location for the workspace first.')
    await dialog.getByTestId('workspace-create-choose').click()
    await expect(dialog.getByTestId('workspace-create-location')).toHaveText(host.home)

    await dialog.getByTestId('workspace-create-name').fill('a/b')
    await dialog.getByTestId('workspace-create-submit').click()
    await expect(dialog.getByTestId('workspace-create-error')).toContainText("This name can't be a folder name")

    await dialog.getByTestId('workspace-create-name').fill('Plans')
    await dialog.getByTestId('workspace-create-submit').click()
    await expect(dialog.getByTestId('workspace-create-error')).toHaveText('“Plans” is already there and isn\'t an empty folder. Choose another name or location.')
    expect(await fs.readdir(taken)).toEqual(['mine.md'])
    expect(await fs.readFile(path.join(taken, 'mine.md'), 'utf8')).toBe('my notes')
    await expect(page.getByTestId('workspace-launcher')).toBeVisible()

    await dialog.getByTestId('workspace-create-name').fill('Notes')
    await expect(dialog.getByTestId('workspace-create-preview')).toHaveText(`The folder will be ${path.join(host.home, 'Notes')}`)
    await dismissFirstRunActivation(page)
    await dialog.getByTestId('workspace-create-submit').click()
    await expect(page.getByTestId('workspace-launcher')).toHaveCount(0)
    await expect(page.getByTestId('document-tree')).toBeVisible()
    // A new, empty workspace gets its first-run files as any other.
    await expect.poll(() => exists(path.join(host.home, 'Notes', WELCOME)), { timeout: 30_000 }).toBe(true)
  } finally {
    await host.dispose()
  }
})

test('Try the sample workspace makes Kition Samples once, and a second time keeps every file as it is', async ({ browser, baseURL }) => {
  test.setTimeout(90_000)
  const home = await fs.mkdtemp(path.join(os.tmpdir(), 'kition-launcher-home-'))
  const samples = path.join(home, 'Kition Samples')
  try {
    const firstPage = await browser.newPage()
    const first = await installDesktopHost(firstPage, { launcher: { recent: false }, home })
    try {
      await firstPage.goto(baseURL!, { waitUntil: 'domcontentloaded' })
      await dismissFirstRunActivation(firstPage)
      await firstPage.getByTestId('workspace-launcher-sample').click()
      await expect(firstPage.getByTestId('workspace-launcher')).toHaveCount(0)
      await expect.poll(() => exists(path.join(samples, RELEASE_PLAN)), { timeout: 30_000 }).toBe(true)
      await waitForFirstRunDecision(firstPage)
      await expect(firstPage.getByTestId('document-tree').getByText(/^Release plan/)).toBeVisible({ timeout: 30_000 })
    } finally {
      await first.dispose()
    }

    // The person edits a sample file and adds one of their own.
    await fs.writeFile(path.join(samples, RELEASE_PLAN), '# My release plan\n')
    await fs.writeFile(path.join(samples, 'My notes.md'), 'mine\n')
    const before = await snapshot(samples)

    // A second launch, with nothing remembered in the renderer, opens the same folder and writes nothing.
    const secondPage = await browser.newPage()
    const second = await installDesktopHost(secondPage, { launcher: { recent: false }, home })
    try {
      await secondPage.goto(baseURL!, { waitUntil: 'domcontentloaded' })
      await secondPage.getByTestId('workspace-launcher-sample').click()
      await expect(secondPage.getByTestId('workspace-launcher')).toHaveCount(0)
      await expect(secondPage.getByTestId('document-tree').getByText(/^My notes/)).toBeVisible({ timeout: 30_000 })
      await waitForFirstRunDecision(secondPage)
      expect(await snapshot(samples)).toEqual(before)
      expect(await fs.readFile(path.join(samples, RELEASE_PLAN), 'utf8')).toBe('# My release plan\n')
      const opened = second.calls.filter((call) => call.command === 'set_active_vault').map((call) => call.args.request?.path)
      expect(opened).toEqual([samples])
    } finally {
      await second.dispose()
    }
  } finally {
    await fs.rm(home, { recursive: true, force: true })
  }
})

test('the keyboard alone makes a new workspace in an 800px window', async ({ page, baseURL }) => {
  test.setTimeout(60_000)
  await page.setViewportSize({ width: 800, height: 600 })
  const host = await installDesktopHost(page, { launcher: { recent: false } })
  try {
    host.directoryPath = host.home
    await page.goto(baseURL!, { waitUntil: 'domcontentloaded' })
    await expect(page.getByTestId('workspace-launcher')).toBeVisible()

    // Nothing is cut off or scrolls sideways at 800px.
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(800)
    for (const testId of ['workspace-launcher-language', 'workspace-launcher-open', 'workspace-launcher-new', 'workspace-launcher-sample', 'workspace-launcher-note']) {
      const box = await page.getByTestId(testId).boundingBox()
      expect(box, testId).not.toBeNull()
      expect(box!.x, testId).toBeGreaterThanOrEqual(0)
      expect(box!.x + box!.width, testId).toBeLessThanOrEqual(800)
      expect(box!.y + box!.height, testId).toBeLessThanOrEqual(600)
    }

    // Tab reaches every action, in order: the language, Open folder…, New workspace…, the samples.
    const order: string[] = []
    for (let presses = 0; presses < 4; presses += 1) {
      await page.keyboard.press('Tab')
      order.push(await page.evaluate(() => document.activeElement?.closest('[data-testid]')?.getAttribute('data-testid') || ''))
    }
    expect(order).toEqual(['workspace-launcher-language', 'workspace-launcher-open', 'workspace-launcher-new', 'workspace-launcher-sample'])

    await page.keyboard.press('Shift+Tab')
    await expect(page.getByTestId('workspace-launcher-new')).toBeFocused()
    await page.keyboard.press('Enter')
    const name = page.getByTestId('workspace-create-name')
    await expect(name).toBeFocused()
    await page.keyboard.type('Keyboard notes')
    await page.keyboard.press('Tab')
    await expect(page.getByTestId('workspace-create-choose')).toBeFocused()
    await page.keyboard.press('Enter')
    await expect(page.getByTestId('workspace-create-location')).toHaveText(host.home)
    await page.keyboard.press('Shift+Tab')
    await expect(name).toBeFocused()
    await dismissFirstRunActivation(page)
    await page.keyboard.press('Enter')

    await expect(page.getByTestId('workspace-launcher')).toHaveCount(0)
    await expect.poll(() => exists(path.join(host.home, 'Keyboard notes', WELCOME)), { timeout: 30_000 }).toBe(true)
  } finally {
    await host.dispose()
  }
})
