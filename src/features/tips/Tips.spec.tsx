import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createDefaultDesktopSettings } from '@/services/desktopSettings'
import { emptyDesktopState, type DesktopUsageState } from '@/services/desktopState'

/** Settings › Notifications as stored (any window may change them), and the documents that keep versions. */
const policy = vi.hoisted(() => ({ showTips: true }))
const history = vi.hoisted(() => ({ versioned: new Set<string>() }))

vi.mock('@/services/desktopNotifications', () => ({
  refreshNotificationPolicy: async () => ({ systemNotifications: true, sound: true, showTips: policy.showTips }),
}))
vi.mock('@/features/history/public', () => ({ canShowDocumentHistory: (path: string) => history.versioned.has(path) }))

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

/** Stores `state` as another window would: at the next revision. */
function seed(state: DesktopUsageState) {
  const revision = Number(JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? '{}')?.revision ?? 0)
  window.localStorage.setItem(STORAGE_KEY, JSON.stringify({ ...state, revision: revision + 1 }))
}

function stored(): DesktopUsageState {
  const { revision: _revision, ...state } = JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? 'null')
  return state
}

/**
 * A desktop shell that keeps the state for every window, as the shell does (a compare-and-swap on
 * its revision). `holdUpdates(n)` holds the next changes until `n` of them came, then answers them
 * in order: windows that read the same revision store at once.
 */
function shellStore(initial: DesktopUsageState) {
  const file = { state: structuredClone(initial) as DesktopUsageState, revision: 1 }
  let held: { count: number; waiting: Array<() => void> } | null = null
  const swap = ({ expected_revision, state }: { expected_revision: number; state: DesktopUsageState }) => {
    if (expected_revision !== file.revision) return { written: false, state: structuredClone(file.state), revision: file.revision }
    file.state = structuredClone(state)
    file.revision += 1
    return { written: true, state: structuredClone(file.state), revision: file.revision }
  }
  const bridge = {
    ReadDesktopState: vi.fn(async () => ({ state: structuredClone(file.state), revision: file.revision })),
    UpdateDesktopState: vi.fn(async (request: { expected_revision: number; state: DesktopUsageState }) => {
      if (held) {
        const gate = held
        await new Promise<void>((resolve) => {
          gate.waiting.push(resolve)
          if (gate.waiting.length >= gate.count) {
            held = null
            gate.waiting.forEach((release) => release())
          }
        })
      }
      return swap(request)
    }),
  }
  window.kitionDesktop = bridge as never
  return {
    file,
    bridge,
    holdUpdates: (count: number) => {
      held = { count, waiting: [] }
    },
    /** Holds every change until the answered function is called. */
    pauseUpdates: () => {
      const gate = { count: Number.POSITIVE_INFINITY, waiting: [] as Array<() => void> }
      held = gate
      return () => {
        if (held === gate) held = null
        gate.waiting.forEach((release) => release())
      }
    },
  }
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
    else modules.proactive.noteProactiveMoment({ type: 'agentTurnEnded', clean: true, keptVersions: true })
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
  history.versioned = new Set(['reports/Q4.xlsx', 'reports/Q4.docx'])
})

