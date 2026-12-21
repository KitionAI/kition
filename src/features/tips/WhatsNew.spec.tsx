import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { emptyDesktopState, type DesktopUsageState } from '@/services/desktopState'

const opened = vi.hoisted(() => ({ urls: [] as string[] }))

vi.mock('@/services/desktop', () => ({
  openExternalURL: async (url: string) => {
    opened.urls.push(url)
  },
}))

Object.assign(globalThis, {
  IS_REACT_ACT_ENVIRONMENT: true,
  __APP_VERSION__: 'test',
  __APP_COMMIT__: 'test',
  __APP_BUILD_IDENTITY__: 'test',
  __APP_BUILD_AT__: '2026-12-18T00:00:00.000Z',
})

const STORAGE_KEY = 'kition.desktop.state.v1'
// A version of its own and an inline file: the spec never reads the bundled files, which change
// with each release (whatsNewRules.spec.ts checks those).
const VERSION = '9.4.1'
const HIGHLIGHTS = ['The first highlight.', 'The second highlight.', 'The third highlight.']
const BUNDLED = JSON.stringify({
  version: VERSION,
  highlights: { 'en-US': HIGHLIGHTS, 'fr-FR': ['Le premier.', 'Le deuxième.', 'Le troisième.'] },
})

type Modules = {
  tips: typeof import('./public')
  proactive: typeof import('@/features/proactive/public')
  whatsNew: typeof import('./WhatsNew')
  i18n: typeof import('@/i18n')
}

let modules: Modules
let root: Root | null = null
let fetched: string[] = []

/** A person who first ran Kition before this session, last on `lastRunVersion`. */
function returning(overrides: Partial<DesktopUsageState> = {}): DesktopUsageState {
  return { ...emptyDesktopState(), firstLaunchAt: new Date(performance.timeOrigin - 3 * 24 * 3600_000).toISOString(), lastRunVersion: '0.2.5', ...overrides }
}

function seed(state: DesktopUsageState) {
  window.localStorage.setItem(STORAGE_KEY, JSON.stringify(state))
}

function stored(): DesktopUsageState {
  return JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? 'null')
}

async function flush() {
  for (let round = 0; round < 8; round += 1) await act(async () => { await Promise.resolve() })
}

/** Mounts the card as the shell does, in a new session of app `version`. */
async function mount(version = VERSION) {
  vi.resetModules()
  modules = {
    tips: await import('./public'),
    proactive: await import('@/features/proactive/public'),
    whatsNew: await import('./WhatsNew'),
    i18n: await import('@/i18n'),
  }
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root!.render(createElement(modules.tips.WhatsNew, { appVersion: version })))
  await flush()
}

/** The person types, then stops: the moment turns busy, then quiet again. */
async function typeThenPause() {
  modules.proactive.noteProactiveInput()
  await act(async () => { vi.advanceTimersByTime(modules.whatsNew.QUIET_SAMPLE_MS) })
  await act(async () => { vi.advanceTimersByTime(2000) })
  await flush()
}

function card() {
  return document.querySelector<HTMLElement>('[data-testid="whats-new"]')
}

async function unmount() {
  if (root) await act(async () => root!.unmount())
  root = null
  document.body.innerHTML = ''
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] })
  vi.setSystemTime(performance.timeOrigin + 60_000)
  window.localStorage.clear()
  // A new run of the app (the web preview keeps the run in sessionStorage).
  window.sessionStorage.clear()
  opened.urls = []
  fetched = []
  vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => {
    const url = String(input)
    fetched.push(url)
    return url === `/whats-new/${VERSION}.json` ? new Response(BUNDLED) : new Response('not found', { status: 404 })
  })
})

afterEach(async () => {
  await unmount()
  vi.useRealTimers()
  vi.restoreAllMocks()
})

