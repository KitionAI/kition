import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { settingsSections, type SettingsSectionKey } from './sections/sectionRegistry'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true
;(globalThis as any).__APP_VERSION__ = 'test'
;(globalThis as any).__APP_COMMIT__ = 'test'
;(globalThis as any).__APP_BUILD_IDENTITY__ = 'test'
;(globalThis as any).__APP_BUILD_AT__ = '2026-12-18T00:00:00.000Z'

vi.mock('@/features/account/components/KitionAccountPanel', () => ({
  KitionAccountPanel: () => <div data-testid="mock-account-panel">Account panel</div>,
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

/** Every `settingKey="…"` a row of a settings page is given in the source. */
const sources = import.meta.glob<string>(['./**/*.tsx', '!./**/*.spec.tsx'], { query: '?raw', import: 'default', eager: true })

function settingKeysInSource(): string[] {
  const keys: string[] = []
  for (const text of Object.values(sources)) {
    for (const match of text.matchAll(/settingKey="([^"]+)"/g)) keys.push(match[1])
  }
  return keys
}

describe('the settings registry', () => {
  it('gives every setting one row in all of Settings', () => {
    const registered = settingsSections.flatMap((section) => [...section.settingKeys])
    expect(new Set(registered).size).toBe(registered.length)

    const inSource = settingKeysInSource()
    const counts = new Map<string, number>()
    for (const key of inSource) counts.set(key, (counts.get(key) ?? 0) + 1)
    expect([...counts].filter(([, count]) => count > 1)).toEqual([])
    expect([...counts.keys()].sort()).toEqual([...registered].sort())
  })
})

describe('the settings page', () => {
  let container: HTMLDivElement
  let root: Root | null = null

  beforeEach(() => {
    container = document.createElement('div')
    document.body.appendChild(container)
  })

  afterEach(() => {
    act(() => root?.unmount())
    root = null
    container.remove()
  })

  async function render(section: SettingsSectionKey) {
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(DesktopSettingsPage, { initialSection: section }))
      for (let index = 0; index < 5; index += 1) await Promise.resolve()
    })
  }

  it.each(settingsSections.map((section) => section.key))('has no Save or Cancel bar on %s', async (section) => {
    await render(section)
    const page = container.querySelector('[role="dialog"]')!
    expect(page.querySelector('.settings-pane-header h2')).not.toBeNull()
    expect(page.querySelector('.settings-action-bar')).toBeNull()
    const labels = Array.from(page.querySelectorAll('button')).map((button) => button.textContent?.trim())
    expect(labels).not.toContain('Cancel')
    // Only a secret waits for Save, on its own row.
    for (const button of page.querySelectorAll('button')) {
      if (button.textContent?.trim() === 'Save') expect(button.closest('[data-row-kind="secret"]')).not.toBeNull()
    }
    // Every row a page shows for a setting is the one the registry gives that page.
    const pageKeys = new Set<string>(settingsSections.find((item) => item.key === section)!.settingKeys)
    for (const row of page.querySelectorAll<HTMLElement>('[data-setting-key]')) {
      expect(pageKeys.has(row.dataset.settingKey!)).toBe(true)
    }
  })
})
