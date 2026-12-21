import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const menu = vi.hoisted(() => ({ handlers: new Set<(payload: { action?: string }) => void>() }))

vi.mock('@/services/desktop', () => ({ openExternalURL: vi.fn(async () => undefined) }))
vi.mock('@/services/desktopClient/runtime', () => ({
  registerDesktopMenuHandler: (handler: (payload: { action?: string }) => void) => {
    menu.handlers.add(handler)
    return () => menu.handlers.delete(handler)
  },
}))
vi.mock('@/features/support/public', () => ({ SupportAndTrustSettings: () => null }))
vi.mock('@/features/updates/public', () => ({ useUpdateState: () => ({ phase: 'unsupported' }) }))

import { AboutSettings } from '@/features/settings/sections/AboutSettings'
import { openExternalURL } from '@/services/desktop'
import { emptyDesktopState, recordAgentTaskDone, recordDesktopActivity, recordSavedEdit, type DesktopUsageState } from '@/services/desktopState'
import { TYPING_QUIET_MS } from '@/features/proactive/proactiveGate'
import { StarPrompt, VALUE_MOMENT_WINDOW_MS } from './StarPrompt'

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

// Each test starts later than the one before, so the proactive gate (one per page, as in the app)
// never sees a key pressed in an earlier test as recent.
let now = Date.parse('2026-12-20T10:00:00.000Z')
let version = 0
let root: Root | null = null
let container: HTMLElement | null = null

/** Eight days of real use, one save short of the 20 saves (or past them, with `overrides`). */
function used(overrides: Partial<DesktopUsageState> = {}): DesktopUsageState {
  return {
    ...emptyDesktopState(),
    firstLaunchAt: new Date(now - 8 * DAY).toISOString(),
    activeDays: 6,
    lastActiveDay: '2026-12-01',
    savedEdits: 19,
    ...overrides,
  }
}

function seed(state: DesktopUsageState) {
  window.localStorage.setItem(STORAGE_KEY, JSON.stringify(state))
}

function stored(): DesktopUsageState {
  return JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? 'null')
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

    vi.setSystemTime(now + 400 * DAY)
    for (let saves = 0; saves < 3; saves += 1) await save()
    expect(card()).toBeNull()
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

  it('does not ask again for a save that was on its way when Later was pressed', async () => {
    const file: { state: unknown } = { state: used() }
    let release: (() => void) | null = null
    window.kitionDesktop = {
      ReadDesktopState: async () => ({ state: structuredClone(file.state) }),
      WriteDesktopState: async ({ state }: { state: DesktopUsageState }) => {
        // The second save (the 21st) is still being stored when the card shows.
        if (state.savedEdits === 21 && state.starPrompt.askedCount === 0) await new Promise<void>((resolve) => { release = resolve })
        file.state = structuredClone(state)
      },
    } as never
    try {
      await mount()
      let second: Promise<unknown> = Promise.resolve()
      await act(async () => {
        const first = recordSavedEdit()
        second = recordSavedEdit()
        await first
      })
      await flush()
      expect(card()).not.toBeNull()
      expect(release).not.toBeNull()
      click('star-prompt-secondary')
      await flush()
      expect(card()).toBeNull()

      // The second save lands after Later, with a state read before the ask was stored.
      await act(async () => {
        release!()
        await second
      })
      await flush()
      act(() => { vi.advanceTimersByTime(5_000) })
      expect(card()).toBeNull()
      expect((file.state as DesktopUsageState).starPrompt).toMatchObject({ askedCount: 1, nextThreshold: 2 })
    } finally {
      delete (window as { kitionDesktop?: unknown }).kitionDesktop
    }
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
    seed(used())
    await mount()
    await save()
    expect(card()).not.toBeNull()
    await act(async () => {
      for (const handler of menu.handlers) handler({ action: 'community.github' })
    })
    await flush()
    expect(stored().starPrompt.completed).toBe(true)
    expect(card()).toBeNull()
    // The menu opened the page itself.
    expect(openExternalURL).not.toHaveBeenCalled()
    await save()
    expect(card()).toBeNull()
  })

  it('takes Settings › About’s Star on GitHub as an answer, which then says thanks', async () => {
    seed(used({ savedEdits: 0 }))
    await mount()
    const about = document.body.appendChild(document.createElement('div'))
    const aboutRoot = createRoot(about)
    await act(async () => aboutRoot.render(createElement(AboutSettings)))
    await flush()
    const button = about.querySelector<HTMLButtonElement>('[data-testid="about-star-on-github"]')
    expect(button?.textContent).toBe('Star on GitHub')
    await act(async () => button?.click())
    await flush()

    expect(vi.mocked(openExternalURL).mock.calls).toEqual([[REPOSITORY]])
    expect(button?.textContent).toBe('Thanks ★')
    expect(stored().starPrompt.completed).toBe(true)
    seed({ ...stored(), savedEdits: 100 })
    await save()
    expect(card()).toBeNull()
    await act(async () => aboutRoot.unmount())
  })
})

describe('when the star prompt shows', () => {
  it('waits for a quiet moment: no modal dialog, no typing', async () => {
    seed(used())
    await mount()
    const dialog = document.body.appendChild(document.createElement('div'))
    dialog.setAttribute('aria-modal', 'true')
    await save()
    expect(card()).toBeNull()
    act(() => { vi.advanceTimersByTime(2_000) })
    expect(card()).toBeNull()

    dialog.remove()
    act(() => { window.dispatchEvent(new KeyboardEvent('keydown', { key: 'a' })) })
    act(() => { vi.advanceTimersByTime(TYPING_QUIET_MS - 100) })
    expect(card()).toBeNull()
    act(() => { vi.advanceTimersByTime(600) })
    expect(card()).not.toBeNull()
  })

  it('asks right after the value moment or not at all', async () => {
    seed(used())
    await mount()
    const dialog = document.body.appendChild(document.createElement('div'))
    dialog.setAttribute('aria-modal', 'true')
    await save()
    act(() => { vi.advanceTimersByTime(VALUE_MOMENT_WINDOW_MS) })
    dialog.remove()
    act(() => { vi.advanceTimersByTime(5_000) })
    expect(card()).toBeNull()
    expect(stored().starPrompt.askedCount).toBe(0)

    // The next value moment asks again.
    await save()
    expect(card()).not.toBeNull()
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
