import { expect, test, type Page } from '@playwright/test'

import { mockLocalWorkspaceApi } from './helpers/mockApi'

async function mockDesktopBridge(page: Page) {
  await page.addInitScript(() => {
    const stateWindow = window as typeof window & Record<string, unknown>
    const secureStore = new Map<string, string>()

    stateWindow.kitionDesktop = {
      shell: 'tauri',
      DesktopInfo: async () => ({
        is_desktop: true,
        platform: 'darwin',
        backend_base_url: 'http://127.0.0.1:18101/api',
        data_dir: '/tmp/kition/data',
        cache_dir: '/tmp/kition/cache',
        logs_dir: '/tmp/kition/logs',
        uploads_dir: '/tmp/kition/uploads',
        exports_dir: '/tmp/kition/exports',
        supports_secure_storage: true,
      }),
      BootstrapInitialize: async () => ({
        installation_id: 'desktop-test-installation',
        status: {
          official_build: false,
          build_channel: 'community',
          available: false,
          state: 'ready',
          installation_id: 'desktop-test-installation',
          diagnostics: {
            code: '',
            title: '',
            message: '',
            detail: '',
            support_id: '',
            retryable: false,
            next_action: '',
          },
        },
      }),
      StoreSecureValue: async (key: string, value: string) => {
        const writer = stateWindow.__desktopWriteSecureValue as undefined | ((storageKey: string, storageValue: string) => Promise<void> | void)
        if (writer) {
          await writer(key, value)
          return
        }
        secureStore.set(key, value)
      },
      ReadSecureValue: async (key: string) => {
        const reader = stateWindow.__desktopReadSecureValue as undefined | ((storageKey: string) => Promise<string> | string)
        if (reader) {
          return await reader(key)
        }
        return secureStore.get(key) || ''
      },
      OpenRuntimePath: async (kind: string) => {
        const recorder = stateWindow.__desktopOpenRuntimePath as undefined | ((path: string) => Promise<void> | void)
          || stateWindow.__recordRuntimePath as undefined | ((path: string) => Promise<void> | void)
        if (recorder) {
          await recorder(kind)
        }
      },
    }
  })
}

async function selectOpenAIProvider(page: Page) {
  await page.getByRole('button', { name: /OpenAI/ }).click()
  await expect(page.getByLabel('API key')).toBeVisible()
}

test.beforeEach(async ({ page }) => {
  await mockLocalWorkspaceApi(page, {
    discoverModelsByProvider: {
      openai: ['gpt-5.4', 'gpt-5.4-mini'],
    },
  })
})