describe('what\'s new', () => {
  it('shows after an update at the second quiet moment, with three highlights and the changelog', async () => {
    seed(returning())
    await mount()
    // The first quiet moment (the session's start) is the person's own.
    await act(async () => { vi.advanceTimersByTime(5000) })
    expect(card()).toBeNull()

    await typeThenPause()
    const shown = card()
    expect(shown).not.toBeNull()
    expect(shown?.dataset.placement).toBe('bottom-end')
    expect(shown?.textContent).toContain(`What's new in Kition ${VERSION}`)
    expect([...shown!.querySelectorAll('li')].map((item) => item.textContent)).toEqual(HIGHLIGHTS)
    expect(stored().whatsNewSeenVersion).toBe(VERSION)
    expect(fetched).toEqual([`/whats-new/${VERSION}.json`])

    act(() => document.querySelector<HTMLButtonElement>('[data-testid="whats-new-primary"]')!.click())
    await flush()
    expect(card()).toBeNull()
    expect(opened.urls).toEqual([`https://github.com/KitionAI/kition/releases/tag/v${VERSION}`])
  })

  it('shows once in the run: another window, or a reload, of the updated run does not show it again', async () => {
    seed(returning())
    await mount()
    await typeThenPause()
    expect(card()).not.toBeNull()
    // A second window of the same run reaches its own second quiet moment.
    const first = root
    root = createRoot(document.body.appendChild(document.createElement('div')))
    const second = root
    vi.resetModules()
    const windowTwo = { tips: await import('./public'), proactive: await import('@/features/proactive/public') }
    await act(async () => second.render(createElement(windowTwo.tips.WhatsNew, { appVersion: VERSION })))
    await flush()
    windowTwo.proactive.noteProactiveInput()
    await act(async () => { vi.advanceTimersByTime(3_000) })
    await flush()
    expect(document.querySelectorAll('[data-testid="whats-new"]')).toHaveLength(1)
    await act(async () => second.unmount())
    root = first

    // A reload of the first window.
    await unmount()
    await mount()
    await typeThenPause()
    expect(card()).toBeNull()
    expect(fetched.filter((url) => url === `/whats-new/${VERSION}.json`)).toHaveLength(1)
  })

  it('shows in a reload of the updated run when it has not shown yet', async () => {
    seed(returning())
    await mount()
    expect(stored().lastRunVersion).toBe(VERSION)
    // Reloaded before its second quiet moment: the run is still the first after the update.
    await unmount()
    await mount()
    await typeThenPause()
    expect(card()).not.toBeNull()
  })

  it('shows once per version', async () => {
    seed(returning({ whatsNewSeenVersion: VERSION }))
    await mount()
    await typeThenPause()
    await typeThenPause()
    expect(card()).toBeNull()
  })

  it('shows only in the first session after the update', async () => {
    seed(returning({ lastRunVersion: VERSION }))
    await mount()
    await typeThenPause()
    expect(card()).toBeNull()
    expect(fetched).toEqual([])
  })

  it('never shows in the person\'s first session', async () => {
    seed({ ...emptyDesktopState(), lastRunVersion: '0.2.5' })
    await mount()
    await typeThenPause()
    expect(card()).toBeNull()
    expect(stored().whatsNewSeenVersion).toBeNull()
  })

  it('shows nothing for a version without bundled highlights', async () => {
    seed(returning())
    await mount('0.2.99')
    await typeThenPause()
    expect(card()).toBeNull()
    expect(stored().whatsNewSeenVersion).toBeNull()
  })

  it('closes with Escape and stays closed', async () => {
    seed(returning())
    await mount()
    await typeThenPause()
    expect(card()).not.toBeNull()
    act(() => {
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    })
    expect(card()).toBeNull()
    await unmount()
    await mount()
    await typeThenPause()
    expect(card()).toBeNull()
    expect(opened.urls).toEqual([])
  })

  it('shows only for a version later than the one seen last: going back to an older one shows nothing', async () => {
    // 9.4.2 was seen; this run is 9.4.1 again, the first after another version ran.
    seed(returning({ whatsNewSeenVersion: '9.4.2' }))
    await mount()
    await typeThenPause()
    await typeThenPause()
    expect(card()).toBeNull()
    expect(stored().whatsNewSeenVersion).toBe('9.4.2')

    // From a prerelease of it, the release shows.
    await unmount()
    window.sessionStorage.clear()
    seed(returning({ whatsNewSeenVersion: '9.4.1-rc.2' }))
    await mount()
    await typeThenPause()
    expect(card()).not.toBeNull()
    expect(stored().whatsNewSeenVersion).toBe(VERSION)
  })

  it('shows nothing after going back from a later version, even one whose card never showed', async () => {
    // 9.5.0 ran last (it had no card, so 9.4.0 is still the one seen); 9.4.1 runs again.
    seed(returning({ lastRunVersion: '9.5.0', whatsNewSeenVersion: '9.4.0' }))
    await mount()
    await typeThenPause()
    await typeThenPause()
    expect(card()).toBeNull()
    expect(stored().whatsNewSeenVersion).toBe('9.4.0')
  })

  it('shows nothing when this run could not store the version that runs: no proof of an update', async () => {
    // The same version ran last; storing it at this launch fails once, and the reads after it work.
    seed(returning({ lastRunVersion: VERSION }))
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const setItem = Storage.prototype.setItem
    let failed = false
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(function (this: Storage, key: string, value: string) {
      if (key === STORAGE_KEY && !failed) {
        failed = true
        throw new Error('quota exceeded')
      }
      setItem.call(this, key, value)
    })
    await mount()
    await typeThenPause()
    await typeThenPause()
    expect(failed).toBe(true)
    expect(card()).toBeNull()
    expect(fetched).toEqual([])
  })

  it('of two windows of the updated run reaching their second quiet moment together, one shows it', async () => {
    seed(returning())
    await mount()
    const windowOne = { root, proactive: modules.proactive }
    // A second window of the same run, open at the same time.
    vi.resetModules()
    const windowTwo = { tips: await import('./public'), proactive: await import('@/features/proactive/public') }
    const second = createRoot(document.body.appendChild(document.createElement('div')))
    await act(async () => second.render(createElement(windowTwo.tips.WhatsNew, { appVersion: VERSION })))
    await flush()
    expect(card()).toBeNull()
    // Both turn busy, then quiet, at once.
    windowOne.proactive.noteProactiveInput()
    windowTwo.proactive.noteProactiveInput()
    await act(async () => { vi.advanceTimersByTime(modules.whatsNew.QUIET_SAMPLE_MS) })
    await act(async () => { vi.advanceTimersByTime(2000) })
    await flush()
    await flush()
    expect(document.querySelectorAll('[data-testid="whats-new"]')).toHaveLength(1)
    expect(stored().whatsNewSeenVersion).toBe(VERSION)
    await act(async () => second.unmount())
  })

  it('gives the version back when the window closes before its card, stored as seen, could show', async () => {
    seed(returning({ whatsNewSeenVersion: '9.4.0' }))
    await mount()
    modules.proactive.noteProactiveInput()
    await act(async () => { vi.advanceTimersByTime(modules.whatsNew.QUIET_SAMPLE_MS) })
    // The second quiet moment: the card is stored as seen, and a dialog opens before it shows.
    const dialog = document.body.appendChild(document.createElement('div'))
    await act(async () => {
      vi.advanceTimersByTime(2000)
      dialog.setAttribute('aria-modal', 'true')
    })
    await flush()
    expect(stored().whatsNewSeenVersion).toBe(VERSION)
    expect(card()).toBeNull()
    await unmount()
    await flush()
    expect(stored().whatsNewSeenVersion).toBe('9.4.0')
  })

  it('shows the highlights of the language shown now', async () => {
    seed(returning())
    await mount()
    await typeThenPause()
    expect([...card()!.querySelectorAll('li')].map((item) => item.textContent)).toEqual(HIGHLIGHTS)
    await act(async () => { await modules.i18n.setCurrentLocale('fr-FR') })
    await flush()
    expect([...card()!.querySelectorAll('li')].map((item) => item.textContent)).toEqual(['Le premier.', 'Le deuxième.', 'Le troisième.'])
    await act(async () => { await modules.i18n.setCurrentLocale('en-US') })
  })
})
