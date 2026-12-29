import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { DesktopUsageState } from './desktopState'

/**
 * Two Kition windows on one usage state. Each window is its own copy of the module (its own cache
 * and queue, as each workspace window has a page of its own); both talk to one stored state through a
 * fake shell that does what `update_desktop_state` does: a compare-and-swap on the revision.
 */
type Service = typeof import('./desktopState')

const STORAGE_KEY = 'kition.desktop.state.v1'
const now = new Date('2026-12-18T09:00:00.000Z')

async function openWindow(): Promise<Service> {
  vi.resetModules()
  return import('./desktopState')
}

type FileState = Record<string, unknown> | null

function sharedFile(initial: FileState = null) {
  const file = { state: initial, revision: 0 }
  const copy = () => (file.state === null ? null : structuredClone(file.state))
  /** Holds every read until `readers` reads have started, so the windows read the same revision. */
  let barrier: { readers: number; waiting: Array<() => void> } | null = null
  const bridge = {
    ReadDesktopState: vi.fn(async () => {
      const answer = { state: copy(), revision: file.revision }
      if (barrier) {
        const gate = barrier
        await new Promise<void>((resolve) => {
          gate.waiting.push(resolve)
          if (gate.waiting.length >= gate.readers) {
            barrier = null
            gate.waiting.forEach((release) => release())
          }
        })
      }
      return answer
    }),
    UpdateDesktopState: vi.fn(async ({ expected_revision, state }: { expected_revision: number; state: Record<string, unknown> }) => {
      if (expected_revision !== file.revision) return { written: false, state: copy(), revision: file.revision }
      file.state = structuredClone(state)
      file.revision += 1
      return { written: true, state: copy(), revision: file.revision }
    }),
  }
  const readTogether = (readers: number) => {
    barrier = { readers, waiting: [] }
  }
  return { file, bridge, readTogether }
}

function withTip(state: DesktopUsageState, id: string): DesktopUsageState | null {
  return state.tips.seen.includes(id) ? null : { ...state, tips: { seen: [...state.tips.seen, id] } }
}

beforeEach(() => {
  window.localStorage.clear()
})

afterEach(() => {
  delete (window as { kitionDesktop?: unknown }).kitionDesktop
  delete (navigator as { locks?: unknown }).locks
  vi.useRealTimers()
  vi.restoreAllMocks()
})

/**
 * The origin's Web Lock as a browser keeps it for all its tabs: one holder at a time, each granted
 * in a later task. Records, for each write of the usage state, whether the lock was held.
 */
function webLocks() {
  let held = false
  let tail: Promise<unknown> = Promise.resolve()
  const writesHeld: boolean[] = []
  const locks = {
    request: vi.fn((_name: string, callback: () => unknown) => {
      const run = tail.then(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0))
        held = true
        try {
          return await callback()
        } finally {
          held = false
        }
      })
      tail = run.catch(() => undefined)
      return run
    }),
  }
  Object.defineProperty(navigator, 'locks', { value: locks, configurable: true })
  const setItem = Storage.prototype.setItem
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(function (this: Storage, key: string, value: string) {
    if (key === STORAGE_KEY) writesHeld.push(held)
    setItem.call(this, key, value)
  })
  return { locks, writesHeld }
}

