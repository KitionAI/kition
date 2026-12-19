import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { settingsSections, type SettingsRowKey, type SettingsSectionKey } from './sections/sectionRegistry'
import { ROW_TINT_MS } from './ui/useRevealSettingsRow'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true
;(globalThis as any).__APP_VERSION__ = 'test'
;(globalThis as any).__APP_COMMIT__ = 'test'
;(globalThis as any).__APP_BUILD_IDENTITY__ = 'test'
;(globalThis as any).__APP_BUILD_AT__ = '2026-12-18T00:00:00.000Z'

vi.mock('@/features/account/components/KitionAccountPanel', () => ({
  KitionAccountPanel: () => <div data-testid="mock-account-panel">Account panel</div>,
}))
// Signed in, so Kition Cloud's own row (the web search version) is on the page too.
vi.mock('@/features/account/hooks/useKitionAccount', () => ({
  useKitionAccount: () => ({
    state: { status: 'ready', session: { access_token: 'token' }, errorMessage: '' },
    ensureReady: vi.fn(),
    cancelConnect: vi.fn(),
    logout: vi.fn(),
  }),
}))
vi.mock('@/services/desktop', () => ({
  getDesktopBackendStatus: vi.fn().mockResolvedValue(null),
  getDesktopBootstrapStatus: vi.fn().mockRejectedValue(new Error('unavailable')),
  getDesktopInfo: vi.fn().mockResolvedValue({ data_dir: '/tmp/data', cache_dir: '/tmp/cache', logs_dir: '/tmp/logs', exports_dir: '/tmp/exports' }),
  getSecureValue: vi.fn().mockResolvedValue(''),
  isDesktopRuntime: () => false,
  openExternalURL: vi.fn(),
  openRuntimePath: vi.fn(),
  retryDesktopBackendStart: vi.fn(),
  setSecureValue: vi.fn().mockResolvedValue(undefined),
  deleteSecureValue: vi.fn().mockResolvedValue(undefined),
}))
vi.mock('@/api/desktop', () => ({ discoverProviderModels: vi.fn().mockResolvedValue({ models: [] }) }))
vi.mock('@/api/agent', () => ({
  listAgents: vi.fn().mockResolvedValue({ items: [] }),
  checkAgent: vi.fn(),
}))
vi.mock('@/services/desktopProxy', async () => {
  const types: any = await vi.importActual('@/types/desktopProxy')
  return {
    getProxyState: vi.fn(async () => types.createDefaultDesktopProxyState()),
    saveProxyState: vi.fn(),
    testProxy: vi.fn(),
    restartBackend: vi.fn(),
  }
})
vi.mock('@/services/desktopUpdates', () => ({
  checkForUpdates: vi.fn(),
  downloadUpdate: vi.fn(),
  installUpdate: vi.fn(),
  setBetaChannel: vi.fn(),
  setAutoCheckUpdates: vi.fn(),
}))
vi.mock('@/features/updates/useUpdateState', () => ({ useUpdateState: () => ({ phase: 'idle' }) }))
vi.mock('@/features/extensions/public', () => ({ useExtensions: () => null }))
vi.mock('@/features/settings/OnboardingGuidesPanel', () => ({ OnboardingGuidesPanel: () => null }))

const { DesktopSettingsPage } = await import('./DesktopSettingsPage')

let container: HTMLDivElement
let root: Root | null = null
const onClose = vi.fn()

beforeEach(() => {
  onClose.mockReset()
  container = document.createElement('div')
  document.body.appendChild(container)
})

afterEach(() => {
  vi.useRealTimers()
  act(() => root?.unmount())
  root = null
  container.remove()
})

async function settle() {
  for (let index = 0; index < 8; index += 1) {
    await act(async () => { await new Promise((resolve) => window.setTimeout(resolve, 0)) })
  }
}

async function render(props: { initialSection?: SettingsSectionKey; initialRow?: SettingsRowKey; intent?: string } = {}) {
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(DesktopSettingsPage, { onClose, ...props }))
  })
  await settle()
}

const search = () => container.querySelector<HTMLInputElement>('[data-testid="settings-search"]')!
const row = (key: string) => container.querySelector<HTMLElement>(`[data-setting-key="${key}"]`)

async function type(text: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(search(), text)
    search().dispatchEvent(new Event('input', { bubbles: true }))
  })
}

async function press(key: string, init: KeyboardEventInit = {}, target: EventTarget = document.activeElement ?? window) {
  await act(async () => {
    target.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...init }))
  })
  await settle()
}

const registered = settingsSections.flatMap((section) => section.settingKeys.map((key) => [section.key, key] as [SettingsSectionKey, SettingsRowKey]))

