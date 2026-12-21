import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const menu = vi.hoisted(() => ({ handlers: new Set<(payload: { action?: string }) => void>() }))

vi.mock('@/services/desktop', () => ({ openExternalURL: vi.fn(async () => true) }))
vi.mock('@/services/desktopClient/runtime', () => ({
  registerDesktopMenuHandler: (handler: (payload: { action?: string }) => void) => {
    menu.handlers.add(handler)
    return () => menu.handlers.delete(handler)
  },
}))

import { openExternalURL } from '@/services/desktop'
import {
  emptyDesktopState,
  recordAgentTaskDone,
  recordDesktopActivity,
  recordSavedEdit,
  refreshDesktopState,
  type DesktopUsageState,
} from '@/services/desktopState'
import { StarPrompt, VALUE_MOMENT_WINDOW_MS } from './StarPrompt'
import { starKitionOnGitHub } from './public'

Object.assign(globalThis, {
  IS_REACT_ACT_ENVIRONMENT: true,
  __APP_VERSION__: 'test',
  __APP_COMMIT__: 'test',
  __APP_BUILD_IDENTITY__: 'test',
  __APP_BUILD_AT__: '2026-12-18T00:00:00.000Z',
})

const STORAGE_KEY = 'kition.desktop.state.v1'
const DAY = 24 * 60 * 60 * 1000
const REPOSITORY = 'https://github.com/KitionAI/kition'
/** The gate's time without typing before a quiet moment (1.2 s). */
const TYPING_QUIET_MS = 1200

// Each test starts later than the one before, so the proactive gate (one per page, as in the app)
// never sees a key pressed in an earlier test as recent.
let now = Date.parse('2026-12-20T10:00:00.000Z')
let version = 0
let root: Root | null = null
let container: HTMLElement | null = null

/**
 * Eight days of real use, one save short of the 20 saves (or past them, with `overrides`), by the
 * version that runs (no update).
 */
function used(overrides: Partial<DesktopUsageState> = {}): DesktopUsageState {
  return {
    ...emptyDesktopState(),
    firstLaunchAt: new Date(now - 8 * DAY).toISOString(),
    activeDays: 6,
    lastActiveDay: '2026-12-01',
    savedEdits: 19,
    lastRunVersion: `0.2.${version}`,
    ...overrides,
  }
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

/** A desktop shell that keeps the state as the shell does (a compare-and-swap on its revision). */
function shellStore(initial: DesktopUsageState) {
  const file = { state: structuredClone(initial) as DesktopUsageState, revision: 1 }
  const bridge = {
    ReadDesktopState: vi.fn(async () => ({ state: structuredClone(file.state), revision: file.revision })),
    UpdateDesktopState: vi.fn(async ({ expected_revision, state }: { expected_revision: number; state: DesktopUsageState }) => {
      if (expected_revision === file.revision) {
        file.state = structuredClone(state)
        file.revision += 1
        return { written: true, state: structuredClone(file.state), revision: file.revision }
      }
      return { written: false, state: structuredClone(file.state), revision: file.revision }
    }),
    DesktopSession: vi.fn(async () => ({ id: '1766220000000-7', startedAt: 1766220000000 })),
  }
  /** Another window stores its change. */
  const otherWindow = (change: (state: DesktopUsageState) => DesktopUsageState) => {
    file.state = change(structuredClone(file.state))
    file.revision += 1
  }
  window.kitionDesktop = bridge as never
  /** Holds the shell's answer to the first store of a state that `matches`, until the answered function is called. */
  const hold = (matches: (state: DesktopUsageState) => boolean) => {
    const update = bridge.UpdateDesktopState.getMockImplementation()!
    let release = () => undefined as void
    const released = new Promise<void>((resolve) => {
      release = resolve
    })
    let held = false
    bridge.UpdateDesktopState.mockImplementation(async (request) => {
      if (!held && matches(request.state)) {
        held = true
        await released
      }
      return update(request)
    })
    return release
  }
  return { file, bridge, otherWindow, hold }
}

/** A modal dialog: the moment is not quiet while it is open. */
function openModal() {
  const dialog = document.body.appendChild(document.createElement('div'))
  dialog.setAttribute('aria-modal', 'true')
  return dialog
}

async function flush() {
  for (let round = 0; round < 5; round += 1) await act(async () => { await Promise.resolve() })
}

/** Mounts the prompt as the shell does, for a version that ran last before (no update) unless `appVersion` is given. */
async function mount(appVersion = `0.2.${version}`) {
  container = document.body.appendChild(document.createElement('div'))
  root = createRoot(container)
  await act(async () => root!.render(createElement(StarPrompt, { appVersion })))
  await flush()
}

function card() {
  return document.querySelector<HTMLElement>('[data-testid="star-prompt"]')
}

function click(testId: string) {
  const button = document.querySelector<HTMLButtonElement>(`[data-testid="${testId}"]`)
  if (!button) throw new Error(`no ${testId}`)
  act(() => button.click())
}

async function save() {
  await act(async () => { await recordSavedEdit() })
  await flush()
}

function pressEscape(init: KeyboardEventInit = {}) {
  act(() => {
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true, ...init }))
  })
}

