import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { emptyDesktopState, localDayKey, normalizeDesktopState, withActivity } from './desktopState'

type Service = typeof import('./desktopState')

async function freshService(): Promise<Service> {
  vi.resetModules()
  return import('./desktopState')
}

function fileBridge(initial: Record<string, unknown> | null) {
  const file = { state: initial, revision: 0 }
  const copy = () => (file.state === null ? null : structuredClone(file.state))
  const bridge = {
    ReadDesktopState: vi.fn(async () => ({ state: copy(), revision: file.revision })),
    UpdateDesktopState: vi.fn(async ({ expected_revision, state }: { expected_revision: number; state: Record<string, unknown> }) => {
      if (expected_revision !== file.revision) return { written: false, state: copy(), revision: file.revision }
      file.state = structuredClone(state)
      file.revision += 1
      return { written: true, state: copy(), revision: file.revision }
    }),
  }
  return { file, bridge }
}

beforeEach(() => {
  window.localStorage.clear()
})

afterEach(() => {
  delete (window as { kitionDesktop?: unknown }).kitionDesktop
  vi.restoreAllMocks()
})

describe('normalizeDesktopState', () => {
  it('starts from the empty state when there is no file', () => {
    expect(normalizeDesktopState(null)).toEqual(emptyDesktopState())
    expect(normalizeDesktopState(undefined)).toEqual(emptyDesktopState())
    expect(normalizeDesktopState([1, 2])).toEqual(emptyDesktopState())
  })

  it('keeps every valid field and empties broken ones', () => {
    const stored = {
      firstLaunchAt: '2026-12-01T09:00:00.000Z',
      activeDays: 4,
      lastActiveDay: '2026-12-05',
      savedEdits: 21,
      agentTasksDone: 3,
      onboarding: { flowVersion: 2, closedAt: '2026-12-02T10:00:00.000Z', outcome: 'completed', checklist: { openFile: '2026-12-01T09:05:00.000Z', bad: 1 } },
      starPrompt: { completed: false, nextThreshold: 2, deferredUntil: '2026-12-20T00:00:00.000Z', askedCount: 1 },
      tips: { seen: ['kit-commands', 'kit-commands', 7] },
      whatsNewSeenVersion: '0.2.6',
    }
    expect(normalizeDesktopState(stored)).toEqual({
      ...stored,
      onboarding: { ...stored.onboarding, checklist: { openFile: '2026-12-01T09:05:00.000Z' } },
      tips: { seen: ['kit-commands'] },
    })
    expect(normalizeDesktopState({ activeDays: -1, savedEdits: 'many', lastActiveDay: 'today', onboarding: { outcome: 'maybe' }, starPrompt: { nextThreshold: 0 } }))
      .toEqual(emptyDesktopState())
  })
})

describe('day counting', () => {
  it('reads the calendar day in the given time zone', () => {
    const instant = new Date('2026-12-18T23:30:00.000Z')
    expect(localDayKey(instant, 'UTC')).toBe('2026-12-18')
    expect(localDayKey(instant, 'Asia/Shanghai')).toBe('2026-12-19')
    expect(localDayKey(instant, 'America/Los_Angeles')).toBe('2026-12-18')
  })

  it('counts the first activity of each day once, across midnight', () => {
    const zone = 'Europe/Berlin'
    let state = withActivity(emptyDesktopState(), new Date('2026-12-18T20:00:00.000Z'), zone)
    expect(state).toMatchObject({ firstLaunchAt: '2026-12-18T20:00:00.000Z', activeDays: 1, lastActiveDay: '2026-12-18' })
    state = withActivity(state, new Date('2026-12-18T22:59:00.000Z'), zone)
    expect(state.activeDays).toBe(1)
    // 00:01 in Berlin is a new day there, while still 23:01 the day before in UTC.
    state = withActivity(state, new Date('2026-12-18T23:01:00.000Z'), zone)
    expect(state).toMatchObject({ firstLaunchAt: '2026-12-18T20:00:00.000Z', activeDays: 2, lastActiveDay: '2026-12-19' })
  })

  it('counts nothing when the clock or the time zone moves back a day', () => {
    const later = withActivity(emptyDesktopState(), new Date('2026-12-19T01:00:00.000Z'), 'Asia/Tokyo')
    expect(later.lastActiveDay).toBe('2026-12-19')
    const back = withActivity(later, new Date('2026-12-19T02:00:00.000Z'), 'America/New_York')
    expect(back).toMatchObject({ activeDays: 1, lastActiveDay: '2026-12-19' })
    const next = withActivity(back, new Date('2026-12-20T16:00:00.000Z'), 'America/New_York')
    expect(next).toMatchObject({ activeDays: 2, lastActiveDay: '2026-12-20' })
  })
})