describe('a deep link into Settings', () => {
  it.each(registered)('opens %s and shows the row %s: tinted, with its control focused', async (page, key) => {
    await render({ initialSection: page, initialRow: key })
    const target = row(key)
    expect(target, key).not.toBeNull()
    expect(target!.dataset.searchTarget).toBe('true')
    expect(target!.contains(document.activeElement)).toBe(true)
    // Its page is the one shown and marked in the navigation (Advanced opens for its pages).
    expect(container.querySelectorAll('.settings-nav-button.is-active')).toHaveLength(1)
  })

  it('takes the tint away after 3 s', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true })
    await render({ initialSection: 'display', initialRow: 'display.reduceMotion' })
    expect(row('display.reduceMotion')!.dataset.searchTarget).toBe('true')
    await act(async () => { vi.advanceTimersByTime(ROW_TINT_MS + 10) })
    expect(row('display.reduceMotion')!.dataset.searchTarget).toBeUndefined()
  })

  it('opens the Advanced navigation for its pages', async () => {
    await render({ initialSection: 'developer', initialRow: 'general.debug' })
    expect(container.querySelector('.settings-nav-disclosure')?.getAttribute('aria-expanded')).toBe('true')
    expect(container.querySelector('.settings-nav-button.is-active')?.textContent).toBe('Developer')
  })

  it('opens the provider and its closed Advanced section that hold the row', async () => {
    await render({ initialSection: 'models', initialRow: 'providers.wireApi' })
    const advanced = Array.from(container.querySelectorAll<HTMLButtonElement>('.settings-provider-editor button')).find((button) => button.textContent?.trim() === 'Advanced')
    expect(advanced?.getAttribute('aria-expanded')).toBe('true')
    expect(container.querySelector('.settings-provider-row.is-active')?.textContent).toContain('Custom')
    expect(row('providers.wireApi')!.contains(document.activeElement)).toBe(true)
  })

  it('shows the provider an intent names', async () => {
    await render({ initialSection: 'models', initialRow: 'providers.apiKey', intent: 'anthropic' })
    expect(container.querySelector('.settings-provider-row.is-active')?.textContent).toContain('Anthropic')
  })
})

describe('the settings search', () => {
  it('replaces the navigation with results; Enter opens the page, shows the row and keeps the query', async () => {
    await render()
    await type('zoom')
    expect(container.querySelector('nav.settings-nav-list')).toBeNull()
    const results = Array.from(container.querySelectorAll<HTMLElement>('[data-testid="settings-search-result"]'))
    expect(results[0].dataset.row).toBe('display.zoomLevel')
    expect(results[0].textContent).toContain('Appearance')
    expect(search().getAttribute('aria-activedescendant')).toBe(results[0].id)

    await press('Enter', {}, search())
    expect(container.querySelector('.settings-pane-header h2')?.textContent).toBe('Appearance')
    expect(row('display.zoomLevel')!.dataset.searchTarget).toBe('true')
    expect(row('display.zoomLevel')!.contains(document.activeElement)).toBe(true)
    expect(search().value).toBe('zoom')
  })

  it('moves through the results with the arrow keys', async () => {
    await render()
    await type('proxy')
    const ids = Array.from(container.querySelectorAll<HTMLElement>('[data-testid="settings-search-result"]')).map((item) => item.id)
    expect(ids.length).toBeGreaterThan(2)
    await press('ArrowDown', {}, search())
    await press('ArrowDown', {}, search())
    expect(search().getAttribute('aria-activedescendant')).toBe(ids[2])
    await press('ArrowUp', {}, search())
    expect(search().getAttribute('aria-activedescendant')).toBe(ids[1])
    await press('End', {}, search())
    expect(search().getAttribute('aria-activedescendant')).toBe(ids.at(-1))
  })

  it('says when nothing matches and clears the search', async () => {
    await render()
    await type('qqqq')
    const empty = container.querySelector('[data-testid="settings-search-empty"]')!
    expect(empty.textContent).toContain('No settings match “qqqq”')
    await act(async () => { Array.from(empty.querySelectorAll('button')).find((button) => button.textContent === 'Clear search')!.click() })
    expect(search().value).toBe('')
    expect(document.activeElement).toBe(search())
    expect(container.querySelector('nav.settings-nav-list')).not.toBeNull()
  })

  it('clears the search on the first Esc and closes Settings on the next', async () => {
    await render()
    await type('theme')
    await press('Escape', {}, search())
    expect(search().value).toBe('')
    expect(onClose).not.toHaveBeenCalled()
    await press('Escape', {}, search())
    expect(onClose).toHaveBeenCalledTimes(1)
  })

  it('also clears it first when the keyboard is elsewhere on the page', async () => {
    await render()
    await type('theme')
    container.querySelector<HTMLButtonElement>('.settings-back-button')!.focus()
    await press('Escape')
    expect(search().value).toBe('')
    expect(onClose).not.toHaveBeenCalled()
  })

  it('focuses the search on ⌘F and Ctrl+F', async () => {
    await render({ initialSection: 'display' })
    container.querySelector<HTMLButtonElement>('.settings-back-button')!.focus()
    await press('f', { metaKey: true })
    expect(document.activeElement).toBe(search())
    container.querySelector<HTMLButtonElement>('.settings-back-button')!.focus()
    await press('f', { ctrlKey: true })
    expect(document.activeElement).toBe(search())
  })

  it('does not take the keyboard when the person pressed elsewhere before the row was there', async () => {
    await render()
    await type('debug mode')
    // The Developer page reads its settings before it shows the row; a press comes first.
    await act(async () => {
      search().dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }))
      document.body.dispatchEvent(new Event('pointerdown', { bubbles: true }))
    })
    const back = container.querySelector<HTMLButtonElement>('.settings-back-button')!
    back.focus()
    await settle()
    expect(row('general.debug')!.dataset.searchTarget).toBe('true')
    expect(document.activeElement).toBe(back)
  })
})