beforeEach(() => {
  now += 60 * DAY
  version += 1
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] })
  vi.setSystemTime(now)
  window.localStorage.clear()
})

afterEach(async () => {
  if (root) await act(async () => root!.unmount())
  container?.remove()
  root = null
  container = null
  document.body.innerHTML = ''
  delete (window as { kitionDesktop?: unknown }).kitionDesktop
  vi.mocked(openExternalURL).mockClear()
  vi.useRealTimers()
})

describe('the star prompt', () => {
  it('asks right after the save that reaches real use, once, in the bottom-right corner', async () => {
    const fetcher = vi.spyOn(globalThis, 'fetch')
    seed({ ...used(), lastRunVersion: `0.2.${version}` })
    await mount()

    // Activity alone is no value moment.
    await act(async () => { await recordDesktopActivity() })
    await flush()
    expect(card()).toBeNull()

    await save()
    const shown = card()
    expect(shown).not.toBeNull()
    expect(shown?.getAttribute('role')).toBe('complementary')
    expect(shown?.dataset.placement).toBe('bottom-end')
    expect(shown?.textContent).toContain('Enjoying Kition?')
    expect(shown?.textContent).toContain('Kition is open source. If it helped you today, a star on GitHub helps more people find it.')
    expect(document.querySelector('[data-testid="star-prompt-primary"]')?.textContent).toBe('Star on GitHub')
    expect(document.querySelector('[data-testid="star-prompt-secondary"]')?.textContent).toBe('Later')
    expect(document.querySelector('[data-testid="star-prompt-close"]')?.getAttribute('aria-label')).toBe('Close')

    await save()
    expect(document.querySelectorAll('[data-testid="star-prompt"]')).toHaveLength(1)
    expect(fetcher).not.toHaveBeenCalled()
  })

  it('asks after three clean agent tasks as well', async () => {
    seed(used({ savedEdits: 0, agentTasksDone: 2 }))
    await mount()
    await act(async () => { await recordAgentTaskDone() })
    await flush()
    expect(card()).not.toBeNull()
  })

  it('does not ask before 7 days and 5 active days', async () => {
    seed(used({ firstLaunchAt: new Date(now - 6 * DAY).toISOString(), savedEdits: 100 }))
    await mount()
    await save()
    expect(card()).toBeNull()

    // The save is the first activity of a new day: 3 active days become 4.
    seed(used({ activeDays: 3, savedEdits: 100 }))
    await save()
    expect(stored().activeDays).toBe(4)
    expect(card()).toBeNull()
  })

  it('Star on GitHub opens the repository in the system browser and never asks again', async () => {
    const fetcher = vi.spyOn(globalThis, 'fetch')
    seed(used())
    await mount()
    await save()
    click('star-prompt-primary')
    await flush()

    expect(vi.mocked(openExternalURL).mock.calls).toEqual([[REPOSITORY]])
    expect(card()).toBeNull()
    // The ask counted when the card showed; the star ends the prompt.
    expect(stored().starPrompt).toMatchObject({ completed: true, askedCount: 1 })

    // Past the cooldown, with far more than twice the use: only the answer keeps it away.
    vi.setSystemTime(now + 400 * DAY)
    seed({ ...stored(), savedEdits: 10_000, agentTasksDone: 1_000 })
    for (let saves = 0; saves < 3; saves += 1) await save()
    act(() => { vi.advanceTimersByTime(5_000) })
    expect(card()).toBeNull()
    expect(stored().starPrompt.askedCount).toBe(1)
    expect(fetcher).not.toHaveBeenCalled()
  })

  it.each([
    ['Later', () => click('star-prompt-secondary')],
    ['×', () => click('star-prompt-close')],
    ['Escape', () => pressEscape()],
  ])('%s closes the card; the ask, counted as it showed, doubled the thresholds and waits 14 days', async (_way, putOff) => {
    seed(used())
    await mount()
    await save()
    expect(card()).not.toBeNull()
    const asked = {
      completed: false,
      nextThreshold: 2,
      deferredUntil: new Date(now + 14 * DAY).toISOString(),
      askedCount: 1,
    }
    expect(stored().starPrompt).toEqual(asked)
    putOff()
    await flush()

    expect(card()).toBeNull()
    expect(openExternalURL).not.toHaveBeenCalled()
    expect(stored().starPrompt).toEqual(asked)
    await save()
    expect(card()).toBeNull()
  })

  it('counts a card the person ignores and quits on: it waits 14 days and twice the use', async () => {
    seed(used())
    await mount()
    await save()
    expect(card()).not.toBeNull()
    // Quit with the card open: no answer at all.
    await act(async () => root!.unmount())
    root = null
    expect(stored().starPrompt).toEqual({
      completed: false,
      nextThreshold: 2,
      deferredUntil: new Date(now + 14 * DAY).toISOString(),
      askedCount: 1,
    })

    // The next run: nothing in the cooldown, nor after it below the doubled use.
    await mount()
    seed({ ...stored(), savedEdits: 1_000 })
    await save()
    expect(card()).toBeNull()
    vi.setSystemTime(now + 15 * DAY)
    seed({ ...stored(), savedEdits: 38 })
    await save()
    expect(card()).toBeNull()
    await save()
    expect(card()).not.toBeNull()
    expect(stored().starPrompt).toMatchObject({ askedCount: 2, nextThreshold: 4 })
  })

  it('never asks again after three cards, answered or ignored', async () => {
    seed(used({ savedEdits: 10_000 }))
    for (let ask = 1; ask <= 3; ask += 1) {
      await mount()
      await save()
      expect(card()).not.toBeNull()
      await act(async () => root!.unmount())
      root = null
      vi.setSystemTime(Date.now() + 15 * DAY)
    }
    expect(stored().starPrompt).toMatchObject({ askedCount: 3, nextThreshold: 8, completed: false })
    await mount()
    vi.setSystemTime(Date.now() + 365 * DAY)
    await save()
    expect(card()).toBeNull()
  })

  it('does not show a second card for a save that was on its way when Later was pressed', async () => {
    const { file, hold } = shellStore(used())
    await mount()
    await save()
    expect(card()).not.toBeNull()
    // The next save is on its way: the shell has not answered it yet when Later is pressed.
    const release = hold((state) => state.savedEdits === 21)
    let saving: Promise<unknown> = Promise.resolve()
    act(() => {
      saving = recordSavedEdit()
    })
    await flush()
    expect(file.state.savedEdits).toBe(20)
    click('star-prompt-secondary')
    release()
    await act(async () => { await saving })
    await flush()
    act(() => { vi.advanceTimersByTime(5_000) })
    await flush()
    expect(card()).toBeNull()
    expect(file.state.starPrompt).toMatchObject({ askedCount: 1, nextThreshold: 2 })
    expect(file.state.savedEdits).toBe(21)
  })

  it('shows the card only once the ask is stored: a store that fails shows nothing', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const { bridge, file } = shellStore(used())
    bridge.UpdateDesktopState.mockImplementation(async ({ state }) => {
      if (state.starPrompt.askedCount > 0) throw new Error('disk full')
      file.state = structuredClone(state)
      file.revision += 1
      return { written: true, state: structuredClone(file.state), revision: file.revision }
    })
    await mount()
    await save()
    act(() => { vi.advanceTimersByTime(5_000) })
    await flush()
    expect(card()).toBeNull()
    expect(file.state.starPrompt.askedCount).toBe(0)
    expect(warn).toHaveBeenCalledWith('[proactive] surface star-prompt could not be reserved', expect.any(Error))
    warn.mockRestore()
  })

  it('does not end the prompt when the page could not open', async () => {
    vi.mocked(openExternalURL).mockRejectedValueOnce(new Error('no browser'))
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    seed(used())
    await mount()
    await save()
    click('star-prompt-primary')
    await flush()
    expect(card()).toBeNull()
    expect(stored().starPrompt).toMatchObject({ completed: false, askedCount: 1 })
    expect(warn).toHaveBeenCalledWith('[star-prompt] could not open the page', expect.any(Error))
    warn.mockRestore()
  })

  it('leaves Escape to whatever took it first, and to an input method', async () => {
    seed(used())
    await mount()
    await save()
    const takeEscape = (event: KeyboardEvent) => event.preventDefault()
    window.addEventListener('keydown', takeEscape, { capture: true })
    pressEscape()
    window.removeEventListener('keydown', takeEscape, { capture: true })
    pressEscape({ isComposing: true })
    await flush()
    expect(card()).not.toBeNull()
    // Counted as it showed, and nothing more.
    expect(stored().starPrompt.askedCount).toBe(1)
  })

  it('stops for good after the third ask', async () => {
    seed(used({ savedEdits: 10_000 }))
    await mount()
    for (let ask = 1; ask <= 3; ask += 1) {
      await save()
      expect(card()).not.toBeNull()
      click('star-prompt-secondary')
      await flush()
      vi.setSystemTime(Date.now() + 15 * DAY)
    }
    expect(stored().starPrompt).toMatchObject({ askedCount: 3, nextThreshold: 8, completed: false })
    vi.setSystemTime(Date.now() + 365 * DAY)
    await save()
    expect(card()).toBeNull()
  })

  it('takes the Help menu’s Star Kition on GitHub as an answer, and the card goes', async () => {
    const { file, otherWindow } = shellStore(used())
    await mount()
    await save()
    expect(card()).not.toBeNull()
    // The shell stored the answer itself, then told this window.
    otherWindow((state) => ({ ...state, starPrompt: { ...state.starPrompt, completed: true } }))
    const answered = file.revision
    await act(async () => {
      for (const handler of menu.handlers) handler({ action: 'community.github' })
    })
    await flush()
    expect(card()).toBeNull()
    // Read, not stored a second time; the menu opened the page itself.
    expect(file.revision).toBe(answered)
    expect(openExternalURL).not.toHaveBeenCalled()

    // Past the cooldown, with far more than twice the use: only the answer keeps it away.
    vi.setSystemTime(now + 400 * DAY)
    otherWindow((state) => ({ ...state, savedEdits: 10_000 }))
    await save()
    act(() => { vi.advanceTimersByTime(5_000) })
    await flush()
    expect(card()).toBeNull()
    expect(file.state.starPrompt).toMatchObject({ completed: true, askedCount: 1 })
  })

  it('keeps an answer it could not store and stores it at the next change, asking nothing meanwhile', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const { bridge, file } = shellStore(used())
    const update = bridge.UpdateDesktopState.getMockImplementation()!
    let failures = 1
    bridge.UpdateDesktopState.mockImplementation(async (request) => {
      if (request.state.starPrompt.completed && failures > 0) {
        failures -= 1
        throw new Error('the state file is locked')
      }
      return update(request)
    })
    await mount()
    // Settings › About's Star on GitHub: the page opened, the answer could not be stored.
    await act(async () => { await starKitionOnGitHub() })
    expect(file.state.starPrompt.completed).toBe(false)
    expect(warn).toHaveBeenCalledWith('[star-prompt] could not store the answer; it is tried again at the next change', expect.any(Error))

    // The save that reaches real use: the answer is stored, and nothing asks.
    await save()
    act(() => { vi.advanceTimersByTime(5_000) })
    await flush()
    expect(card()).toBeNull()
    expect(file.state.starPrompt).toMatchObject({ completed: true, askedCount: 0 })
    expect(file.state.savedEdits).toBe(20)
    warn.mockRestore()
  })

  it('stores the Help menu’s answer when the shell could not', async () => {
    seed(used())
    await mount()
    await act(async () => {
      for (const handler of menu.handlers) handler({ action: 'community.github' })
    })
    await flush()
    expect(stored().starPrompt.completed).toBe(true)
    seed({ ...stored(), savedEdits: 10_000 })
    await save()
    expect(card()).toBeNull()
  })
})

