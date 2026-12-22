import { expect, test, type Page } from '@playwright/test'
import { readFileSync } from 'node:fs'

import { mockAgentTurn } from './helpers/agentStream'
import { installDocumentStoreBridge } from './helpers/documentStore'
import { expectAgentLauncher, openAgentPane } from './helpers/markdownDocument'
import { mockLocalWorkspaceApi } from './helpers/mockApi'

const APP_VERSION = (JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8')) as { version: string }).version
const AGENT_UI_TIMEOUT_MS = 15_000
const SYSTEM_THEME_VAULT_PATH = '/tmp/kition-system-theme-vault'
const SYSTEM_THEME_DOC_PATH = 'complex-document-template.md'

async function mockDesktopAccountBridge(page: Page) {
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
      DeleteSecureValue: async (key: string) => {
        const deleter = stateWindow.__desktopDeleteSecureValue as undefined | ((storageKey: string) => Promise<void> | void)
        if (deleter) {
          await deleter(key)
          return
        }
        secureStore.delete(key)
      },
      OpenExternalURL: async (url: string) => {
        const recorder = stateWindow.__desktopOpenExternalURL as undefined | ((targetURL: string) => Promise<void> | void)
        if (recorder) {
          await recorder(url)
        }
      },
    }
  })
}

async function mockSupportDiagnosticsBridge(page: Page) {
  await page.addInitScript(() => {
    const stateWindow = window as typeof window & Record<string, unknown>
    const secureStore = new Map<string, string>()

    stateWindow.kitionDesktop = {
      shell: 'tauri',
      DesktopInfo: async () => ({
        is_desktop: true,
        platform: 'darwin',
        app_version: '0.1.0',
        backend_base_url: 'http://127.0.0.1:18101/api',
        data_dir: '/Users/member/private/data',
        cache_dir: '/Users/member/private/cache',
        logs_dir: '/Users/member/private/logs',
        uploads_dir: '/Users/member/private/uploads',
        exports_dir: '/Users/member/private/exports',
        workspace_dir: '/Users/member/Secret Workspace',
        supports_secure_storage: true,
      }),
      BackendStatus: async () => ({
        base_url: 'http://127.0.0.1:18101',
        health_url: 'http://127.0.0.1:18101/health',
        running: true,
        last_error: 'token=secret-value',
        logs: 'private prompt and document contents',
        log_file: '/Users/member/private/kition.log',
        launch_mode: 'managed',
        binary_path: '/Users/member/private/runtime',
        config_path: '/Users/member/private/config.json',
        working_dir: '/Users/member/Secret Workspace',
        command: 'run --api-key secret-value',
        protocol_version: 3,
      }),
      BootstrapStatus: async () => ({
        official_build: true,
        build_channel: 'rc',
        available: true,
        state: 'ready',
        installation_id: 'private-installation-id',
        diagnostics: {
          code: 'startup_ready',
          title: 'Member member@example.com',
          message: 'Document: /Users/member/Secret Workspace/private.md',
          detail: 'api_key=secret-value',
          support_id: 'SUPPORT-1234',
          retryable: false,
          next_action: 'none',
        },
      }),
      StoreSecureValue: async (key: string, value: string) => {
        secureStore.set(key, value)
      },
      ReadSecureValue: async (key: string) => secureStore.get(key) || '',
      DeleteSecureValue: async (key: string) => {
        secureStore.delete(key)
      },
      OpenExternalURL: async () => {},
    }

    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: {
        writeText: async (value: string) => {
          stateWindow.__copiedSupportDiagnostics = value
        },
      },
    })
  })
}

async function mockDesktopWorkspaceBridge(page: Page) {
  await page.addInitScript(
    ({ vaultPath, docPath }) => {
      const stateWindow = window as typeof window & Record<string, unknown>
      const secureStore = new Map<string, string>()
      const content = [
        '# Complex document title',
        '',
        'Type: knowledge page',
        'Status: draft',
        'Tags: #knowledge-base #longform',
        '',
        '## Background',
        '',
        'Start by describing the problem this document addresses, its scope, and the key constraints.',
        '',
        '## Structure',
        '',
        '1. Goals',
        '2. Decisions',
        '3. Tasks',
        '',
        '## Risks',
        '',
        'Spell out unresolved assumptions and the follow-up validation steps.',
      ].join('\n')
      const docs = new Map<string, { content: string; updated_at: string }>([
        [docPath, { content, updated_at: '2026-06-07T00:00:00.000Z' }],
      ])
      const vault = {
        path: vaultPath,
        name: 'System Theme Vault',
        added_at: '2026-06-07T00:00:00.000Z',
        last_opened_at: '2026-06-07T00:00:00.000Z',
      }
      const makeRegistry = () => ({ vaults: [vault], active_vault_path: vaultPath })
      const makeListResponse = () => ({
        root_path: vaultPath,
        items: Array.from(docs.entries()).map(([path, record]) => ({
          type: 'file' as const,
          path,
          name: path.split('/').pop() || path,
          format: 'markdown' as const,
          size: record.content.length,
          updated_at: record.updated_at,
        })),
      })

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
          workspace_dir: vaultPath,
          supports_secure_storage: true,
        }),
        BootstrapInitialize: async () => ({
          installation_id: 'system-theme-test-installation',
          status: {
            official_build: false,
            build_channel: 'community',
            available: false,
            state: 'ready',
            installation_id: 'system-theme-test-installation',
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
          secureStore.set(key, value)
        },
        ReadSecureValue: async (key: string) => secureStore.get(key) || '',
        DeleteSecureValue: async (key: string) => {
          secureStore.delete(key)
        },
        OpenExternalURL: async () => {},
        OpenRuntimePath: async () => {},
        ListVaults: async () => makeRegistry(),
        AddVault: async () => ({ vault, registry: makeRegistry() }),
        RemoveVault: async () => makeRegistry(),
        RenameVault: async () => ({ vault, registry: makeRegistry() }),
        SetActiveVault: async () => ({ list: makeListResponse(), registry: makeRegistry() }),
        ChooseDirectory: async () => ({ canceled: true, path: '' }),
        ListWorkspaceDocuments: async () => makeListResponse(),
        ReadWorkspaceDocument: async (req: { path: string }) => {
          const record = docs.get(req.path)
          if (!record) {
            throw new Error(`document not found: ${req.path}`)
          }
          return {
            path: req.path,
            name: req.path.split('/').pop() || req.path,
            content: record.content,
            format: 'markdown',
            updated_at: record.updated_at,
            size: record.content.length,
          }
        },
        WriteWorkspaceDocument: async (req: { path: string; content: string }) => {
          const updated_at = new Date().toISOString()
          docs.set(req.path, { content: req.content, updated_at })
          return {
            path: req.path,
            name: req.path.split('/').pop() || req.path,
            content: req.content,
            format: 'markdown',
            updated_at,
            size: req.content.length,
          }
        },
      }
    },
    { vaultPath: SYSTEM_THEME_VAULT_PATH, docPath: SYSTEM_THEME_DOC_PATH },
  )

  // The replica store of the same workspace root the bridge reports.
  await installDocumentStoreBridge(page, { root: SYSTEM_THEME_VAULT_PATH })
  await page.addInitScript(({ docPath }) => {
    window.localStorage.setItem('kition.document.last-active-path.v1', docPath)
    window.localStorage.removeItem('kition.document.workspace-tabs.v1')
    window.localStorage.removeItem('kition.document.tree.metadata.v1')
  }, { docPath: SYSTEM_THEME_DOC_PATH })
}