describe('changes from two windows at once', () => {
  it('keeps both changes when the windows read the same revision', async () => {
    const { file, bridge, readTogether } = sharedFile()
    window.kitionDesktop = bridge as never
    const first = await openWindow()
    const second = await openWindow()

    readTogether(2)
    await Promise.all([first.recordSavedEdit(now), second.recordAgentTaskDone(now)])

    expect(file.state).toMatchObject({ savedEdits: 1, agentTasksDone: 1, activeDays: 1 })
    expect(file.revision).toBe(2)
    // One window lost the first swap and stored its change on the other's.
    expect(bridge.UpdateDesktopState).toHaveBeenCalledTimes(3)
    const both = (service: Service) => service.desktopStateSnapshot()?.savedEdits === 1 && service.desktopStateSnapshot()?.agentTasksDone === 1
    expect([first, second].filter(both)).toHaveLength(1)
  })

  it('applies the change again to what the other window stored', async () => {
    const { file, bridge } = sharedFile({ tips: { seen: [] } })
    window.kitionDesktop = bridge as never
    const service = await openWindow()
    const seenBy: string[][] = []

    const stored = await service.updateDesktopState((state) => {
      seenBy.push(state.tips.seen)
      // Another window stores between this window's read and its swap, once.
      if (seenBy.length === 1) {
        file.state = { tips: { seen: ['history'] } }
        file.revision += 1
      }
      return { ...state, tips: { seen: [...state.tips.seen, 'kit-commands'] } }
    })

    expect(seenBy).toEqual([[], ['history']])
    expect(stored.tips.seen).toEqual(['history', 'kit-commands'])
    expect(file.state).toMatchObject({ tips: { seen: ['history', 'kit-commands'] } })
    expect(service.desktopStateSnapshot()?.tips.seen).toEqual(['history', 'kit-commands'])
  })

  it('keeps trying while other windows keep storing first, and keeps the change', async () => {
    const { file, bridge } = sharedFile()
    window.kitionDesktop = bridge as never
    const service = await openWindow()
    vi.useFakeTimers()
    let calls = 0
    const saved = service.recordSavedEdit(now)
    // Another window stores an agent task before each of this window's first 30 swaps.
    bridge.UpdateDesktopState.mockImplementation(async ({ expected_revision, state }) => {
      calls += 1
      if (calls <= 30) {
        file.state = { ...file.state, agentTasksDone: calls }
        file.revision += 1
      }
      if (expected_revision !== file.revision) return { written: false, state: structuredClone(file.state), revision: file.revision }
      file.state = structuredClone(state)
      file.revision += 1
      return { written: true, state: structuredClone(file.state), revision: file.revision }
    })

    await vi.runAllTimersAsync()
    expect((await saved)?.savedEdits).toBe(1)
    expect(calls).toBe(31)
    expect(file.state).toMatchObject({ savedEdits: 1, agentTasksDone: 30 })
    expect(service.desktopStateSnapshot()).toMatchObject({ savedEdits: 1, agentTasksDone: 30 })
  })

  it('fails when the shell stores nothing and no other window stored either', async () => {
    const { bridge } = sharedFile()
    bridge.UpdateDesktopState.mockImplementation(async () => ({ written: false, state: null, revision: 0 }))
    window.kitionDesktop = bridge as never
    const service = await openWindow()

    await expect(service.updateDesktopState((state) => ({ ...state, savedEdits: 1 }))).rejects.toThrow(/no other window stored/)
    expect(bridge.UpdateDesktopState).toHaveBeenCalledTimes(1)
  })

  it('tells subscribers what another window stored before this window\'s own change', async () => {
    const { bridge } = sharedFile()
    window.kitionDesktop = bridge as never
    const first = await openWindow()
    const second = await openWindow()
    await first.loadDesktopState()
    const heard: Array<[number, number, string]> = []
    first.subscribeDesktopState((state, cause) => heard.push([state.savedEdits, state.agentTasksDone, cause]))

    await second.recordSavedEdit(now)
    await first.recordAgentTaskDone(now)

    expect(heard).toEqual([[1, 0, 'refresh'], [1, 1, 'agentTask']])
  })

  it('takes a revision that is not a safe integer for revision 0', async () => {
    const { file, bridge } = sharedFile({ savedEdits: 2 })
    file.revision = 2 ** 53 + 2
    window.kitionDesktop = bridge as never
    const service = await openWindow()

    await service.recordSavedEdit(now)

    expect(bridge.UpdateDesktopState.mock.calls.map(([request]) => request.expected_revision)).toEqual([0])
  })
})