describe('when the star prompt shows', () => {
  it('waits for a quiet moment: no modal dialog, no typing', async () => {
    seed(used())
    await mount()
    const dialog = openModal()
    await save()
    expect(card()).toBeNull()
    act(() => { vi.advanceTimersByTime(2_000) })
    expect(card()).toBeNull()

    dialog.remove()
    act(() => { window.dispatchEvent(new KeyboardEvent('keydown', { key: 'a' })) })
    act(() => { vi.advanceTimersByTime(TYPING_QUIET_MS - 100) })
    expect(card()).toBeNull()
    act(() => { vi.advanceTimersByTime(600) })
    // The gate gave it the place; the ask is stored, then the card shows.
    await flush()
    expect(card()).not.toBeNull()
  })

  it('asks right after the value moment or not at all', async () => {
    seed(used())
    await mount()
    const dialog = openModal()
    await save()
    act(() => { vi.advanceTimersByTime(VALUE_MOMENT_WINDOW_MS) })
    await flush()
    expect(card()).toBeNull()
    dialog.remove()
    act(() => { vi.advanceTimersByTime(5_000) })
    await flush()
    expect(card()).toBeNull()
    expect(stored().starPrompt.askedCount).toBe(0)

    // The next value moment asks again.
    await save()
    expect(card()).not.toBeNull()
  })

  it('never shows once its value moment passed, even with its ask stored, and gives the ask back', async () => {
    const { file, hold } = shellStore(used())
    const release = hold((state) => state.starPrompt.askedCount === 1)
    await mount()
    await save()
    // A modal dialog opens while the ask is being stored.
    const dialog = openModal()
    release()
    await flush()
    expect(file.state.starPrompt.askedCount).toBe(1)
    for (let second = 0; second < 300; second += 1) act(() => { vi.advanceTimersByTime(1_000) })
    await flush()
    expect(card()).toBeNull()
    // Five minutes later the dialog closes: the card does not come out of context.
    dialog.remove()
    act(() => { vi.advanceTimersByTime(5_000) })
    await flush()
    expect(card()).toBeNull()
    expect(file.state.starPrompt).toEqual({ completed: false, nextThreshold: 1, deferredUntil: null, askedCount: 0 })

    // The next value moment asks again.
    await save()
    expect(card()).not.toBeNull()
  })

  it('reads the state again before a card that waited shows: an answer stored meanwhile shows nothing', async () => {
    const { file, hold, otherWindow } = shellStore(used())
    const release = hold((state) => state.starPrompt.askedCount === 1)
    await mount()
    await save()
    const dialog = openModal()
    release()
    await flush()
    expect(file.state.starPrompt.askedCount).toBe(1)
    // While it waits for a quiet moment, another window's Settings › About answers the prompt.
    otherWindow((state) => ({ ...state, starPrompt: { ...state.starPrompt, completed: true } }))
    dialog.remove()
    act(() => { vi.advanceTimersByTime(1_000) })
    await flush()
    expect(card()).toBeNull()
    expect(file.state.starPrompt).toMatchObject({ completed: true, askedCount: 1 })
  })

  it('never shows in the first session after an update', async () => {
    seed({ ...used({ savedEdits: 100 }), lastRunVersion: '0.1.9' })
    await mount('0.2.0-update')
    await save()
    act(() => { vi.advanceTimersByTime(5_000) })
    expect(card()).toBeNull()
    expect(stored().lastRunVersion).toBe('0.2.0-update')
  })
})

