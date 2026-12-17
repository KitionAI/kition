import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({
  applyDesktopAppearance: vi.fn(),
  dispatchOnQuit: vi.fn(),
  dispatchSessionStarted: vi.fn().mockResolvedValue(true),
  ensureNotificationPolicyLoaded: vi.fn().mockResolvedValue({}),
  isDesktopRuntime: vi.fn().mockReturnValue(false),
  setAutoCheckUpdates: vi.fn().mockResolvedValue(undefined),
  setBetaChannel: vi.fn().mockResolvedValue(undefined),
  setShareUsageStats: vi.fn().mockResolvedValue(undefined),
  setCurrentLocale: vi.fn(),
  subscribeDesktopSettingsUpdated: vi.fn().mockReturnValue(() => {}),
}))

vi.mock('@/services/desktopSettings', () => ({
  applyDesktopAppearance: mocks.applyDesktopAppearance,
  loadDesktopSettings: vi.fn().mockResolvedValue({
    general: {
      theme: 'dark',
      language: 'en-US',
      updateBetaChannel: false,
      autoCheckUpdates: true,
    },
  }),
  subscribeDesktopSettingsUpdated: mocks.subscribeDesktopSettingsUpdated,
}))
vi.mock('@/services/desktopNotifications', () => ({
  dispatchOnQuit: mocks.dispatchOnQuit,
  dispatchSessionStarted: mocks.dispatchSessionStarted,
  ensureNotificationPolicyLoaded: mocks.ensureNotificationPolicyLoaded,
}))
vi.mock('@/services/desktopUpdates', () => ({
  setAutoCheckUpdates: mocks.setAutoCheckUpdates,
  setBetaChannel: mocks.setBetaChannel,
  setShareUsageStats: mocks.setShareUsageStats,
}))
vi.mock('@/services/desktop', () => ({
  isDesktopRuntime: mocks.isDesktopRuntime,
}))
vi.mock('@/i18n', () => ({ setCurrentLocale: mocks.setCurrentLocale }))
vi.mock('./Shell', () => ({ AppShell: () => <div data-testid="app-shell" /> }))

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true
;(globalThis as any).__APP_VERSION__ = 'test'
;(globalThis as any).__APP_BUILD_IDENTITY__ = 'dev'
;(globalThis as any).__APP_WEB_PREVIEW__ = false

let container: HTMLDivElement
let root: Root | null = null

beforeEach(() => {
  vi.clearAllMocks()
  mocks.dispatchSessionStarted.mockResolvedValue(true)
  mocks.ensureNotificationPolicyLoaded.mockResolvedValue({})
  mocks.isDesktopRuntime.mockReturnValue(false)
  mocks.setAutoCheckUpdates.mockResolvedValue(undefined)
  mocks.setBetaChannel.mockResolvedValue(undefined)
  mocks.setShareUsageStats.mockResolvedValue(undefined)
  mocks.subscribeDesktopSettingsUpdated.mockReturnValue(() => {})
  container = document.createElement('div')
  document.body.appendChild(container)
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  container.remove()
})

async function renderApp() {
  const { App } = await import('./App')
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(App))
    await Promise.resolve()
    await Promise.resolve()
  })
}

describe('App desktop-only lifecycle', () => {
  it('does not call desktop notification or Hook lifecycle APIs in web preview', async () => {
    await renderApp()

    expect(mocks.ensureNotificationPolicyLoaded).not.toHaveBeenCalled()
    expect(mocks.dispatchSessionStarted).not.toHaveBeenCalled()
    window.dispatchEvent(new Event('beforeunload'))
    expect(mocks.dispatchOnQuit).not.toHaveBeenCalled()
  })

  it('loads notification policy and dispatches lifecycle Hooks in desktop', async () => {
    mocks.isDesktopRuntime.mockReturnValue(true)
    await renderApp()

    expect(mocks.ensureNotificationPolicyLoaded).toHaveBeenCalledTimes(1)
    await act(async () => {
      await Promise.resolve()
    })
    expect(mocks.dispatchSessionStarted).toHaveBeenCalledTimes(1)

    window.dispatchEvent(new Event('beforeunload'))
    expect(mocks.dispatchOnQuit).toHaveBeenCalledTimes(1)
  })

  it('tells the desktop whether usage statistics may be shared, at launch and after each save', async () => {
    await renderApp()
    expect(mocks.setShareUsageStats).toHaveBeenCalledWith(true)

    const onSaved = mocks.subscribeDesktopSettingsUpdated.mock.calls[0][0]
    act(() => onSaved({ general: { theme: 'dark', language: 'en-US', shareUsageStats: false } }))
    expect(mocks.setShareUsageStats).toHaveBeenLastCalledWith(false)
  })
})