describe('the stored state in the desktop app', () => {
  it('reads an empty state from a missing file and writes the counters through the shell', async () => {
    const { file, bridge } = fileBridge(null)
    window.kitionDesktop = bridge as never
    const service = await freshService()

    expect(await service.loadDesktopState()).toEqual(service.emptyDesktopState())
    const now = new Date('2026-12-18T09:00:00.000Z')
    await service.recordDesktopActivity(now)
    await service.recordSavedEdit(now)
    await service.recordAgentTaskDone(now)

    expect(file.state).toMatchObject({ firstLaunchAt: now.toISOString(), activeDays: 1, savedEdits: 1, agentTasksDone: 1 })
    expect(service.desktopStateSnapshot()).toEqual(file.state)
    expect(window.localStorage.length).toBe(0)
  })

  it('keeps counts another window stored in between', async () => {
    const now = new Date('2026-12-18T09:00:00.000Z')
    const { file, bridge } = fileBridge({ savedEdits: 2, lastActiveDay: localDayKey(now), activeDays: 1 })
    window.kitionDesktop = bridge as never
    const service = await freshService()
    expect((await service.loadDesktopState()).savedEdits).toBe(2)

    file.state = { ...file.state, savedEdits: 5 }
    await service.recordSavedEdit(now)
    expect(file.state).toMatchObject({ savedEdits: 6, activeDays: 1 })
  })

  it('runs changes one at a time and tells subscribers what changed', async () => {
    const { file, bridge } = fileBridge(null)
    window.kitionDesktop = bridge as never
    const service = await freshService()
    const causes: string[] = []
    const stop = service.subscribeDesktopState((_state, cause) => causes.push(cause))
    const now = new Date('2026-12-18T09:00:00.000Z')

    await Promise.all([service.recordSavedEdit(now), service.recordSavedEdit(now), service.recordAgentTaskDone(now)])
    await service.updateDesktopState((state) => ({ ...state, tips: { seen: [...state.tips.seen, 'kit-commands'] } }))
    stop()
    await service.recordSavedEdit(now)

    expect(file.state).toMatchObject({ savedEdits: 3, agentTasksDone: 1, activeDays: 1, tips: { seen: ['kit-commands'] } })
    expect(causes).toEqual(['save', 'save', 'agentTask', 'update'])
  })

  it('keeps going after a failed write', async () => {
    const { file, bridge } = fileBridge(null)
    bridge.UpdateDesktopState.mockRejectedValueOnce(new Error('disk full'))
    window.kitionDesktop = bridge as never
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const service = await freshService()
    const now = new Date('2026-12-18T09:00:00.000Z')

    expect(await service.recordSavedEdit(now)).toBeNull()
    await service.recordSavedEdit(now)
    expect(file.state).toMatchObject({ savedEdits: 1 })
  })
})

describe('the stored state in the web preview', () => {
  it('keeps the state in localStorage and makes no network request', async () => {
    const fetchSpy = vi.spyOn(globalThis, 'fetch')
    const service = await freshService()
    const now = new Date('2026-12-18T09:00:00.000Z')
    expect(await service.loadDesktopState()).toEqual(service.emptyDesktopState())
    await service.recordSavedEdit(now)

    const stored = JSON.parse(window.localStorage.getItem('kition.desktop.state.v1') ?? 'null')
    expect(stored).toMatchObject({ savedEdits: 1, activeDays: 1, firstLaunchAt: now.toISOString() })

    const reopened = await freshService()
    expect((await reopened.loadDesktopState()).savedEdits).toBe(1)
    expect(fetchSpy).not.toHaveBeenCalled()
  })

  it('starts empty from a broken stored value', async () => {
    window.localStorage.setItem('kition.desktop.state.v1', '{not json')
    const service = await freshService()
    expect(await service.loadDesktopState()).toEqual(service.emptyDesktopState())
  })
})

describe('the first session after an update', () => {
  it('stores the version that runs, once a session, and answers whether another one ran last', async () => {
    const { file, bridge } = fileBridge({ savedEdits: 4 })
    window.kitionDesktop = bridge as never
    let service = await freshService()
    // A state without a version (a first launch, or one before this field) is no update.
    expect(await service.firstSessionAfterUpdate('0.2.5')).toBe(false)
    expect(file.state).toMatchObject({ savedEdits: 4, lastRunVersion: '0.2.5' })
    expect(await service.firstSessionAfterUpdate('0.2.5')).toBe(false)
    expect(bridge.WriteDesktopState).toHaveBeenCalledTimes(1)

    service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.5')).toBe(false)
    service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.6')).toBe(true)
    // The whole session stays the first after the update.
    expect(await service.firstSessionAfterUpdate('0.2.6')).toBe(true)
    expect(file.state).toMatchObject({ lastRunVersion: '0.2.6' })
    service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.6')).toBe(false)
  })

  it('counts as after an update when the state cannot be stored', async () => {
    const { bridge } = fileBridge(null)
    bridge.WriteDesktopState.mockRejectedValueOnce(new Error('disk full'))
    window.kitionDesktop = bridge as never
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.5')).toBe(true)
  })

  it('keeps a stored version and drops a broken one', () => {
    expect(normalizeDesktopState({ lastRunVersion: '0.2.5' }).lastRunVersion).toBe('0.2.5')
    expect(normalizeDesktopState({ lastRunVersion: 5 })).toEqual(emptyDesktopState())
    expect(normalizeDesktopState({ lastRunVersion: ' ' })).toEqual(emptyDesktopState())
  })
})