afterEach(async () => {
  await unmount()
  delete (window as { kitionDesktop?: unknown }).kitionDesktop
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

  it('shows the AI-edit tip when an agent turn ends cleanly with its versions kept', async () => {
    seed(returning())
    await mount()
    act(() => modules.proactive.noteProactiveMoment({ type: 'agentTurnEnded', clean: true, keptVersions: true }))
    await flush()
    expect(card()?.textContent).toContain('Every AI change can be undone and compared in Version history.')
    expect(stored().tips.seen).toEqual(['aiHistory'])
  })

  it('shows no AI-edit tip after a turn whose changes keep no versions, or one that failed or stopped', async () => {
    seed(returning())
    await mount()
    // Nothing to undo or compare in Version history (no checkpoint, a new document, a preview).
    act(() => modules.proactive.noteProactiveMoment({ type: 'agentTurnEnded', clean: true, keptVersions: false }))
    await flush()
    act(() => modules.proactive.noteProactiveMoment({ type: 'agentTurnEnded', clean: false, keptVersions: true }))
    await flush()
    expect(card()).toBeNull()
    expect(stored().tips.seen).toEqual([])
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

  it('follows only the save of an office file that keeps versions', async () => {
    seed(returning())
    await mount()
    // A new document, or a file from outside the workspace: no history to point to.
    history.versioned = new Set()
    act(() => modules.proactive.noteProactiveMoment({ type: 'documentSaved', path: 'Untitled.docx' }))
    await flush()
    expect(card()).toBeNull()
    expect(stored().tips.seen).toEqual([])
    history.versioned = new Set(['reports/Q4.docx'])
    act(() => modules.proactive.noteProactiveMoment({ type: 'documentSaved', path: 'reports/Q4.docx' }))
    await flush()
    expect(card()?.textContent).toContain('The file keeps its format; Kition also keeps versions you can go back to.')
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

  it('reads Show tips again before it shows: another window turned it off meanwhile', async () => {
    seed(returning())
    await mount()
    modules.proactive.noteProactiveInput()
    await moment('editorOpened')
    expect(card()).toBeNull()
    // Turned off in another window while the tip waits for the end of typing.
    policy.showTips = false
    await act(async () => { vi.advanceTimersByTime(2000) })
    await flush()
    expect(card()).toBeNull()
    expect(stored().tips.seen).toEqual([])
  })

  it('closes a tip shown when Show tips was turned off in another window, once this one is back', async () => {
    seed(returning())
    await mount()
    await moment('editorOpened')
    expect(card()).not.toBeNull()
    policy.showTips = false
    act(() => { window.dispatchEvent(new Event('focus')) })
    await flush()
    expect(card()).toBeNull()
  })

  it('checks a moment that came while another was checked, rather than dropping it', async () => {
    seed(returning())
    history.versioned = new Set()
    await mount()
    act(() => {
      // An office file without versions: its check finds no tip...
      modules.proactive.noteProactiveMoment({ type: 'documentSaved', path: 'Untitled.docx' })
      // ...and an editor opens while it runs.
      modules.proactive.noteProactiveMoment({ type: 'editorOpened' })
    })
    await flush()
    expect(card()?.textContent).toContain('Commands from any editor')
  })

  it('keeps a stored tip until the moment is quiet again, when it turned busy while the tip was stored', async () => {
    const { file, pauseUpdates } = shellStore(returning())
    await mount()
    const resume = pauseUpdates()
    await moment('editorOpened')
    // While the tip is being stored, a dialog opens.
    const dialog = document.body.appendChild(document.createElement('div'))
    dialog.setAttribute('aria-modal', 'true')
    resume()
    await flush()
    expect(file.state.tips.seen).toEqual(['editorCommands'])
    expect(card()).toBeNull()
    dialog.remove()
    await act(async () => { vi.advanceTimersByTime(600) })
    await flush()
    expect(card()).not.toBeNull()
  })

  it('withdraws a waiting tip when another window’s tip of this run is read', async () => {
    const { file } = shellStore(returning())
    await mount()
    modules.proactive.noteProactiveInput()
    await moment('editorOpened')
    // Another window of this run shows its tip; this one reads it when it gets the focus back.
    const session = await modules.state.appSession()
    file.state = { ...file.state, tips: { seen: ['officeVersions'], shownInSession: session.id } }
    file.revision += 1
    await act(async () => { await modules.state.refreshDesktopState() })
    // Even if the stored state allowed it again, the request is gone.
    file.state = { ...file.state, tips: { seen: [] } }
    file.revision += 1
    await act(async () => { vi.advanceTimersByTime(2000) })
    await flush()
    expect(card()).toBeNull()
  })
})

describe('tips in two windows of one run', () => {
  it('of two windows storing the same tip at once, one shows it', async () => {
    const { file, holdUpdates } = shellStore(returning())
    await mount()
    const first = modules
    const firstRoot = root
    // A second window: its own page (modules) and its own root.
    root = null
    await mount()
    const second = modules
    holdUpdates(2)
    act(() => {
      first.proactive.noteProactiveMoment({ type: 'editorOpened' })
      second.proactive.noteProactiveMoment({ type: 'editorOpened' })
    })
    await flush()
    await flush()
    expect(document.querySelectorAll('[data-testid="tip-card"]')).toHaveLength(1)
    expect(file.state.tips.seen).toEqual(['editorCommands'])
    await act(async () => firstRoot!.unmount())
  })
})