test('desktop settings manage providers and synced models', async ({ page }) => {
  await mockDesktopBridge(page)

  await page.goto('/settings?section=models')

  await expect(page.getByRole('dialog', { name: 'Settings' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Models & providers' })).toBeVisible()
  await expect(page.getByText('Default model', { exact: true })).toHaveCount(0)

  await selectOpenAIProvider(page)
  await page.getByLabel('API key').fill('desktop-test-key')

  await page.locator('[data-setting-key="providers.apiKey"]').getByRole('button', { name: 'Save', exact: true }).click()

  await page.getByRole('button', { name: 'Sync now', exact: true }).click()
  await expect(page.locator('.settings-provider-metadata')).toContainText('2')
})

test('removed writing editor route returns to the workspace', async ({ page }) => {
  const secureStore = new Map<string, string>()
  await page.exposeFunction('__desktopWriteSecureValue', async (key: string, value: string) => {
    secureStore.set(key, value)
  })
  await page.exposeFunction('__desktopReadSecureValue', async (key: string) => secureStore.get(key) || '')
  await mockDesktopBridge(page)

  await page.goto('/settings?section=models')
  await selectOpenAIProvider(page)
  await page.getByLabel('API key').fill('desktop-test-key')
  await page.getByRole('button', { name: 'Sync now', exact: true }).click()
  await expect(page.locator('.settings-provider-metadata')).toContainText('2')

  await page.goto('/writing/wechat_article')
  await expect(page).toHaveURL(/\/documents$/)
  await expect(page.getByTestId('document-tree')).toBeVisible()
})

test('removed image page route returns to the workspace', async ({ page }) => {
  const secureStore = new Map<string, string>()
  await page.exposeFunction('__desktopWriteSecureValue', async (key: string, value: string) => {
    secureStore.set(key, value)
  })
  await page.exposeFunction('__desktopReadSecureValue', async (key: string) => secureStore.get(key) || '')
  await mockDesktopBridge(page)

  await page.goto('/image')
  await expect(page).toHaveURL(/\/documents$/)
  await expect(page.getByTestId('document-tree')).toBeVisible()
})

test('desktop settings expose runtime directory actions', async ({ page }) => {
  const openedRuntimePaths: string[] = []
  await page.exposeFunction('__desktopOpenRuntimePath', async (kind: string) => {
    openedRuntimePaths.push(kind)
  })
  await mockDesktopBridge(page)

  await page.goto('/settings?section=files')

  await expect(page.getByRole('button', { name: 'Data' })).toBeVisible()
  const dataRuntimeCard = page.locator('.settings-row').filter({ hasText: 'Local data directory' })
  await expect(dataRuntimeCard).toBeVisible()
  await dataRuntimeCard.getByRole('button', { name: 'Open' }).click()

  await expect.poll(() => openedRuntimePaths.slice()).toEqual(['data'])
})

test('desktop settings persist general preferences after save and reload', async ({ page }) => {
  const secureStore = new Map<string, string>()
  await page.exposeFunction('__desktopWriteSecureValue', async (key: string, value: string) => {
    secureStore.set(key, value)
  })
  await page.exposeFunction('__desktopReadSecureValue', async (key: string) => secureStore.get(key) || '')
  await mockDesktopBridge(page)

  await page.goto('/settings?section=general')

  const restoreWorkspaceSwitch = page
    .locator('.settings-row')
    .filter({ hasText: 'Restore workspace on launch' })
    .getByRole('switch')

  await expect(restoreWorkspaceSwitch).toHaveAttribute('aria-checked', 'true')
  await restoreWorkspaceSwitch.click()
  await expect(restoreWorkspaceSwitch).toHaveAttribute('aria-checked', 'false')

  // The switch saves at once: there is no Save button.
  await expect(page.getByTestId('settings-saved')).toBeVisible()
  await expect.poll(() => secureStore.get('kition.desktop.settings.v1') || '').toContain('"restoreWorkspaceOnLaunch":false')

  await page.reload()

  const reloadedRestoreWorkspaceSwitch = page
    .locator('.settings-row')
    .filter({ hasText: 'Restore workspace on launch' })
    .getByRole('switch')

  await expect(reloadedRestoreWorkspaceSwitch).toHaveAttribute('aria-checked', 'false')
})

test('desktop settings expose and persist the Simplified Chinese locale', async ({ page }) => {
  const secureStore = new Map<string, string>()
  await page.exposeFunction('__desktopWriteSecureValue', async (key: string, value: string) => {
    secureStore.set(key, value)
  })
  await page.exposeFunction('__desktopReadSecureValue', async (key: string) => secureStore.get(key) || '')
  await mockDesktopBridge(page)

  await page.goto('/settings?section=general')

  const languageSelect = page.locator('select[aria-label="Language"]')
  await expect(languageSelect.locator('option[value="zh-CN"]')).toHaveCount(1)
  await languageSelect.selectOption('zh-CN')
  await expect(page.locator('html')).toHaveAttribute('lang', 'zh-CN')

  await expect(page.getByTestId('settings-saved')).toBeVisible()
  await expect.poll(() => secureStore.get('kition.desktop.settings.v1') || '').toContain('"language":"zh-CN"')

  await page.reload()
  await expect(page.locator('html')).toHaveAttribute('lang', 'zh-CN')
})

test('desktop settings persist a dark theme after reload', async ({ page }) => {
  const secureStore = new Map<string, string>([
    ['kition.desktop.settings.v1', JSON.stringify({ general: { theme: 'light' } })],
  ])
  await page.exposeFunction('__desktopWriteSecureValue', async (key: string, value: string) => {
    secureStore.set(key, value)
  })
  await page.exposeFunction('__desktopReadSecureValue', async (key: string) => secureStore.get(key) || '')
  await mockDesktopBridge(page)

  await page.goto('/settings?section=display')
  await page.getByRole('button', { name: 'Dark', exact: true }).click()

  // The Appearance page saves each change at once: it has no Save button.
  await expect(page.getByRole('button', { name: 'Save', exact: true })).toHaveCount(0)
  await expect(page.getByTestId('settings-saved')).toBeVisible()
  await expect.poll(() => secureStore.get('kition.desktop.settings.v1') || '').toContain('"theme":"dark"')

  await page.reload()
  await expect(page.locator('html')).toHaveClass(/dark/)
  await expect(page.locator('html')).toHaveAttribute('data-desktop-theme-mode', 'dark')
})

test('desktop settings apply dark theme across the document workspace', async ({ page }) => {
  const secureStore = new Map<string, string>([
    ['kition.desktop.settings.v1', JSON.stringify({ general: { theme: 'light' } })],
  ])
  await page.exposeFunction('__desktopWriteSecureValue', async (key: string, value: string) => {
    secureStore.set(key, value)
  })
  await page.exposeFunction('__desktopReadSecureValue', async (key: string) => secureStore.get(key) || '')
  await mockDesktopBridge(page)

  await page.goto('/settings?section=display')
  await page.getByRole('button', { name: 'Dark', exact: true }).click()
  await expect(page.getByTestId('settings-saved')).toBeVisible()

  await expect(page.locator('html')).toHaveClass(/dark/)
  await expect(page.locator('html')).toHaveAttribute('data-desktop-theme', 'dark')
  await expect(page.locator('html')).toHaveAttribute('data-desktop-theme-mode', 'dark')

  await page.getByRole('button', { name: 'Back', exact: true }).click()
  await expect(page).toHaveURL(/\/documents$/)
  await expect(page.locator('html')).toHaveClass(/dark/)
  await expect(page.getByTestId('document-editor')).toBeVisible()
})

test('the page header with Back stays above scrolling display controls', async ({ page }) => {
  const secureStore = new Map<string, string>()
  await page.exposeFunction('__desktopWriteSecureValue', async (key: string, value: string) => {
    secureStore.set(key, value)
  })
  await page.exposeFunction('__desktopReadSecureValue', async (key: string) => secureStore.get(key) || '')
  await mockDesktopBridge(page)

  await page.goto('/settings?section=display')
  await page.getByRole('button', { name: 'Dark', exact: true }).click()

  const content = page.locator('.settings-page-content')
  const back = page.getByRole('button', { name: 'Back', exact: true })
  const lastRow = page.locator('.settings-row').filter({ hasText: 'Agent timeline line height' })

  await expect(back).toBeVisible()
  await lastRow.scrollIntoViewIfNeeded()
  await content.evaluate((element) => {
    element.scrollTop = element.scrollHeight
  })
  expect(await content.evaluate((element) => element.scrollTop)).toBeGreaterThan(0)

  const probe = await back.evaluate((element) => {
    const rect = element.getBoundingClientRect()
    const header = element.closest('.settings-page-topbar')
    const styles = header ? getComputedStyle(header) : null
    const topElement = document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2)
    return {
      top: rect.top,
      backgroundColor: styles?.backgroundColor,
      pointerEvents: styles?.pointerEvents,
      topmost: Boolean(topElement && element.contains(topElement)),
    }
  })

  expect(probe.top).toBeGreaterThanOrEqual(0)
  expect(probe.backgroundColor).not.toBe('rgba(0, 0, 0, 0)')
  expect(probe.pointerEvents).not.toBe('none')
  expect(probe.topmost).toBe(true)
})

test('desktop settings keep a light theme chosen in Display after syncing provider models', async ({ page }) => {
  const secureStore = new Map<string, string>([
    ['kition.desktop.settings.v1', JSON.stringify({ general: { theme: 'dark' } })],
  ])
  await page.exposeFunction('__desktopWriteSecureValue', async (key: string, value: string) => {
    secureStore.set(key, value)
  })
  await page.exposeFunction('__desktopReadSecureValue', async (key: string) => secureStore.get(key) || '')
  await mockDesktopBridge(page)

  await page.goto('/settings?section=display')
  await expect(page.locator('html')).toHaveClass(/dark/)
  await page.getByRole('button', { name: 'Light' }).click()

  await expect(page.locator('html')).not.toHaveClass(/dark/)
  await expect(page.locator('html')).toHaveAttribute('data-desktop-theme', 'light')
  await expect(page.locator('html')).toHaveAttribute('data-desktop-theme-mode', 'light')

  await page.getByRole('button', { name: 'Models & providers' }).click()
  await expect(page.locator('html')).not.toHaveClass(/dark/)
  await expect(page.locator('html')).toHaveAttribute('data-desktop-theme', 'light')
  await expect(page.locator('html')).toHaveAttribute('data-desktop-theme-mode', 'light')
  await expect(page).toHaveURL(/section=models/)
  await selectOpenAIProvider(page)
  await page.getByLabel('API key').fill('desktop-test-key')
  await page.getByRole('button', { name: 'Sync now', exact: true }).click()

  // The Display pane saved Light at once; the provider sync saves it again, not the old Dark.
  await expect(page.locator('.settings-provider-metadata')).toContainText('2')
  await expect.poll(() => secureStore.get('kition.desktop.settings.v1') || '').toContain('"theme":"light"')
  await expect(page.locator('html')).not.toHaveClass(/dark/)
  await expect(page.locator('html')).toHaveAttribute('data-desktop-theme', 'light')
})

test('a theme chosen in Display stays after closing settings', async ({ page }) => {
  const secureStore = new Map<string, string>([
    ['kition.desktop.settings.v1', JSON.stringify({ general: { theme: 'light' } })],
  ])
  await page.exposeFunction('__desktopWriteSecureValue', async (key: string, value: string) => {
    secureStore.set(key, value)
  })
  await page.exposeFunction('__desktopReadSecureValue', async (key: string) => secureStore.get(key) || '')
  await mockDesktopBridge(page)

  await page.goto('/settings?section=display')
  await expect(page.locator('html')).not.toHaveClass(/dark/)
  await page.getByRole('button', { name: 'Dark' }).click()
  await expect(page.locator('html')).toHaveClass(/dark/)

  // The Appearance page saves each change at once: going Back keeps it.
  await page.getByRole('button', { name: 'Back', exact: true }).click()
  await expect(page).toHaveURL(/\/documents$/)
  await expect(page.locator('html')).toHaveClass(/dark/)
  await expect(page.locator('html')).toHaveAttribute('data-desktop-theme-mode', 'dark')
  await expect.poll(() => secureStore.get('kition.desktop.settings.v1') || '').toContain('"theme":"dark"')
})

test('closing a directly opened settings route returns to the workspace', async ({ page }) => {
  await mockDesktopBridge(page)

  await page.goto('/settings?section=general')
  await expect(page.getByRole('dialog', { name: 'Settings' })).toBeVisible()
  await page.getByRole('button', { name: 'Back', exact: true }).click()
  await expect(page).toHaveURL(/\/documents$/)
  await expect(page.getByTestId('document-tree')).toBeVisible()
})

test('settings search opens the row it finds, and deep links and the command palette go to rows', async ({ page }) => {
  await mockDesktopBridge(page)
  await page.goto('/settings?section=general')
  const search = page.getByTestId('settings-search')
  await expect(search).toBeFocused()

  // Results replace the navigation; Enter opens the page, focuses the row's control and tints it.
  await search.fill('reduce motion')
  await expect(page.locator('nav.settings-nav-list')).toHaveCount(0)
  await expect(page.getByTestId('settings-search-result').first()).toHaveAttribute('data-row', 'display.reduceMotion')
  await search.press('Enter')
  const motion = page.locator('[data-setting-key="display.reduceMotion"]')
  await expect(motion).toHaveAttribute('data-search-target', 'true')
  await expect(motion.getByRole('switch')).toBeFocused()
  await expect(page).toHaveURL(/\/settings\?section=display&row=display\.reduceMotion$/)
  await expect(motion).not.toHaveAttribute('data-search-target', 'true', { timeout: 6_000 })

  // No match: the empty state clears the search. ⌘F / Ctrl+F comes back to it.
  await page.keyboard.press('ControlOrMeta+f')
  await expect(search).toBeFocused()
  await search.fill('zzzz')
  await expect(page.getByTestId('settings-search-empty')).toContainText('No settings match “zzzz”')
  await page.getByRole('button', { name: 'Clear search' }).click()
  await expect(search).toHaveValue('')
  await expect(page.locator('nav.settings-nav-list')).toBeVisible()

  // Esc clears the search first, then closes Settings.
  await search.fill('proxy')
  await page.keyboard.press('Escape')
  await expect(search).toHaveValue('')
  await expect(page.getByTestId('settings-page')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('settings-page')).toHaveCount(0)

  // A deep link opens Advanced › Network at the bypass list.
  await page.goto('/settings?section=network&row=proxy.noProxy')
  const bypass = page.locator('[data-setting-key="proxy.noProxy"]')
  await expect(bypass).toHaveAttribute('data-search-target', 'true')
  await expect(page.getByRole('button', { name: 'Advanced', exact: true })).toHaveAttribute('aria-expanded', 'true')
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('settings-page')).toHaveCount(0)

  // The command palette lists the pages and the most used rows.
  await page.keyboard.press('ControlOrMeta+k')
  await expect(page.getByTestId('command-palette')).toBeVisible()
  await expect(page.locator('[data-testid="command-palette-row"][data-command="settings.network"]')).toBeVisible()
  await page.getByTestId('command-palette-input').fill('theme')
  await page.locator('[data-testid="command-palette-row"][data-command="setting.general.theme"]').click()
  await expect(page.getByTestId('command-palette')).toHaveCount(0)
  await expect(page.locator('[data-setting-key="general.theme"]')).toHaveAttribute('data-search-target', 'true')
  await expect(page.locator('.settings-pane-header h2')).toHaveText('Appearance')
})
