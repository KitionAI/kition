import { act, createElement, Fragment } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { emptyDesktopState, type DesktopUsageState } from '@/services/desktopState'

/**
 * Tips and the GitHub star prompt in one window, as the shell mounts them: they share the
 * proactive gate, which shows one card at a time. A tip shown when an editor opens keeps its place
 * until it is closed; the star prompt asked for by a save meanwhile waits behind it, and shows when
 * the tip closes while the save is still in context.
 */
vi.mock('@/services/desktopNotifications', () => ({
  refreshNotificationPolicy: async () => ({ systemNotifications: true, sound: true, showTips: true }),
}))
vi.mock('@/features/history/public', () => ({ canShowDocumentHistory: () => false }))
vi.mock('@/services/desktop', () => ({
  openExternalURL: vi.fn(async () => true),
  documentStoreStatus: async () => ({ writable: false }),
}))
vi.mock('@/services/desktopClient/runtime', () => ({ registerDesktopMenuHandler: () => () => undefined }))

Object.assign(globalThis, {
  IS_REACT_ACT_ENVIRONMENT: true,
  __APP_VERSION__: 'test',
  __APP_COMMIT__: 'test',
  __APP_BUILD_IDENTITY__: 'test',
  __APP_BUILD_AT__: '2026-12-18T00:00:00.000Z',
})

const STORAGE_KEY = 'kition.desktop.state.v1'
const DAY = 24 * 60 * 60 * 1000
const APP_VERSION = '0.2.9'
/** How long after a save the star prompt may still ask (the star prompt's `VALUE_MOMENT_WINDOW_MS`). */
const VALUE_MOMENT_WINDOW_MS = 30_000

type Modules = {
  tips: typeof import('./public')
  star: typeof import('@/features/starPrompt/public')
  state: typeof import('@/services/desktopState')
  proactive: typeof import('@/features/proactive/public')
}

let modules: Modules
let root: Root | null = null

/**
 * Ten days and eight active days of real use before this session, one save short of 20, by the
 * version that runs (no update), with no tip seen yet: the editor's tip and, at the next save,
 * the star prompt are both due.
 */
function returning(): DesktopUsageState {
  return {
    ...emptyDesktopState(),
    firstLaunchAt: new Date(performance.timeOrigin - 10 * DAY).toISOString(),
    activeDays: 8,
    lastActiveDay: '2026-12-01',
    savedEdits: 19,
    lastRunVersion: APP_VERSION,
  }
}

function seed(state: DesktopUsageState) {
  window.localStorage.setItem(STORAGE_KEY, JSON.stringify({ ...state, revision: 1 }))
}

function stored(): DesktopUsageState {
  const { revision: _revision, ...state } = JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? 'null')
  return state
}

async function flush() {
  for (let round = 0; round < 8; round += 1) await act(async () => { await Promise.resolve() })
}

/** Mounts the tips and the star prompt as the shell does, in a new page (fresh modules: one gate). */
async function mount() {
  vi.resetModules()
  modules = {
    tips: await import('./public'),
    star: await import('@/features/starPrompt/public'),
    state: await import('@/services/desktopState'),
    proactive: await import('@/features/proactive/public'),
  }
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root!.render(createElement(Fragment, null,
    createElement(modules.star.StarPrompt, { appVersion: APP_VERSION }),
    createElement(modules.tips.Tips),
  )))
  await flush()
}

async function editorOpened() {
  act(() => modules.proactive.noteProactiveMoment({ type: 'editorOpened' }))
  await flush()
}

/** A note saved: a value moment for the star prompt, no tip moment. */
async function save() {
  await act(async () => { await modules.state.recordSavedEdit() })
  act(() => modules.proactive.noteProactiveMoment({ type: 'documentSaved', path: 'Plan.md' }))
  await flush()
}

const tip = () => document.querySelector<HTMLElement>('[data-testid="tip-card"]')
const star = () => document.querySelector<HTMLElement>('[data-testid="star-prompt"]')

function click(testId: string) {
  const button = document.querySelector<HTMLButtonElement>(`[data-testid="${testId}"]`)
  if (!button) throw new Error(`no ${testId}`)
  act(() => button.click())
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] })
  vi.setSystemTime(performance.timeOrigin + 60_000)
  window.localStorage.clear()
  window.sessionStorage.clear()
})

afterEach(async () => {
  if (root) await act(async () => root!.unmount())
  root = null
  document.body.innerHTML = ''
  vi.useRealTimers()
})

describe('tips and the star prompt', () => {
  it('show one at a time: a save while the editor tip shows asks for a star once the tip closes', async () => {
    seed(returning())
    await mount()
    await editorOpened()
    expect(tip()?.textContent).toContain('Commands from any editor')

    // The 20th save: the star prompt is due, but the tip holds the one place. It is not stored as
    // asked while it waits.
    await save()
    expect(stored().savedEdits).toBe(20)
    expect(star()).toBeNull()
    expect(tip()).not.toBeNull()
    expect(stored().starPrompt.askedCount).toBe(0)

    // The tip closes while the save is still in context: the star prompt asks, alone.
    await act(async () => { vi.advanceTimersByTime(5_000) })
    click('tip-card-primary')
    await flush()
    expect(tip()).toBeNull()
    expect(star()).not.toBeNull()
    expect(document.querySelectorAll('[data-testid="star-prompt"], [data-testid="tip-card"]')).toHaveLength(1)
    expect(stored().starPrompt.askedCount).toBe(1)
  })

  it('a star ask that waited past its save goes; the next save after the tip closed asks', async () => {
    seed(returning())
    await mount()
    await editorOpened()
    await save()
    expect(star()).toBeNull()

    // The tip stays open past the save's window: the ask is withdrawn, never shown out of context.
    await act(async () => { vi.advanceTimersByTime(VALUE_MOMENT_WINDOW_MS + 1_000) })
    click('tip-card-close')
    await flush()
    expect(star()).toBeNull()
    expect(stored().starPrompt.askedCount).toBe(0)

    // The next save is the value moment: no tip in the way now (one tip a session).
    await save()
    expect(tip()).toBeNull()
    expect(star()).not.toBeNull()
    expect(stored().starPrompt.askedCount).toBe(1)
  })

  it('a tip whose moment comes while the star prompt shows waits for it to close', async () => {
    seed({ ...returning(), tips: { seen: [] } })
    await mount()
    await save()
    expect(star()).not.toBeNull()

    await editorOpened()
    expect(tip()).toBeNull()
    expect(stored().tips.seen).toEqual([])

    click('star-prompt-secondary')
    await flush()
    expect(star()).toBeNull()
    expect(tip()?.textContent).toContain('Commands from any editor')
    expect(stored().tips.seen).toEqual(['editorCommands'])
  })
})