describe('claiming the state', () => {
  it('stores nothing when the claim declines', async () => {
    const { file, bridge } = sharedFile({ tips: { seen: ['history'] } })
    window.kitionDesktop = bridge as never
    const service = await openWindow()
    const listener = vi.fn()
    service.subscribeDesktopState(listener)

    expect(await service.claimDesktopState((state) => withTip(state, 'history'))).toBe(false)
    expect(bridge.UpdateDesktopState).not.toHaveBeenCalled()
    expect(file.revision).toBe(0)
    expect(listener).not.toHaveBeenCalled()
    expect(service.desktopStateSnapshot()?.tips.seen).toEqual(['history'])
  })

  it('lets one of two windows claim the same tip', async () => {
    const { file, bridge, readTogether } = sharedFile()
    window.kitionDesktop = bridge as never
    const first = await openWindow()
    const second = await openWindow()

    readTogether(2)
    const claims = await Promise.all([
      first.claimDesktopState((state) => withTip(state, 'kit-commands')),
      second.claimDesktopState((state) => withTip(state, 'kit-commands')),
    ])

    expect(claims.filter(Boolean)).toHaveLength(1)
    expect(file.state).toMatchObject({ tips: { seen: ['kit-commands'] } })
    expect(file.revision).toBe(1)
    // The winner's write, and the loser's lost swap: the loser declines on the fresh state and writes nothing.
    expect(bridge.UpdateDesktopState).toHaveBeenCalledTimes(2)
    expect(first.desktopStateSnapshot()?.tips.seen).toEqual(['kit-commands'])
    expect(second.desktopStateSnapshot()?.tips.seen).toEqual(['kit-commands'])
  })

  it('keeps a stored claim when a subscriber throws', async () => {
    const { file, bridge } = sharedFile()
    window.kitionDesktop = bridge as never
    const service = await openWindow()
    const failure = vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const after = vi.fn()
    service.subscribeDesktopState(() => {
      throw new Error('a subscriber failed')
    })
    service.subscribeDesktopState(after)

    expect(await service.claimDesktopState((state) => withTip(state, 'kit-commands'))).toBe(true)
    expect(after).toHaveBeenCalledWith(expect.objectContaining({ tips: { seen: ['kit-commands'] } }), 'update')
    expect(failure).toHaveBeenCalledTimes(1)
    expect(file.state).toMatchObject({ tips: { seen: ['kit-commands'] } })
  })

  it('does not claim when there is nowhere to store the state', async () => {
    vi.spyOn(window, 'localStorage', 'get').mockReturnValue(undefined as never)
    const service = await openWindow()

    expect(await service.claimDesktopState((state) => withTip(state, 'kit-commands'))).toBe(false)
    expect(await service.claimDesktopState((state) => withTip(state, 'kit-commands'))).toBe(false)
    await expect(service.updateDesktopState((state) => ({ ...state, savedEdits: 1 }))).rejects.toThrow(/nowhere to store/)
  })

  it('tells subscribers the cause of a claim that was stored', async () => {
    const { bridge } = sharedFile()
    window.kitionDesktop = bridge as never
    const service = await openWindow()
    const causes: string[] = []
    service.subscribeDesktopState((_state, cause) => causes.push(cause))

    expect(await service.claimDesktopState((state) => withTip(state, 'kit-commands'), 'update')).toBe(true)
    expect(causes).toEqual(['update'])
  })
})

