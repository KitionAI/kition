import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createDefaultDesktopSettings } from '@/services/desktopSettings'
import { emptyDesktopState, type DesktopUsageState } from '@/services/desktopState'

const policy = vi.hoisted(() => ({ showTips: true }))

vi.mock('@/services/desktopNotifications', () => ({
  ensureNotificationPolicyLoaded: async () => ({ systemNotifications: true, sound: true, showTips: policy.showTips }),
}))

Object.assign(globalThis, {
  IS_REACT_ACT_ENVIRONMENT: true,
  __APP_VERSION__: 'test',
  __APP_COMMIT__: 'test',
  __APP_BUILD_IDENTITY__: 'test',
  __APP_BUILD_AT__: '2026-12-18T00:00:00.000Z',
})

const STORAGE_KEY = 'kition.desktop.state.v1'

type Modules = {
  tips: typeof import('./public')
  state: typeof import('@/services/desktopState')
  proactive: typeof import('@/features/proactive/public')
  rules: typeof import('./Tips')
}

let modules: Modules
let root: Root | null = null

/** A person who first ran Kition before this session (this test's page load). */
function returning(overrides: Partial<DesktopUsageState> = {}): DesktopUsageState {
  return { ...emptyDesktopState(), firstLaunchAt: new Date(performance.timeOrigin - 3 * 24 * 3600_000).toISOString(), activeDays: 3, ...overrides }
}

function seed(state: DesktopUsageState) {
  window.localStorage.setItem(STORAGE_KEY, JSON.stringify(state))
}

function stored(): DesktopUsageState {
  return JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? 'null')
}

async function flush() {
  for (let round = 0; round < 6; round += 1) await act(async () => { await Promise.resolve() })
}

/** Mounts the tips as the shell does, in a new page (fresh modules: one gate per page) of the same run. */
async function mount() {
  vi.resetModules()
  modules = {
    tips: await import('./public'),
    state: await import('@/services/desktopState'),
    proactive: await import('@/features/proactive/public'),
    rules: await import('./Tips'),
  }
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root!.render(createElement(modules.tips.Tips)))
  await flush()
}

/** A moment a tip follows, as the place it happens tells it. */
async function moment(name: 'editorOpened' | 'aiEditDone' | 'officeFileSaved') {
  act(() => {
    if (name === 'editorOpened') modules.proactive.noteProactiveMoment({ type: 'editorOpened' })
    else if (name === 'officeFileSaved') modules.proactive.noteProactiveMoment({ type: 'documentSaved', path: 'reports/Q4.xlsx' })
    else {
      modules.proactive.noteProactiveMoment({ type: 'agentDocumentEdit' })
      modules.proactive.noteProactiveMoment({ type: 'agentTurnEnded', clean: true, editedDocuments: false })
    }
  })
  await flush()
}

function card() {
  return document.querySelector<HTMLElement>('[data-testid="tip-card"]')
}

async function unmount() {
  if (root) await act(async () => root!.unmount())
  root = null
  document.body.innerHTML = ''
}

/** Quits the app: the next mount is a new run (the web preview keeps the run in sessionStorage). */
async function quit() {
  await unmount()
  window.sessionStorage.clear()
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] })
  vi.setSystemTime(performance.timeOrigin + 60_000)
  window.localStorage.clear()
  window.sessionStorage.clear()
  policy.showTips = true
})

afterEach(async () => {
  await unmount()
  vi.useRealTimers()
})