describe('the star prompt and other windows', () => {
  it('does not show when another window asked before this one stored its ask', async () => {
    const { file, otherWindow } = shellStore(used())
    await mount()
    const dialog = openModal()
    await save()
    // Another window showed its card meanwhile; this one learns it only when it reads again.
    otherWindow((state) => ({
      ...state,
      starPrompt: { ...state.starPrompt, askedCount: 1, nextThreshold: 2, deferredUntil: new Date(now + 14 * DAY).toISOString() },
    }))
    dialog.remove()
    act(() => { vi.advanceTimersByTime(1_000) })
    await flush()
    expect(card()).toBeNull()
    expect(file.state.starPrompt.askedCount).toBe(1)
  })

  it('withdraws a request still waiting when another window’s ask is read', async () => {
    const { otherWindow } = shellStore(used())
    await mount()
    const dialog = openModal()
    await save()
    otherWindow((state) => ({
      ...state,
      starPrompt: { ...state.starPrompt, askedCount: 1, nextThreshold: 2, deferredUntil: new Date(now + 14 * DAY).toISOString() },
    }))
    // This window gets the focus back (`watchDesktopState`), and reads the state again.
    await act(async () => { await refreshDesktopState() })
    // Taken out of the gate: once the moment is quiet, nothing shows.
    otherWindow((state) => ({ ...state, starPrompt: { ...state.starPrompt, askedCount: 0, deferredUntil: null, nextThreshold: 1 } }))
    dialog.remove()
    act(() => { vi.advanceTimersByTime(1_000) })
    await flush()
    expect(card()).toBeNull()
  })

  it('closes its card when another window’s answer is read', async () => {
    const { otherWindow } = shellStore(used())
    await mount()
    await save()
    expect(card()).not.toBeNull()
    otherWindow((state) => ({ ...state, starPrompt: { ...state.starPrompt, completed: true } }))
    await act(async () => { await refreshDesktopState() })
    await flush()
    expect(card()).toBeNull()
  })

  it('of two windows asking at once, one shows the card', async () => {
    const { file, bridge, otherWindow } = shellStore(used())
    const update = bridge.UpdateDesktopState.getMockImplementation()!
    // The other window stores its ask between this window's read and its store.
    let first = true
    bridge.UpdateDesktopState.mockImplementation(async (request) => {
      if (first && request.state.starPrompt.askedCount === 1) {
        first = false
        otherWindow((state) => ({
          ...state,
          starPrompt: { ...state.starPrompt, askedCount: 1, nextThreshold: 2, deferredUntil: new Date(now + 14 * DAY).toISOString() },
        }))
      }
      return update(request)
    })
    await mount()
    await save()
    act(() => { vi.advanceTimersByTime(1_000) })
    await flush()
    expect(card()).toBeNull()
    expect(file.state.starPrompt).toMatchObject({ askedCount: 1, nextThreshold: 2 })
  })

  it('keeps a waiting request in context while value moments go on', async () => {
    shellStore(used())
    await mount()
    const dialog = openModal()
    await save()
    act(() => { vi.advanceTimersByTime(VALUE_MOMENT_WINDOW_MS - 10_000) })
    await save()
    act(() => { vi.advanceTimersByTime(VALUE_MOMENT_WINDOW_MS - 10_000) })
    // 40 s after the first save, 20 s after the second: still in context.
    dialog.remove()
    act(() => { vi.advanceTimersByTime(1_000) })
    await flush()
    expect(card()).not.toBeNull()
  })
})