describe('what another window stored', () => {
  it('reaches this window when it gets the focus or becomes visible', async () => {
    const { bridge } = sharedFile()
    window.kitionDesktop = bridge as never
    const first = await openWindow()
    const second = await openWindow()
    await first.loadDesktopState()
    const heard: Array<[number, string]> = []
    first.subscribeDesktopState((state, cause) => heard.push([state.savedEdits, cause]))
    const stop = first.watchDesktopState()

    await second.recordSavedEdit(now)
    expect(first.desktopStateSnapshot()?.savedEdits).toBe(0)

    window.dispatchEvent(new Event('focus'))
    await vi.waitFor(() => expect(first.desktopStateSnapshot()?.savedEdits).toBe(1))
    expect(heard).toEqual([[1, 'refresh']])

    await second.recordSavedEdit(now)
    document.dispatchEvent(new Event('visibilitychange'))
    await vi.waitFor(() => expect(first.desktopStateSnapshot()?.savedEdits).toBe(2))

    // Read again with nothing new: no subscriber hears of it.
    window.dispatchEvent(new Event('focus'))
    await first.refreshDesktopState()
    expect(heard).toEqual([[1, 'refresh'], [2, 'refresh']])

    stop()
    await second.recordSavedEdit(now)
    const reads = bridge.ReadDesktopState.mock.calls.length
    window.dispatchEvent(new Event('focus'))
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(bridge.ReadDesktopState.mock.calls.length).toBe(reads)
    expect(first.desktopStateSnapshot()?.savedEdits).toBe(2)
  })

  it('is read again on demand before a decision', async () => {
    const { bridge } = sharedFile()
    window.kitionDesktop = bridge as never
    const first = await openWindow()
    const second = await openWindow()
    await first.loadDesktopState()
    await second.claimDesktopState((state) => withTip(state, 'kit-commands'))

    expect(first.desktopStateSnapshot()?.tips.seen).toEqual([])
    expect((await first.refreshDesktopState()).tips.seen).toEqual(['kit-commands'])
    expect(first.desktopStateSnapshot()?.tips.seen).toEqual(['kit-commands'])
  })
})

describe('the web preview', () => {
  it('swaps on localStorage and applies a change again after another tab stored', async () => {
    const service = await openWindow()
    await service.recordSavedEdit(now)
    expect(JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? 'null')).toMatchObject({ savedEdits: 1, revision: 1 })

    let calls = 0
    await service.updateDesktopState((state) => {
      calls += 1
      // Another tab stores between this tab's read and its swap, once.
      if (calls === 1) window.localStorage.setItem(STORAGE_KEY, JSON.stringify({ ...state, savedEdits: 5, revision: 2 }))
      return { ...state, agentTasksDone: state.agentTasksDone + 1 }
    })

    expect(calls).toBe(2)
    expect(JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? 'null')).toMatchObject({ savedEdits: 5, agentTasksDone: 1, revision: 3 })
  })

  it('lets one of two tabs claim the same tip and keeps both tabs\' counts, writing only under the Web Lock', async () => {
    const { locks, writesHeld } = webLocks()
    const first = await openWindow()
    const second = await openWindow()

    const [firstClaim, secondClaim] = await Promise.all([
      first.claimDesktopState((state) => withTip(state, 'kit-commands')),
      second.claimDesktopState((state) => withTip(state, 'kit-commands')),
      first.recordSavedEdit(now),
      second.recordAgentTaskDone(now),
    ])

    expect([firstClaim, secondClaim].filter(Boolean)).toHaveLength(1)
    expect(JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? 'null'))
      .toMatchObject({ tips: { seen: ['kit-commands'] }, savedEdits: 1, agentTasksDone: 1, activeDays: 1, revision: 3 })
    expect(locks.request).toHaveBeenCalledWith(STORAGE_KEY, expect.any(Function))
    expect(writesHeld).toEqual([true, true, true])
  })

  it('takes a stored revision that is not a safe integer for revision 0', async () => {
    window.localStorage.setItem(STORAGE_KEY, '{ "savedEdits": 2, "revision": 9007199254740993 }')
    const service = await openWindow()

    await service.recordSavedEdit(now)

    expect(JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? 'null')).toMatchObject({ savedEdits: 3, revision: 1 })
  })

  it('reads the state again on the storage event of another tab', async () => {
    const service = await openWindow()
    await service.loadDesktopState()
    const stop = service.watchDesktopState()
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify({ savedEdits: 3, revision: 4 }))

    window.dispatchEvent(new StorageEvent('storage', { key: STORAGE_KEY }))
    await vi.waitFor(() => expect(service.desktopStateSnapshot()?.savedEdits).toBe(3))
    stop()
  })
})