describe('tips', () => {
  it('shows the editor tip when an editor opens, once, in the bottom-right corner', async () => {
    seed(returning())
    await mount()
    await moment('editorOpened')

    const shown = card()
    expect(shown).not.toBeNull()
    expect(shown?.dataset.placement).toBe('bottom-end')
    expect(shown?.textContent).toContain('Commands from any editor')
    expect(shown?.textContent).toMatch(/Press (⌘\.|Ctrl\+\.) in any editor to open Kition's command palette/)
    expect(stored().tips.seen).toEqual(['editorCommands'])

    act(() => document.querySelector<HTMLButtonElement>('[data-testid="tip-card-primary"]')!.click())
    expect(card()).toBeNull()

    // A later session: this tip never shows again.
    await quit()
    await mount()
    await moment('editorOpened')
    expect(card()).toBeNull()
  })

  it('shows at most one tip per session', async () => {
    seed(returning())
    await mount()
    await moment('editorOpened')
    expect(card()).not.toBeNull()
    act(() => document.querySelector<HTMLButtonElement>('[data-testid="tip-card-close"]')!.click())

    await moment('aiEditDone')
    expect(card()).toBeNull()
    expect(stored().tips.seen).toEqual(['editorCommands'])

    // The next session shows the next tip.
    await quit()
    await mount()
    await moment('aiEditDone')
    expect(card()?.textContent).toContain('Every AI change can be undone and compared in Version history.')
    expect(stored().tips.seen).toEqual(['editorCommands', 'aiHistory'])
  })

  it('shows no second tip in a reload, or another window, of the same run', async () => {
    seed(returning())
    await mount()
    await moment('editorOpened')
    expect(card()).not.toBeNull()
    expect(stored().tips.shownInSession).toEqual(expect.any(String))

    // Reload: the run goes on.
    await unmount()
    await mount()
    await moment('aiEditDone')
    await moment('officeFileSaved')
    expect(card()).toBeNull()
    expect(stored().tips.seen).toEqual(['editorCommands'])
  })

  it('shows the AI-edit tip when the agent turn that edited a document ends cleanly', async () => {
    seed(returning())
    await mount()
    // An agent edits an open document; the turn is still running.
    act(() => modules.proactive.noteProactiveMoment({ type: 'agentDocumentEdit' }))
    await flush()
    expect(card()).toBeNull()
    act(() => modules.proactive.noteProactiveMoment({ type: 'agentTurnEnded', clean: true, editedDocuments: false }))
    await flush()
    expect(card()?.textContent).toContain('Every AI change can be undone and compared in Version history.')
    expect(stored().tips.seen).toEqual(['aiHistory'])
  })

  it('shows no AI-edit tip after a turn that edited nothing, or one that failed', async () => {
    seed(returning())
    await mount()
    act(() => modules.proactive.noteProactiveMoment({ type: 'agentTurnEnded', clean: true, editedDocuments: false }))
    await flush()
    expect(card()).toBeNull()
    // A failed turn that wrote a document, then one that edited nothing: no tip either.
    act(() => modules.proactive.noteProactiveMoment({ type: 'agentDocumentEdit' }))
    act(() => modules.proactive.noteProactiveMoment({ type: 'agentTurnEnded', clean: false, editedDocuments: true }))
    await flush()
    act(() => modules.proactive.noteProactiveMoment({ type: 'agentTurnEnded', clean: true, editedDocuments: false }))
    await flush()
    expect(card()).toBeNull()
    // A turn whose tools wrote a document and ended cleanly.
    act(() => modules.proactive.noteProactiveMoment({ type: 'agentTurnEnded', clean: true, editedDocuments: true }))
    await flush()
    expect(card()).not.toBeNull()
  })

  it('shows none in the first session', async () => {
    await mount()
    await act(async () => { await modules.state.recordDesktopActivity() })
    await moment('editorOpened')
    expect(card()).toBeNull()
    expect(stored().tips.seen).toEqual([])
  })

  it('skips a tip about a feature the person already used', async () => {
    seed(returning())
    await mount()
    await act(async () => { await modules.state.recordFeatureUsed('history') })
    await moment('officeFileSaved')
    expect(card()).toBeNull()
    await moment('aiEditDone')
    expect(card()).toBeNull()
    expect(stored().tips).toEqual({ seen: [], featuresUsed: ['history'] })
  })

  it('closes a tip when the person uses its feature', async () => {
    seed(returning())
    await mount()
    await moment('editorOpened')
    expect(card()).not.toBeNull()
    await act(async () => { await modules.state.recordFeatureUsed('commandPalette') })
    expect(card()).toBeNull()
  })

  it('follows an office file\'s save, not another file\'s', async () => {
    seed(returning())
    await mount()
    act(() => modules.proactive.noteProactiveMoment({ type: 'documentSaved', path: 'notes/plan.md' }))
    await flush()
    expect(card()).toBeNull()
    act(() => modules.proactive.noteProactiveMoment({ type: 'documentSaved', path: 'reports/Q4.docx' }))
    await flush()
    expect(card()?.textContent).toContain('The file keeps its format; Kition also keeps versions you can go back to.')
  })

  it('shows none with Show tips off, and closes one when it is turned off', async () => {
    seed(returning())
    policy.showTips = false
    await mount()
    await moment('editorOpened')
    expect(card()).toBeNull()

    policy.showTips = true
    await moment('editorOpened')
    expect(card()).not.toBeNull()
    const settings = createDefaultDesktopSettings()
    act(() => {
      window.dispatchEvent(new CustomEvent('desktop-settings-updated', { detail: { ...settings, notifications: { ...settings.notifications, showTips: false } } }))
    })
    expect(card()).toBeNull()
  })

  it('waits for a quiet moment, and gives up when its moment has passed', async () => {
    seed(returning())
    await mount()
    modules.proactive.noteProactiveInput()
    await moment('editorOpened')
    expect(card()).toBeNull()
    // The person stops typing within the moment's window: the tip shows.
    await act(async () => { vi.advanceTimersByTime(2000) })
    expect(card()).not.toBeNull()
    await unmount()

    // Another session, where the person types on until the moment has passed: no tip.
    await quit()
    seed(returning())
    await mount()
    modules.proactive.noteProactiveInput()
    await moment('aiEditDone')
    for (let ms = 0; ms <= modules.rules.TIP_MOMENT_WINDOW_MS; ms += 1000) {
      modules.proactive.noteProactiveInput()
      await act(async () => { vi.advanceTimersByTime(1000) })
    }
    await act(async () => { vi.advanceTimersByTime(5000) })
    expect(card()).toBeNull()
    expect(stored().tips.seen).toEqual([])
  })
})
