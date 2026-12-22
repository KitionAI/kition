import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  CHECKLIST_ITEMS,
  emptyDesktopState,
  normalizeDesktopState,
  withChecklistHidden,
  withChecklistItem,
  withOpenedDocument,
  withOpenedKind,
} from './desktopState'

const STORAGE_KEY = 'kition.desktop.state.v1'
const at = (minute: number) => new Date(Date.UTC(2026, 11, 20, 9, minute))

async function freshService() {
  vi.resetModules()
  return import('./desktopState')
}

const stored = () => JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? 'null')

beforeEach(() => window.localStorage.clear())
afterEach(() => vi.restoreAllMocks())

describe('the Getting Started checklist in the usage state', () => {
  it('has six items, in the order the checklist lists them', () => {
    expect(CHECKLIST_ITEMS).toEqual(['openFile', 'editAndSave', 'commandPalette', 'agentChange', 'history', 'secondKind'])
  })

  it('checks an item off once, keeping the time it was first done', () => {
    const done = withChecklistItem(emptyDesktopState(), 'commandPalette', at(1))
    expect(done.onboarding.checklist).toEqual({ commandPalette: at(1).toISOString() })
    expect(withChecklistItem(done, 'commandPalette', at(5))).toBe(done)
  })

  it('checks off "open a file" with any file, and "a second kind" only with another kit\'s document', () => {
    let state = withOpenedDocument(emptyDesktopState(), null, at(1))
    expect(state.onboarding.checklist).toEqual({ openFile: at(1).toISOString() })
    expect(state.onboarding.openedKinds).toBeUndefined()

    state = withOpenedDocument(state, 'ink', at(2))
    expect(state.onboarding.openedKinds).toEqual(['ink'])
    // The same kind again is not a second kind.
    expect(withOpenedDocument(state, 'ink', at(3))).toBe(state)

    state = withOpenedDocument(state, 'grid', at(4))
    expect(state.onboarding.checklist).toEqual({ openFile: at(1).toISOString(), secondKind: at(4).toISOString() })
    // Once done, the kinds are no longer kept, and nothing else changes.
    expect(state.onboarding.openedKinds).toBeUndefined()
    expect(withOpenedDocument(state, 'paper', at(5))).toBe(state)
  })

  it('counts the kind of the document in front toward "a second kind" without checking off "open a file"', () => {
    const inFront = withOpenedKind(emptyDesktopState(), 'paper', at(1))
    expect(inFront.onboarding.checklist).toEqual({})
    expect(inFront.onboarding.openedKinds).toEqual(['paper'])
    expect(withOpenedKind(inFront, null, at(2))).toBe(inFront)
    const second = withOpenedDocument(inFront, 'grid', at(3))
    expect(second.onboarding.checklist).toEqual({ openFile: at(3).toISOString(), secondKind: at(3).toISOString() })
  })

  it('hides the checklist and shows it again without touching what is done', () => {
    const done = withChecklistItem(withChecklistItem(emptyDesktopState(), 'openFile', at(1)), 'history', at(2))
    const hidden = withChecklistHidden(done, at(3))
    expect(hidden.onboarding).toMatchObject({ checklistHiddenAt: at(3).toISOString(), checklist: done.onboarding.checklist })
    const shown = withChecklistHidden(hidden, null)
    expect(shown.onboarding).toEqual(done.onboarding)
  })

  it('reads the kinds opened and the hidden time back, and drops broken ones', () => {
    const onboarding = {
      flowVersion: 0, closedAt: null, outcome: null, checklist: {}, aiChoice: null, aiChoiceAt: null,
      openedKinds: ['ink'], checklistHiddenAt: at(3).toISOString(),
    }
    expect(normalizeDesktopState({ onboarding }).onboarding).toEqual(onboarding)
    expect(normalizeDesktopState({ onboarding: { openedKinds: ['', 4, 'ink', 'ink'], checklistHiddenAt: 7 } }).onboarding)
      .toEqual({ ...emptyDesktopState().onboarding, openedKinds: ['ink'] })
    expect(normalizeDesktopState({ onboarding: { openedKinds: 'ink' } })).toEqual(emptyDesktopState())
  })
})

