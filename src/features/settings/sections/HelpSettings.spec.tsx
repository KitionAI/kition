import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/features/support/public', () => ({ SupportAndTrustSettings: () => null }))
vi.mock('@/features/updates/public', () => ({ useUpdateState: () => null }))
vi.mock('@/features/settings/sections/OpenSourceLicenses', () => ({ OpenSourceLicenses: () => null }))
vi.mock('@/services/desktop', () => ({ openExternalURL: vi.fn() }))
const notices = vi.hoisted(() => [] as string[])
vi.mock('@/lib/notify', () => ({ notify: { info: (title: string) => void notices.push(title) } }))

import { onChecklistGo } from '@/features/checklist/public'
import { setSettingsLeaveGuard } from '@/features/settings/openSettings'
import { HelpSettings } from './HelpSettings'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true
Object.assign(globalThis, { __APP_VERSION__: 'test', __APP_COMMIT__: 'test', __APP_BUILD_IDENTITY__: 'dev', __APP_BUILD_AT__: '' })

const STORAGE_KEY = 'kition.desktop.state.v1'
const stored = () => JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? '{}')

let container: HTMLDivElement
let root: Root | null = null
const byTestId = <T extends HTMLElement>(id: string) => container.querySelector<T>(`[data-testid="${id}"]`)

beforeEach(async () => {
  window.localStorage.setItem(STORAGE_KEY, JSON.stringify({ onboarding: { checklist: { openFile: '2026-12-20T09:00:00.000Z' } } }))
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(HelpSettings))
  })
  await act(async () => new Promise((resolve) => setTimeout(resolve, 0)))
})

afterEach(async () => {
  delete (window as { kitionDesktop?: unknown }).kitionDesktop
  await act(async () => root?.unmount())
  root = null
  container.remove()
  window.localStorage.clear()
})

describe('Settings › Help & feedback: the Getting Started checklist', () => {
  it('shows every item, done or with the way there, and the progress', () => {
    expect(container.textContent).toContain('Checklist: 1 of 6 done')
    expect(byTestId('help-checklist-done-openFile')?.textContent).toContain('Done')
    expect(byTestId('help-checklist-go-openFile')).toBeNull()
    for (const item of ['editAndSave', 'commandPalette', 'agentChange', 'history', 'secondKind']) {
      expect(byTestId(`help-checklist-go-${item}`), item).not.toBeNull()
    }
  })

  it('takes the person where an item is done', async () => {
    const asked: string[] = []
    const stop = onChecklistGo((item) => {
      asked.push(item)
      return true
    })
    await act(async () => byTestId('help-checklist-go-commandPalette')?.click())
    stop()
    expect(asked).toEqual(['commandPalette'])
    expect(notices).toEqual([])
  })

  it('says to open a workspace first when no workspace is open to take the person there', async () => {
    notices.length = 0
    await act(async () => byTestId('help-checklist-go-history')?.click())
    expect(notices).toEqual(['Open a workspace first'])
  })

  it('hides the checklist from the workspace home and shows it again, keeping what is done', async () => {
    const toggle = byTestId<HTMLButtonElement>('help-checklist-on-home')!
    expect(toggle.getAttribute('aria-checked')).toBe('true')
    await act(async () => toggle.click())
    await vi.waitFor(() => expect(stored().onboarding.checklistHiddenAt).toEqual(expect.any(String)))
    await vi.waitFor(() => expect(byTestId('help-checklist-on-home')?.getAttribute('aria-checked')).toBe('false'))
    await act(async () => byTestId('help-checklist-on-home')?.click())
    await vi.waitFor(() => expect(stored().onboarding.checklistHiddenAt).toBeUndefined())
    expect(stored().onboarding.checklist).toEqual({ openFile: '2026-12-20T09:00:00.000Z' })
  })

  it('leaves Settings as Back does before it takes the person there: nothing until the person may leave', async () => {
    const held: Array<() => void> = []
    const withdraw = setSettingsLeaveGuard((leave) => void held.push(leave))
    const asked: string[] = []
    const stop = onChecklistGo((item) => {
      asked.push(item)
      return true
    })
    try {
      await act(async () => byTestId('help-checklist-go-history')?.click())
      expect(asked).toEqual([])
      await act(async () => held.splice(0).forEach((leave) => leave()))
      expect(asked).toEqual(['history'])
    } finally {
      stop()
      withdraw()
    }
  })

  it('shows "Show on the workspace home" as the row of its setting, which the settings search and links reveal', () => {
    expect(container.querySelector('[data-setting-key="help.checklistOnHome"] [data-testid="help-checklist-on-home"]')).not.toBeNull()
  })

  it('says so on the row when showing or hiding the checklist could not be stored', async () => {
    window.kitionDesktop = {
      ReadDesktopState: async () => ({ state: stored(), revision: 1 }),
      UpdateDesktopState: async () => {
        throw new Error('disk full')
      },
    } as never
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    await act(async () => byTestId('help-checklist-on-home')?.click())
    const row = () => container.querySelector('[data-setting-key="help.checklistOnHome"]')
    await vi.waitFor(() => expect(row()?.querySelector('[role="alert"]')?.textContent).toBe('Failed to save settings'))
    expect(byTestId('help-checklist-on-home')?.getAttribute('aria-checked')).toBe('true')
  })
})