test.describe('app shell navigation', () => {
  test.beforeEach(async ({ page }) => {
    await mockLocalWorkspaceApi(page)
  })

  test('navigates across the remaining main workspace routes from the shell', async ({ page }) => {
    await page.goto('/')

    await expect(page).toHaveURL(/\/documents$/)
    await expect(page.getByTestId('document-tree')).toBeVisible()
    await expect(page.getByTestId('document-editor')).toBeVisible()

    await expect(page.getByRole('link', { name: 'Writing' })).toHaveCount(0)
    await expect(page.getByRole('menuitem', { name: 'Images' })).toHaveCount(0)
    await expect(page.getByRole('menuitem', { name: 'Videos' })).toHaveCount(0)
    await expect(page.getByRole('menuitem', { name: 'Creation history' })).toHaveCount(0)
    await expect(page.getByRole('link', { name: 'Accounts & publishing' })).toHaveCount(0)
    await expect(page.getByRole('menuitem', { name: 'Layout templates' })).toHaveCount(0)
    await expect(page.getByRole('menuitem', { name: 'Logs' })).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Help docs' })).toHaveCount(0)
    await expect(page.getByRole('link', { name: 'Home', exact: true })).toHaveCount(0)
    await expect(page.getByRole('link', { name: 'Settings', exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Home', exact: true })).toHaveCount(0)

    const treeBox = await page.getByTestId('document-tree').boundingBox()
    const editorBox = await page.getByTestId('document-editor').boundingBox()
    expect(treeBox).not.toBeNull()
    expect(editorBox).not.toBeNull()
    expect(treeBox!.x).toBeLessThan(20)
    expect(editorBox!.x - treeBox!.x - treeBox!.width).toBeLessThan(8)

    const settingsButton = page.getByRole('button', { name: 'Settings', exact: true })
    await expect(settingsButton).toBeVisible()
    const settingsBox = await settingsButton.boundingBox()
    expect(settingsBox).not.toBeNull()
    // Settings ends the sidebar's footer row, at the sidebar's right edge (owner, 2026-12-04).
    expect(settingsBox!.x + settingsBox!.width).toBeLessThanOrEqual(treeBox!.x + treeBox!.width)
    expect(treeBox!.x + treeBox!.width - (settingsBox!.x + settingsBox!.width)).toBeLessThan(24)

    await page.getByTestId('document-editor').evaluate((element) => {
      element.setAttribute('data-preserve-probe', 'alive')
    })
    await settingsButton.click()
    await expect(page).toHaveURL(/\/documents$/)
    await expect(page.getByRole('dialog', { name: 'Settings' })).toBeVisible()
    await expect(page.getByTestId('document-editor')).toHaveAttribute('data-preserve-probe', 'alive')
    await expect(page.getByRole('button', { name: 'General' })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Account & credits', exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Advanced', exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Shortcuts', exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'MCP', exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Hooks', exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Notifications', exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Keyboard shortcuts', exact: true })).toBeVisible()
    await expect(page.getByText('Enable notifications', { exact: true })).toHaveCount(0)
    await page.getByRole('button', { name: 'Account & credits', exact: true }).click()
    await expect(page.getByTestId('portal-profile-page')).toBeVisible()
    await page.getByRole('button', { name: 'Advanced', exact: true }).click()
    await expect(page.getByRole('button', { name: 'Network', exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Files & data', exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Developer', exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Shortcuts', exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'MCP', exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Hooks', exact: true })).toHaveCount(0)
    await expect(page.locator('.settings-nav-button.is-active')).toHaveCount(1)
    await page.getByRole('button', { name: 'Models & providers' }).click()
    await expect(page.getByRole('searchbox', { name: 'Search AI providers' })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Email Providers' })).toHaveCount(0)
    await expect(page.getByText('Adjust theme, language, and update strategy in one place')).toHaveCount(0)
    await page.getByRole('button', { name: 'Back', exact: true }).click()
    await expect(page).toHaveURL(/\/documents$/)
    await expect(page.getByTestId('document-editor')).toBeVisible()
    await expect(page.getByTestId('document-editor')).toHaveAttribute('data-preserve-probe', 'alive')
    await expectAgentLauncher(page)
    await settingsButton.click()
    await expect(page.getByRole('dialog', { name: 'Settings' })).toBeVisible()
    await page.getByRole('button', { name: 'Back', exact: true }).click()
    await expect(page.getByRole('dialog', { name: 'Settings' })).toHaveCount(0)
  })

  test('restores the sidebar from the empty workspace home', async ({ page }) => {
    await page.goto('/documents')
    await expect(page.getByTestId('document-editor')).toBeVisible()

    const closeTabButtons = page.locator('.document-tab-list .document-tab-close')
    await expect(closeTabButtons).toHaveCount(1)
    await closeTabButtons.click()
    await expect(page.locator('.document-tab-list .document-tab')).toHaveCount(0)

    await page.getByRole('button', { name: 'Collapse sidebar' }).click()
    await expect(page.locator('html')).toHaveAttribute('data-sidebar-collapsed', 'true')

    const expandButton = page.getByTestId('workspace-sidebar-expand')
    await expect(expandButton).toBeVisible()
    await expect(expandButton).toHaveAttribute('data-window-drag-exclude', 'true')
    await expandButton.click()

    await expect(page.locator('html')).toHaveAttribute('data-sidebar-collapsed', 'false')
    await expect(page.getByRole('button', { name: 'Collapse sidebar' })).toBeVisible()
  })

  test('loads the command palette on first use', async ({ page }) => {
    await mockDesktopWorkspaceBridge(page)
    await page.goto('/documents', { waitUntil: 'networkidle' })
    await expect(page.getByTestId('document-editor')).toBeVisible()
    await expect(page.getByRole('button', { name: 'Settings', exact: true })).toBeEnabled()

    await page.keyboard.press('Control+K')
    await expect(page.getByTestId('command-palette')).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(page.getByTestId('command-palette')).toHaveCount(0)
  })

  test('a pane render error shows the pane fallback and keeps the shell alive', async ({ page }) => {
    await mockDesktopWorkspaceBridge(page)
    await page.goto('/documents?e2e-throw=file', { waitUntil: 'networkidle' })

    const fallback = page.getByTestId('app-error-boundary')
    await expect(fallback).toBeVisible()
    await expect(fallback).toHaveAttribute('data-scope', 'pane')
    await expect(page.getByTestId('app-error-boundary-retry')).toBeVisible()
    // The shell around the pane is untouched.
    await expect(page.getByTestId('document-tree')).toBeVisible()
    await expect(page.getByRole('button', { name: 'Settings', exact: true })).toBeVisible()
    await expect(page.locator('[data-testid="app-error-boundary"][data-scope="app"]')).toHaveCount(0)
  })

  test('keeps backendless web preview free of optional startup errors', async ({ page }) => {
    let notificationPolicyCalls = 0
    let lifecycleHookCalls = 0

    await page.route('**/api/v1/desktop/notifications', async (route) => {
      notificationPolicyCalls += 1
      await route.fulfill({ status: 502, body: '' })
    })
    await page.route('**/api/v1/desktop/hooks/lifecycle', async (route) => {
      lifecycleHookCalls += 1
      await route.fulfill({ status: 502, body: '' })
    })
    await page.route('**/api/v1/agent/sessions', async (route) => {
      await route.fulfill({ status: 502, body: '' })
    })

    await page.goto('/documents')
    await expect(page.getByTestId('document-editor')).toBeVisible()
    await page.waitForTimeout(250)

    await expect(page.locator('.kui-toast[data-level="error"]')).toHaveCount(0)
    expect(notificationPolicyCalls).toBe(0)
    expect(lifecycleHookCalls).toBe(0)
  })

  for (const [section, expected] of [
    ['models', 'Models & providers'],
    ['general', 'General'],
    ['developer', 'Developer'],
    ['files', 'Files & data'],
    ['account', 'Account & credits'],
    ['shortcuts', 'Keyboard shortcuts'],
    ['mcp', 'General'],
    ['hooks', 'General'],
    ['notifications', 'Notifications'],
  ] as const) {
    test(`preserves the ${section} settings deep link inside the new navigation hierarchy`, async ({ page }) => {
      await page.goto(`/settings?section=${section}`)
      await expect(page.getByRole('dialog', { name: 'Settings' })).toBeVisible()
      await expect(page.locator('.settings-nav-button.is-active')).toHaveText(expected)
      if (section === 'developer') {
        await expect(page.getByRole('button', { name: 'Advanced', exact: true })).toHaveAttribute('aria-expanded', 'true')
      }
    })
  }

  test('keeps Account and Advanced settings usable at a narrow viewport', async ({ page }) => {
    await page.goto('/documents')
    await page.getByRole('button', { name: 'Settings', exact: true }).click()
    await page.setViewportSize({ width: 420, height: 720 })

    const dialog = page.getByTestId('settings-page')
    const dialogBox = await dialog.boundingBox()
    expect(dialogBox).not.toBeNull()
    expect(dialogBox!.x).toBeGreaterThanOrEqual(0)
    expect(dialogBox!.y).toBeGreaterThanOrEqual(0)
    expect(dialogBox!.x + dialogBox!.width).toBeLessThanOrEqual(420)
    expect(dialogBox!.y + dialogBox!.height).toBeLessThanOrEqual(720)

    // Below 1024px the settings pages are in a drawer.
    const showPages = page.getByRole('button', { name: 'Show settings pages' })
    await showPages.click()
    await page.getByRole('button', { name: 'Account & credits', exact: true }).click()
    await expect(page.getByTestId('portal-profile-page')).toBeVisible()
    await expect(page.locator('.settings-nav-button.is-active')).toHaveCount(1)
    expect(await page.locator('.settings-page-content').evaluate((element) => (
      element.scrollWidth <= element.clientWidth + 1
    ))).toBe(true)

    await showPages.click()
    await expect(page.getByRole('button', { name: 'Files & data', exact: true })).toBeVisible()
    await page.getByRole('button', { name: 'Advanced', exact: true }).click()
    await expect(page.getByRole('button', { name: 'Network', exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Developer', exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Shortcuts', exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'MCP', exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Hooks', exact: true })).toHaveCount(0)
    await expect(page.locator('.settings-nav-button.is-active')).toHaveCount(1)

    await page.getByRole('button', { name: 'Developer', exact: true }).click()
    await expect(page.getByRole('heading', { name: 'Developer' })).toBeVisible()
    await expect(page.locator('.settings-nav-button.is-active')).toHaveCount(1)
    expect(await page.getByTestId('settings-page').evaluate((element) => (
      element.scrollWidth <= element.clientWidth + 1
    ))).toBe(true)
  })

  test('copies redacted support diagnostics from Privacy settings', async ({ page }) => {
    await mockSupportDiagnosticsBridge(page)
    await page.goto('/documents')

    await page.getByRole('button', { name: 'Settings', exact: true }).click()
    await page.getByRole('button', { name: 'Privacy' }).click()
    await page.getByTestId('copy-support-diagnostics').click()

    await expect(page.getByTestId('support-diagnostics-feedback')).toContainText('Redacted diagnostics copied')
    const diagnostics = await page.evaluate(() => (
      (window as typeof window & Record<string, unknown>).__copiedSupportDiagnostics as string
    ))

    expect(diagnostics).toContain('schema: kition-support-diagnostics/v1')
    expect(diagnostics).toContain('runtime.protocol: 3')
    expect(diagnostics).toContain('runtime.state: ready')
    expect(diagnostics).toContain('account.state: signed_out')
    expect(diagnostics).toContain('update.state:')
    expect(diagnostics).toContain('support.id: SUPPORT-1234')
    for (const sensitive of [
      '/Users/member',
      'Secret Workspace',
      'member@example.com',
      'secret-value',
      'private.md',
      'private prompt and document contents',
      'private-installation-id',
      'http://',
      'https://',
    ]) {
      expect(diagnostics).not.toContain(sensitive)
    }
  })

  test('keeps shell buttons clickable after closing settings modal', async ({ page }) => {
    await page.goto('/documents')
    await expect(page.getByTestId('document-editor')).toBeVisible()

    await page.getByRole('button', { name: 'Settings', exact: true }).click()
    await expect(page.getByRole('dialog', { name: 'Settings' })).toBeVisible()
    await page.getByRole('button', { name: 'Back', exact: true }).click()
    await expect(page.getByRole('dialog', { name: 'Settings' })).toHaveCount(0)

    await openAgentPane(page)
    await page.getByRole('button', { name: 'New chat' }).click()
    await expect(page.getByRole('tab', { name: 'New chat', selected: true }))
      .toBeVisible({ timeout: AGENT_UI_TIMEOUT_MS })
    await expect(page.getByPlaceholder('Ask anything, @ to reference a document, / for commands')).toBeVisible()
  })

  test('keeps document workspace flush at narrow desktop widths', async ({ page }) => {
    await page.setViewportSize({ width: 1000, height: 760 })
    await page.goto('/documents')
    await expect(page.getByTestId('document-tree')).toBeVisible()
    await expect(page.getByTestId('document-editor')).toBeVisible()

    const treeBox = await page.getByTestId('document-tree').boundingBox()
    const editorBox = await page.getByTestId('document-editor').boundingBox()
    expect(treeBox).not.toBeNull()
    expect(editorBox).not.toBeNull()
    expect(treeBox!.x).toBeLessThan(20)
    expect(editorBox!.x - treeBox!.x - treeBox!.width).toBeLessThan(8)
  })

  test('marks macOS desktop chrome surfaces as draggable without breaking controls', async ({ page, browserName }) => {
    await mockDesktopWorkspaceBridge(page)
    await page.goto('/documents')
    await expect(page.locator('.app-topbar')).toBeVisible()
    await expect(page.locator('.workspace-sidebar-header')).toBeVisible()
    await expect(page.locator('.document-tab').first()).toBeVisible()
    // The open document's kit editor has its own Ask Agent, so the topbar shows no Open AI Chat
    // beside it: the topbar's chat controls are the chat tab bar's, with the Agent's pane open.
    await openAgentPane(page)
    await expect(page.locator('.workspace-agent-topbar button').first()).toBeVisible()

    const appRegionReport = await page.evaluate(() => {
      const readRegion = (selector: string) => {
        const element = document.querySelector<HTMLElement>(selector)
        if (!element) {
          return null
        }
        return getComputedStyle(element).getPropertyValue('-webkit-app-region').trim()
      }

      return {
        topbar: readRegion('.app-topbar'),
        sidebarHeader: readRegion('.workspace-sidebar-header'),
        documentTab: readRegion('.document-tab'),
        topbarChatControl: readRegion('[data-testid="workspace-agent-open"], .workspace-agent-topbar button'),
        sidebarHeaderAction: readRegion('.workspace-sidebar-header-action'),
      }
    })

    // -webkit-app-region is Chromium's; WebKit (the desktop app's WKWebView) has no such property.
    if (browserName === 'chromium') {
      expect(appRegionReport).toEqual({
        topbar: 'drag',
        sidebarHeader: 'drag',
        documentTab: 'no-drag',
        topbarChatControl: 'no-drag',
        sidebarHeaderAction: 'no-drag',
      })
    }

    // What moves the desktop app's window: a mouse down the Tauri bridge counts as a drag.
    const dragReport = await page.evaluate(async () => {
      const { isWindowDragTarget } = await import(
        /* @vite-ignore */ ['/src/services/desktopClient', 'tauriBridge.ts'].join('/')
      )
      const drags = (selector: string) => {
        const element = document.querySelector(selector)
        return element ? isWindowDragTarget(element) : null
      }
      return {
        topbar: drags('.app-topbar'),
        sidebarHeader: drags('.workspace-sidebar-header'),
        documentTab: drags('.document-tab'),
        topbarChatControl: drags('[data-testid="workspace-agent-open"], .workspace-agent-topbar button'),
        sidebarHeaderAction: drags('.workspace-sidebar-header-action'),
      }
    })
    expect(dragReport).toEqual({
      topbar: true,
      sidebarHeader: true,
      documentTab: false,
      topbarChatControl: false,
      sidebarHeaderAction: false,
    })
  })

  test('opens a new agent chat from the current document workspace', async ({ page }) => {
    const sessionRequests: Array<Record<string, unknown>> = []
    await page.route('**/api/v1/agent/sessions', async (route) => {
      if (route.request().method() === 'POST') {
        sessionRequests.push(route.request().postDataJSON() as Record<string, unknown>)
      }
      await route.fallback()
    })

    await page.goto('/')
    await expect(page).toHaveURL(/\/documents$/)

    await openAgentPane(page)
    await page.getByRole('button', { name: 'New chat' }).click()

    await expect(page.getByRole('tab', { name: 'New chat', selected: true }))
      .toBeVisible({ timeout: AGENT_UI_TIMEOUT_MS })
    await expect(page.getByPlaceholder('Ask anything, @ to reference a document, / for commands')).toBeVisible()
    const defaultDocumentChip = page.getByTestId('agent-composer-context')
    await expect(defaultDocumentChip).toHaveCount(1)
    await expect(defaultDocumentChip).not.toContainText('Current ·')
    await expect(page.getByText('Analysis sources', { exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Add context' })).toBeVisible()
    // The reply language travels with each message; the session itself only indexes the log.
    expect(sessionRequests.at(-1)).toEqual({})
  })

  test('inserts a newline in the agent composer with Shift+Enter', async ({ page }) => {
    await page.goto('/documents')
    await expect(page.getByTestId('document-editor')).toBeVisible()

    await openAgentPane(page)
    await expect(page.getByRole('tab', { name: 'New chat', selected: true }))
      .toBeVisible({ timeout: AGENT_UI_TIMEOUT_MS })

    const composer = page.getByPlaceholder('Ask anything, @ to reference a document, / for commands')
    await composer.fill('First line')
    await composer.press('Shift+Enter')
    await composer.type('Second line')

    await expect(composer).toHaveValue('First line\nSecond line')
  })

  test('keeps an agent chat after its tab is closed and reopened', async ({ page }) => {
    const deletedSessionUrls: string[] = []
    page.on('request', (request) => {
      if (
        request.method() === 'DELETE'
        && /\/api\/v1\/agent\/sessions\/\d+$/.test(new URL(request.url()).pathname)
      ) {
        deletedSessionUrls.push(request.url())
      }
    })

    await page.goto('/documents')
    await expect(page.getByTestId('document-editor')).toBeVisible()

    await openAgentPane(page)
    await expect(page.getByRole('tab', { name: 'New chat', selected: true }))
      .toBeVisible({ timeout: AGENT_UI_TIMEOUT_MS })

    await page.locator('.workspace-agent-tab-close').click()

    await expectAgentLauncher(page)
    await expect(page.getByPlaceholder('Ask anything, @ to reference a document, / for commands')).toHaveCount(0)
    expect(deletedSessionUrls).toEqual([])

    await openAgentPane(page)

    await expect(page.getByRole('tab', { name: 'New chat', selected: true }))
      .toBeVisible({ timeout: AGENT_UI_TIMEOUT_MS })
    await page.getByRole('button', { name: 'View history' }).click()
    await expect(page.getByRole('dialog', { name: 'Agent history' }))
      .toContainText('New chat')
    expect(deletedSessionUrls).toEqual([])
  })

  test('removes the current document from agent context without closing the editor', async ({ page }) => {
    await page.addInitScript(() => {
      window.localStorage.setItem('kition.desktop.settings.backup.v1', JSON.stringify({
        providers: {
          openai: {
            enabled: true,
            label: 'OpenAI',
            baseUrl: 'https://api.openai.com/v1',
            apiKey: 'test-key',
            wireApi: 'responses',
            discoveredModels: ['gpt-test'],
          },
        },
        models: {
          activeProvider: 'openai',
          selectedModelByProvider: { openai: 'gpt-test' },
        },
      }))
    })
    const turns = await mockAgentTurn(page, (turn) => {
      turn.reply('Answered without the document.')
    })

    await page.goto('/documents')
    await expect(page.getByTestId('document-editor')).toBeVisible()
    await openAgentPane(page)
    await page.getByRole('button', { name: 'New chat' }).click()

    const currentDocumentChip = page.getByTestId('agent-composer-context')
    await expect(currentDocumentChip).toBeVisible()
    await currentDocumentChip.getByRole('button', { name: /^Remove / }).click()

    await expect(currentDocumentChip).toHaveCount(0)
    await expect(page.getByTestId('document-editor')).toBeVisible()

    await page.getByPlaceholder('Ask anything, @ to reference a document, / for commands').fill('Answer without document context')
    await page.getByRole('button', { name: 'Send' }).click()
    await expect.poll(() => turns.requests.length).toBe(1)
    expect(turns.requests[0].body).toMatchObject({
      active_document_path: '',
      content: 'Answer without document context',
    })
  })

  for (const path of ['/writing', '/image', '/video', '/history', '/templates', '/settings/oauth', '/admin/model-usage']) {
    test(`removed workspace and admin routes return to documents (${path})`, async ({ page }) => {
      await page.goto(path)
      await expect(page).toHaveURL(/\/documents$/)
      await expect(page.getByTestId('document-tree')).toBeVisible()
    })
  }

  test('connects, refreshes, and disconnects a Kition Account from the profile page', async ({ page }) => {
    const secureStore = new Map<string, string>()
    const openedExternalURLs: string[] = []
    let portalResultCalls = 0
    let portalStatusCalls = 0
    const portalStatusBalances: number[] = []
    let revoked = false
    let billingOpened = false

    await page.exposeFunction('__desktopWriteSecureValue', async (key: string, value: string) => {
      secureStore.set(key, value)
    })
    await page.exposeFunction('__desktopReadSecureValue', async (key: string) => secureStore.get(key) || '')
    await page.exposeFunction('__desktopDeleteSecureValue', async (key: string) => {
      secureStore.delete(key)
    })
    await page.exposeFunction('__desktopOpenExternalURL', async (targetURL: string) => {
      openedExternalURLs.push(targetURL)
      if (targetURL === 'https://billing.kition.ai/manage') {
        billingOpened = true
      }
    })
    await mockDesktopAccountBridge(page)

    await page.route('**/api/v1/desktop/portal/connect/start', async (route) => {
      await route.fulfill({
        status: 200,
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({
          code: 200,
          data: {
            session_id: 'portal-session',
            authorize_url: 'https://platform.example.com/api/oauth/desktop/authorize?challenge_id=portal-session',
            expires_at: 1_780_617_600_000,
            poll_interval_ms: 10,
          },
        }),
      })
    })

    await page.route('**/api/v1/desktop/portal/connect/result/portal-session', async (route) => {
      portalResultCalls += 1
      const payload = portalResultCalls < 2
        ? {
            code: 200,
            data: {
              status: 'pending',
              expires_at: 1_780_617_600_000,
            },
          }
        : {
            code: 200,
            data: {
              status: 'completed',
              expires_at: 1_780_617_600_000,
              session: {
                access_token: 'portal-token',
                token_prefix: 'portal-token',
                user_id: 7,
                user_email: 'portal@example.com',
                expires_at: 1_780_704_000_000,
                credit_total: 150,
                credit_balance: 87,
                credit_spent: 63,
                period_credit_total: 100,
                period_credit_balance: 60,
                period_credit_spent: 40,
                wallet_credit_total: 50,
                wallet_credit_balance: 27,
                wallet_credit_spent: 23,
                plan_code: 'basic',
                plan_display_name: 'Kition Basic',
                plan_type: 'subscription',
                subscription_status: 'active',
                credit_purchased_total: 50,
                credit_granted_total: 100,
                lifetime_credit_total: 150,
                credit_reset_cycle: 'none',
                credit_reset_at: null,
                billing_url: 'https://billing.kition.ai/manage',
                topup_url: 'https://billing.kition.ai/topup',
              },
            },
          }

      await route.fulfill({
        status: 200,
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify(payload),
      })
    })

    await page.route('**/api/v1/desktop/portal/session/status', async (route) => {
      portalStatusCalls += 1
      portalStatusBalances.push(billingOpened ? 99 : 87)
      const payload = revoked
        ? {
            code: 200,
            data: {
              authenticated: false,
            },
          }
        : {
            code: 200,
            data: {
              authenticated: true,
              user_id: 7,
              user_email: 'portal@example.com',
              token_prefix: 'portal-token',
              expires_at: 1_780_704_000_000,
              credit_total: 150,
              credit_balance: billingOpened ? 99 : 87,
              credit_spent: billingOpened ? 51 : 63,
              period_credit_total: 100,
              period_credit_balance: 60,
              period_credit_spent: 40,
              wallet_credit_total: 50,
              wallet_credit_balance: 27,
              wallet_credit_spent: 23,
              plan_code: 'basic',
              plan_display_name: 'Kition Basic',
              plan_type: 'subscription',
              subscription_status: 'active',
              credit_purchased_total: 50,
              credit_granted_total: 100,
              lifetime_credit_total: 150,
              credit_reset_cycle: 'none',
              credit_reset_at: null,
              billing_url: 'https://billing.kition.ai/manage',
              topup_url: 'https://billing.kition.ai/topup',
            },
          }

      await route.fulfill({
        status: 200,
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify(payload),
      })
    })

    await page.route('**/api/v1/desktop/portal/logout', async (route) => {
      revoked = true
      await route.fulfill({
        status: 200,
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({
          code: 200,
          data: {
            success: true,
          },
        }),
      })
    })

    await page.goto('/')

    await expect(page.getByTestId('portal-account-button')).toHaveCount(0)
    await expect(page.getByTestId('portal-credit-summary')).toHaveCount(0)
    const profileNavButton = page.getByTestId('profile-nav-button')
    await expect(profileNavButton).toBeVisible()
    await profileNavButton.click()

    await expect(page.getByTestId('portal-profile-page')).toBeVisible()
    const accountLogoFrameLocator = page.locator('.kition-account-panel__icon')
    await expect(accountLogoFrameLocator).toHaveCSS('width', '48px')
    const accountLogoFrame = await accountLogoFrameLocator.boundingBox()
    const accountLogo = await page.locator('.kition-account-panel__icon img').boundingBox()
    expect(accountLogoFrame).not.toBeNull()
    expect(accountLogo).not.toBeNull()
    expect(Math.abs(accountLogo!.width - accountLogoFrame!.width)).toBeLessThanOrEqual(1)
    expect(Math.abs(accountLogo!.height - accountLogoFrame!.height)).toBeLessThanOrEqual(1)
    const portalButton = page.getByTestId('portal-account-button')
    await expect(portalButton).toHaveText('Sign in to Kition')

    await portalButton.click()

    await expect.poll(() => openedExternalURLs.slice()).toEqual([
      'https://platform.example.com/api/oauth/desktop/authorize?challenge_id=portal-session',
    ])
    await expect(page.getByTestId('portal-account-summary')).toContainText('portal@example.com')
    await expect(page.getByTestId('portal-account-summary')).toContainText('Kition Basic')
    await expect(page.getByTestId('portal-account-summary')).toContainText('Plan credits')
    await expect(page.getByTestId('portal-account-summary')).toContainText('60 / 100')
    await expect(page.getByTestId('portal-account-summary')).toContainText('Purchased credits')
    await expect(page.getByTestId('portal-account-summary')).toContainText('27 / 50')
    await expect(page.getByTestId('portal-profile-credit-summary')).toContainText('Credits')
    await expect(page.getByTestId('portal-profile-credit-summary')).toContainText('87 / 150')
    await expect(page.getByTestId('portal-profile-credit-summary')).toContainText('58%')
    await page.setViewportSize({ width: 420, height: 720 })
    const accountDialogBox = await page.getByTestId('settings-page').boundingBox()
    expect(accountDialogBox).not.toBeNull()
    expect(accountDialogBox!.x).toBeGreaterThanOrEqual(0)
    expect(accountDialogBox!.y).toBeGreaterThanOrEqual(0)
    expect(accountDialogBox!.x + accountDialogBox!.width).toBeLessThanOrEqual(420)
    expect(accountDialogBox!.y + accountDialogBox!.height).toBeLessThanOrEqual(720)
    await expect(page.getByTestId('kition-account-manage-plan')).toBeVisible()
    await page.setViewportSize({ width: 1280, height: 720 })
    // Compact badge in the workspace sidebar is single-row to match the height
    // of the sibling icon buttons; the X / Y and percentage move into the
    // `title` attribute for hover-discoverable detail.
    const compactCreditSummary = page.getByTestId('portal-credit-summary')
    const compactCreditLabel = compactCreditSummary.locator('.credit-usage-card__label')
    await expect(compactCreditLabel).toHaveCSS('position', 'absolute')
    await expect(compactCreditLabel).toHaveCSS('width', '1px')
    await expect(compactCreditSummary.locator('.credit-usage-card__amount')).toHaveText('87')
    await expect(compactCreditSummary).toHaveAttribute('title', /87 \/ 150/)
    await expect(compactCreditSummary).toHaveAttribute('title', /58% remaining/)
    await expect.poll(() => secureStore.get('kition.portal.account.session.v1') || '').toContain('"portal@example.com"')
    await expect.poll(() => secureStore.get('kition.portal.account.session.v1') || '').toContain('"credit_total":150')

    const statusCallsBeforeBilling = portalStatusCalls
    await page.getByTestId('kition-account-manage-plan').click()
    await expect.poll(() => openedExternalURLs.at(-1)).toBe('https://billing.kition.ai/manage')
    await page.evaluate(() => {
      window.dispatchEvent(new Event('blur'))
      window.dispatchEvent(new Event('focus'))
    })
    await expect.poll(() => portalStatusCalls).toBeGreaterThan(statusCallsBeforeBilling)
    await expect.poll(() => portalStatusBalances.at(-1)).toBe(99)
    await expect.poll(() => secureStore.get('kition.portal.account.session.v1') || '').toContain('"credit_balance":99')
    await expect(page.getByTestId('portal-profile-credit-summary')).toContainText('99 / 150')

    const statusCallsBeforeReload = portalStatusCalls
    await page.reload()
    await expect.poll(() => portalStatusCalls).toBeGreaterThan(statusCallsBeforeReload)
    await expect.poll(() => portalStatusBalances.at(-1)).toBe(99)
    await expect.poll(() => secureStore.get('kition.portal.account.session.v1') || '').toContain('"credit_balance":99')
    await expect(compactCreditSummary.locator('.credit-usage-card__amount')).toHaveText('99')
    await expect(compactCreditSummary).toHaveAttribute('title', /66% remaining/)
    await page.getByTestId('profile-nav-button').click()
    await expect(page.getByTestId('portal-account-summary')).toContainText('portal@example.com')

    await page.getByTestId('portal-account-logout-button').click()
    await expect(page.getByTestId('portal-account-button')).toContainText('Sign in to Kition')
    await expect(page.getByTestId('portal-credit-summary')).toHaveCount(0)
    await expect.poll(() => secureStore.get('kition.portal.account.session.v1') || '').toBe('')
  })

  test('restores a persisted portal account on shell startup', async ({ page }) => {
    const secureStore = new Map<string, string>([
      [
        'kition.portal.account.session.v1',
        JSON.stringify({
          access_token: 'startup-token',
          token_prefix: 'startup',
          user_id: 7,
          user_email: 'old@example.com',
          expires_at: 1_780_617_600_000,
        }),
      ],
      [
        'kition.desktop.settings.v1',
        JSON.stringify({
          providers: {
            openai: { enabled: true, label: 'OpenAI', baseUrl: 'https://api.openai.com/v1', discoveredModels: ['gpt-4.1'] },
            kition_console: { enabled: false, label: 'Kition Console', discoveredModels: ['gpt-5.5'] },
          },
          models: {
            activeProvider: 'openai',
            selectedModelByProvider: { openai: 'gpt-4.1' },
          },
        }),
      ],
    ])
    let statusRequests = 0

    await page.exposeFunction('__desktopWriteSecureValue', async (key: string, value: string) => {
      secureStore.set(key, value)
    })
    await page.exposeFunction('__desktopReadSecureValue', async (key: string) => secureStore.get(key) || '')
    await page.exposeFunction('__desktopDeleteSecureValue', async (key: string) => {
      secureStore.delete(key)
    })
    await mockDesktopAccountBridge(page)

    await page.route('**/api/v1/desktop/portal/session/status', async (route) => {
      statusRequests += 1
      expect(route.request().postDataJSON()).toMatchObject({
        access_token: 'startup-token',
      })
      await route.fulfill({
        status: 200,
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({
          code: 200,
          data: {
            authenticated: true,
            user_id: 7,
            user_email: 'startup@example.com',
            token_prefix: 'startup',
            expires_at: 1_780_704_000_000,
            credit_total: 150,
            credit_balance: 87,
            credit_spent: 63,
          },
        }),
      })
    })

    await page.goto('/')

    await expect.poll(() => statusRequests).toBe(1)
    await expect.poll(() => secureStore.get('kition.portal.account.session.v1') || '').toContain('"user_email":"startup@example.com"')
    await expect.poll(() => secureStore.get('kition.desktop.settings.v1') || '').toContain('"activeProvider":"kition_console"')
  })

  test('opens the welcome guide directly from the empty workspace home, with no first-run dialog', async ({ page }) => {
    await page.addInitScript(() => {
      // The welcome note opens in the Note kit's frame, which shares this page's storage.
      if (window !== window.top) return
      localStorage.setItem('kition.workspace.documents.v1', JSON.stringify({
        'Getting Started/Welcome to Kition.md': {
          content: '# Welcome to Kition\n\nChoose a template and make it your own.',
          updated_at: '2026-07-22T00:00:00.000Z',
        },
      }))
      localStorage.setItem('kition.workspace.folders.v1', JSON.stringify(['Getting Started']))
    })

    await page.goto('/')
    // The workspace opens on the welcome note; closed, the empty home offers it again.
    await expect(page.getByText('Welcome to Kition', { exact: true }).first()).toBeVisible()
    await expect(page.getByTestId('first-run-activation')).toHaveCount(0)
    await page.getByRole('button', { name: 'Close tab', exact: true }).click()
    await expect(page.getByText('Welcome to Kition', { exact: true })).toHaveCount(0)
    await expect(page.getByTestId('workspace-empty-state-welcome-guide')).toBeVisible()
    await page.getByTestId('workspace-empty-state-welcome-guide').click()

    await expect(page.getByTestId('first-run-activation')).toHaveCount(0)
    await expect(page.getByText('Welcome to Kition', { exact: true }).first()).toBeVisible()
    // Opening the guide answers nothing about AI: AI Chat still asks.
    await expect.poll(() => page.evaluate(() => localStorage.getItem('kition.desktop.state.v1') || '')).not.toContain('"aiChoice":"')
  })

  test('chooses how to use AI inline in AI Chat, and offers it again from Help & feedback, across themes', async ({ page }) => {
    const storedState = () => page.evaluate(() => localStorage.getItem('kition.desktop.state.v1') || '')
    // AI Chat at its narrowest.
    await page.addInitScript(() => localStorage.setItem('kition.document.agent-sidebar.width.v1', '340'))
    const panel = page.locator('.workspace-agent-sidebar')
    const expectChoiceFits = async (viewport: { width: number; height: number }) => {
      const box = await choice.boundingBox()
      const panelBox = await panel.boundingBox()
      expect(box).not.toBeNull()
      expect(panelBox).not.toBeNull()
      expect(panelBox!.width).toBeLessThanOrEqual(341)
      expect(box!.x).toBeGreaterThanOrEqual(panelBox!.x)
      expect(box!.y).toBeGreaterThanOrEqual(0)
      expect(box!.x + box!.width).toBeLessThanOrEqual(panelBox!.x + panelBox!.width)
      expect(box!.x + box!.width).toBeLessThanOrEqual(viewport.width)
      expect(box!.y + box!.height).toBeLessThanOrEqual(viewport.height)
      // Nothing in it is cut off or scrolls sideways.
      expect(await choice.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
    }
    const choice = page.getByTestId('agent-ai-choice')
    await page.goto('/')
    // No dialog on the first run: the workspace is usable at once.
    await expect(page.getByTestId('document-tree')).toBeVisible()
    await expect(page.getByTestId('first-run-activation')).toHaveCount(0)
    // A fresh install follows the system, which is light here.
    await expect(page.locator('html')).toHaveAttribute('data-desktop-theme-mode', 'auto')
    await expect(page.locator('html')).toHaveAttribute('data-desktop-theme', 'light')
    await expect(page.locator('html')).not.toHaveClass(/dark/)

    // The window is 1280 x 720 here: AI Chat sits beside the document at its narrowest, 340px.
    await openAgentPane(page)
    await expect(choice).toBeVisible({ timeout: AGENT_UI_TIMEOUT_MS })
    await expect(choice.getByRole('heading', { name: 'Choose how to use AI' })).toBeVisible()
    await expect(choice).toContainText('You can change this any time in Settings › AI.')
    await expectChoiceFits({ width: 1280, height: 720 })

    await choice.getByTestId('agent-ai-choice-api-key').click()
    await page.setViewportSize({ width: 420, height: 720 })

    await expect(page.getByRole('heading', { name: 'Models & providers' })).toBeVisible()
    await expect.poll(storedState).toContain('"aiChoice":"apiKey"')

    // At this width the settings pages are in a drawer.
    await page.getByRole('button', { name: 'Show settings pages' }).click()
    await page.getByRole('button', { name: 'Appearance', exact: true }).click()
    await page.getByRole('button', { name: 'Dark', exact: true }).click()
    // The Appearance page saves each change at once (no Save bar).
    await expect(page.getByTestId('settings-saved')).toBeVisible()
    await expect(page.locator('html')).toHaveClass(/dark/)

    await page.getByRole('button', { name: 'Show settings pages' }).click()
    await page.getByRole('button', { name: 'Help & feedback', exact: true }).click()
    await page.getByTestId('reopen-getting-started').click()
    await expect(page.getByRole('heading', { name: 'Models & providers' })).toHaveCount(0)
    await page.setViewportSize({ width: 1280, height: 720 })
    await expect(choice).toBeVisible({ timeout: AGENT_UI_TIMEOUT_MS })
    await expectChoiceFits({ width: 1280, height: 720 })

    await choice.getByRole('button', { name: 'Not now' }).click()
    await expect(choice).toHaveCount(0)
    await page.reload()
    await openAgentPane(page)
    await expect(page.getByTestId('agent-empty-configure-model')).toBeVisible({ timeout: AGENT_UI_TIMEOUT_MS })
    await expect(choice).toHaveCount(0)
    await expect(page.getByTestId('first-run-activation')).toHaveCount(0)
    // Not now after a choice keeps that choice.
    await expect.poll(storedState).toContain('"aiChoice":"apiKey"')
  })
})