describe('recording the checklist', () => {
  it('stores each item done on this computer, writes a done item only once, and tells subscribers', async () => {
    const fetchSpy = vi.spyOn(globalThis, 'fetch')
    const service = await freshService()
    const causes: string[] = []
    service.subscribeDesktopState((_state, cause) => causes.push(cause))

    await service.recordChecklistItem('commandPalette', at(1))
    await service.recordChecklistItem('commandPalette', at(2))
    await service.recordOpenedDocument('ink', at(3))
    await service.recordOpenedDocument('ink', at(4))
    await service.recordOpenedDocument('grid', at(5))

    expect(stored().onboarding.checklist).toEqual({
      commandPalette: at(1).toISOString(),
      openFile: at(3).toISOString(),
      secondKind: at(5).toISOString(),
    })
    expect(causes).toEqual(['checklist', 'checklist', 'checklist'])
    expect(fetchSpy).not.toHaveBeenCalled()
  })

  it('keeps every item done when the checklist is hidden and shown again', async () => {
    const service = await freshService()
    await service.recordChecklistItem('history', at(1))
    await service.setChecklistHidden(true, at(2))
    expect(stored().onboarding).toMatchObject({ checklistHiddenAt: at(2).toISOString(), checklist: { history: at(1).toISOString() } })
    await service.setChecklistHidden(false)
    expect(stored().onboarding.checklistHiddenAt).toBeUndefined()
    expect(stored().onboarding.checklist).toEqual({ history: at(1).toISOString() })
  })

  it('writes through the desktop shell when there is one', async () => {
    const file: { state: Record<string, unknown> | null; revision: number } = { state: null, revision: 0 }
    window.kitionDesktop = {
      ReadDesktopState: vi.fn(async () => ({ state: file.state, revision: file.revision })),
      UpdateDesktopState: vi.fn(async ({ expected_revision, state }: { expected_revision: number; state: Record<string, unknown> }) => {
        const written = expected_revision === file.revision
        if (written) Object.assign(file, { state: structuredClone(state), revision: file.revision + 1 })
        return { written, state: file.state, revision: file.revision }
      }),
    } as never
    try {
      const service = await freshService()
      await service.recordChecklistItem('agentChange', at(1))
      expect(file.state).toMatchObject({ onboarding: { checklist: { agentChange: at(1).toISOString() } } })
      expect(window.localStorage.length).toBe(0)
    } finally {
      delete (window as { kitionDesktop?: unknown }).kitionDesktop
    }
  })

  it("stores a save and the item it checks off in one change, and the window waits for it before it leaves", async () => {
    const file: { state: Record<string, unknown> | null; revision: number } = { state: null, revision: 0 }
    let stored = () => {}
    const UpdateDesktopState = vi.fn(async ({ expected_revision, state }: { expected_revision: number; state: Record<string, unknown> }) => {
      // The disk is slow: the write ends when the test says so.
      await new Promise<void>((resolve) => { stored = resolve })
      const written = expected_revision === file.revision
      if (written) Object.assign(file, { state: structuredClone(state), revision: file.revision + 1 })
      return { written, state: file.state, revision: file.revision }
    })
    window.kitionDesktop = { ReadDesktopState: vi.fn(async () => ({ state: file.state, revision: file.revision })), UpdateDesktopState } as never
    try {
      const service = await freshService()
      const { mayLeaveDesktop } = await import('./desktopLeave')
      void service.recordSavedEdit(at(1), 'editAndSave')
      let left = false
      const leaving = mayLeaveDesktop('quit').then((may) => {
        left = may
      })
      await vi.waitFor(() => expect(UpdateDesktopState).toHaveBeenCalledTimes(1))
      expect(left).toBe(false)
      stored()
      await leaving
      expect(left).toBe(true)
      expect(UpdateDesktopState).toHaveBeenCalledTimes(1)
      expect(file.state).toMatchObject({ savedEdits: 1, onboarding: { checklist: { editAndSave: at(1).toISOString() } } })
    } finally {
      delete (window as { kitionDesktop?: unknown }).kitionDesktop
    }
  })

  it('keeps the window from being edited while it stores the usage state, after the guard answered', async () => {
    const file: { state: Record<string, unknown> | null; revision: number } = { state: null, revision: 0 }
    let stored = () => {}
    const UpdateDesktopState = vi.fn(async ({ state }: { state: Record<string, unknown> }) => {
      // The disk is slow: the write ends when the test says so.
      await new Promise<void>((resolve) => { stored = resolve })
      Object.assign(file, { state: structuredClone(state), revision: file.revision + 1 })
      return { written: true, state: file.state, revision: file.revision }
    })
    window.kitionDesktop = { ReadDesktopState: vi.fn(async () => ({ state: file.state, revision: file.revision })), UpdateDesktopState } as never
    const service = await freshService()
    const { mayLeaveDesktop, setDesktopLeaveGuard } = await import('./desktopLeave')
    // Nothing is unsaved when the guard looks.
    const guard = vi.fn(async () => true)
    const withdraw = setDesktopLeaveGuard(guard)
    try {
      void service.recordSavedEdit(at(1), 'editAndSave')
      let left: boolean | null = null
      const leaving = mayLeaveDesktop('reload').then((may) => {
        left = may
      })
      await vi.waitFor(() => expect(UpdateDesktopState).toHaveBeenCalledTimes(1))
      await vi.waitFor(() => expect(guard).toHaveBeenCalledTimes(1))
      // The guard answered and the window waits for the state: no editor takes an edit meanwhile.
      expect(document.body.hasAttribute('inert')).toBe(true)
      expect(left).toBeNull()
      stored()
      await leaving
      expect(left).toBe(true)
      expect(document.body.hasAttribute('inert')).toBe(false)
    } finally {
      withdraw()
      delete (window as { kitionDesktop?: unknown }).kitionDesktop
    }
  })

  it('lets the window leave after a while when the state cannot be stored in time', async () => {
    window.kitionDesktop = {
      ReadDesktopState: vi.fn(async () => ({ state: null, revision: 0 })),
      UpdateDesktopState: vi.fn(() => new Promise(() => {})),
    } as never
    vi.useFakeTimers()
    try {
      const service = await freshService()
      void service.recordSavedEdit(at(1))
      const waited = service.whenDesktopStateStored(3000)
      await vi.advanceTimersByTimeAsync(3000)
      await expect(waited).resolves.toBeUndefined()
    } finally {
      vi.useRealTimers()
      delete (window as { kitionDesktop?: unknown }).kitionDesktop
    }
  })

  it('rejects when hiding the checklist could not be stored, so that the switch can say so', async () => {
    window.kitionDesktop = {
      ReadDesktopState: vi.fn(async () => ({ state: null, revision: 0 })),
      UpdateDesktopState: vi.fn(async () => {
        throw new Error('disk full')
      }),
    } as never
    try {
      const service = await freshService()
      await expect(service.setChecklistHidden(true, at(1))).rejects.toThrow('disk full')
    } finally {
      delete (window as { kitionDesktop?: unknown }).kitionDesktop
    }
  })
})
