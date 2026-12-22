import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { emptyDesktopState, localDayKey, normalizeDesktopState, withActivity, withAiChoice } from './desktopState'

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
      onboarding: {
        flowVersion: 2,
        closedAt: '2026-12-02T10:00:00.000Z',
        outcome: 'completed',
        checklist: { openFile: '2026-12-01T09:05:00.000Z', bad: 1 },
        aiChoice: 'localAgent',
        aiChoiceAt: '2026-12-01T09:01:00.000Z',
      },
      starPrompt: { completed: false, nextThreshold: 2, deferredUntil: '2026-12-20T00:00:00.000Z', askedCount: 1 },
      tips: { seen: ['kit-commands', 'kit-commands', 7] },
      whatsNewSeenVersion: '0.2.6',
    }
    expect(normalizeDesktopState(stored)).toEqual({
      ...stored,
      onboarding: { ...stored.onboarding, checklist: { openFile: '2026-12-01T09:05:00.000Z' } },
      tips: { seen: ['kit-commands'] },
    })
    expect(normalizeDesktopState({ activeDays: -1, savedEdits: 'many', lastActiveDay: 'today', onboarding: { outcome: 'maybe', aiChoice: 'cloud', aiChoiceAt: 7 }, starPrompt: { nextThreshold: 0 } }))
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

describe('the AI choice', () => {
  const now = new Date('2026-07-19T06:00:00Z')

  it('is unanswered on a new install, in every workspace, and names no workspace', () => {
    const state = emptyDesktopState()
    expect(state.onboarding.aiChoice).toBeNull()
    const chosen = withAiChoice(state, 'apiKey', now)
    expect(JSON.stringify(chosen)).not.toContain('Workspace')
    expect(Object.keys(chosen.onboarding).sort()).toEqual(['aiChoice', 'aiChoiceAt', 'checklist', 'closedAt', 'flowVersion', 'outcome'])
  })

  it('records the choice and when it was made', () => {
    expect(withAiChoice(emptyDesktopState(), 'localAgent', now).onboarding).toMatchObject({
      aiChoice: 'localAgent',
      aiChoiceAt: '2026-07-19T06:00:00.000Z',
    })
  })

  it('keeps an earlier choice when the question is put away with Not now', () => {
    const chosen = withAiChoice(emptyDesktopState(), 'account', now)
    const later = withAiChoice(chosen, 'notNow', new Date('2026-07-20T06:00:00Z'))
    expect(later.onboarding).toMatchObject({ aiChoice: 'account', aiChoiceAt: '2026-07-19T06:00:00.000Z' })
  })

  it('stores Not now as an answer that does not ask again', async () => {
    const { file, bridge } = fileBridge(null)
    window.kitionDesktop = bridge as never
    const service = await freshService()
    await service.recordAiChoice('notNow', now)
    expect(file.state).toMatchObject({ onboarding: { aiChoice: 'notNow', aiChoiceAt: '2026-07-19T06:00:00.000Z' } })
    expect(service.desktopStateSnapshot()?.onboarding.aiChoice).toBe('notNow')
    await service.recordAiChoice('apiKey', now)
    expect(file.state).toMatchObject({ onboarding: { aiChoice: 'apiKey' } })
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
  beforeEach(() => {
    window.sessionStorage.clear()
  })

  /** The file bridge of a desktop shell whose app session (one run of the app) is `run.id`. */
  function shell(initial: Record<string, unknown> | null) {
    const run = { id: '1000-1', startedAt: 1000 }
    const { file, bridge } = fileBridge(initial)
    const withSession = { ...bridge, DesktopSession: vi.fn(async () => ({ ...run })) }
    window.kitionDesktop = withSession as never
    return { file, bridge: withSession, run }
  }

  it('stores the version that runs, once a page, and answers whether another one ran last', async () => {
    const { file, bridge, run } = shell({})
    let service = await freshService()
    // A first launch, with no version stored and no use before this run, is no update.
    expect(await service.firstSessionAfterUpdate('0.2.5')).toBe(false)
    expect(file.state).toMatchObject({ lastRunVersion: '0.2.5' })
    expect(await service.firstSessionAfterUpdate('0.2.5')).toBe(false)
    expect(bridge.UpdateDesktopState).toHaveBeenCalledTimes(1)

    run.id = '2000-2'
    service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.5')).toBe(false)
    run.id = '3000-3'
    service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.6')).toBe(true)
    // The whole page stays the first after the update.
    expect(await service.firstSessionAfterUpdate('0.2.6')).toBe(true)
    expect(file.state).toMatchObject({ lastRunVersion: '0.2.6', updatedInSession: '3000-3' })
    run.id = '4000-4'
    service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.6')).toBe(false)
    // The update's run stays stored for the version.
    expect(file.state).toMatchObject({ lastRunVersion: '0.2.6', updatedInSession: '3000-3' })
  })

  it('keeps the updated run its own after a later run began: a window of it still open, reloaded, does not count as a later run', async () => {
    const { file, run } = shell({ lastRunVersion: '0.2.5' })
    run.id = '5000-5'
    let service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.6')).toBe(true)
    // The app quits and starts again (run 6000-6), while a workspace window of run 5000-5 stays open.
    run.id = '6000-6'
    service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.6')).toBe(false)
    // That window reloads: still the first session after the update.
    run.id = '5000-5'
    service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.6')).toBe(true)
    expect(file.state).toMatchObject({ lastRunVersion: '0.2.6', updatedInSession: '5000-5' })
    // The next update stores its own run.
    run.id = '7000-7'
    service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.7')).toBe(true)
    expect(file.state).toMatchObject({ lastRunVersion: '0.2.7', updatedInSession: '7000-7' })
  })

  it.each([
    ['a launch before this run', { firstLaunchAt: '1970-01-01T00:00:00.500Z' }],
    ['saved edits', { savedEdits: 4 }],
    ['clean agent tasks', { agentTasksDone: 1 }],
  ])('is the first session after the update that brings the version field, for a state with %s', async (_what, used) => {
    const { file, run } = shell(used)
    let service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.8')).toBe(true)
    expect(file.state).toMatchObject({ ...used, lastRunVersion: '0.2.8', updatedInSession: run.id })
    // Its reloads too; the next run is not.
    service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.8')).toBe(true)
    run.id = '7000-7'
    service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.8')).toBe(false)
  })

  it('is no update for a first launch stored in this run', async () => {
    shell({ firstLaunchAt: '1970-01-01T00:00:01.500Z', activeDays: 1 })
    const service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.8')).toBe(false)
  })

  it('is one run of the app: a reload or another window of the updated run is still the first after the update', async () => {
    const { file, run } = shell({ lastRunVersion: '0.2.5' })
    run.id = '5000-5'
    let service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.6')).toBe(true)
    // A reload, or a second window, of the same run.
    service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.6')).toBe(true)
    service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.6')).toBe(true)
    expect(file.state).toMatchObject({ lastRunVersion: '0.2.6', updatedInSession: '5000-5' })
    // The next run is not.
    run.id = '6000-6'
    service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.6')).toBe(false)
  })

  it('counts as after an update when the state cannot be stored', async () => {
    const { bridge } = shell(null)
    bridge.UpdateDesktopState.mockRejectedValueOnce(new Error('disk full'))
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const service = await freshService()
    expect(await service.firstSessionAfterUpdate('0.2.5')).toBe(true)
  })

  it('keeps a stored version and session and drops broken ones', () => {
    expect(normalizeDesktopState({ lastRunVersion: '0.2.5' }).lastRunVersion).toBe('0.2.5')
    expect(normalizeDesktopState({ updatedInSession: '1000-1' }).updatedInSession).toBe('1000-1')
    expect(normalizeDesktopState({ lastRunVersion: 5, updatedInSession: 7 })).toEqual(emptyDesktopState())
    expect(normalizeDesktopState({ lastRunVersion: ' ', updatedInSession: '' })).toEqual(emptyDesktopState())
  })
})

describe('the app session', () => {
  beforeEach(() => {
    window.sessionStorage.clear()
  })

  it('is the desktop shell’s run of the app', async () => {
    window.kitionDesktop = { DesktopSession: vi.fn(async () => ({ id: '1766-42', startedAt: 1766 })) } as never
    const service = await freshService()
    expect(await service.appSession()).toEqual({ id: '1766-42', startedAt: 1766 })
  })

  it('is kept per tab in the web preview', async () => {
    let service = await freshService()
    const first = await service.appSession()
    expect(first.id).toMatch(/^\d+-\w+$/)
    expect(first.startedAt).toBe(Math.floor(performance.timeOrigin))
    // A reload of the tab keeps it.
    service = await freshService()
    expect(await service.appSession()).toEqual(first)
  })

  it('is never a window’s own on the desktop: a shell that cannot answer fails, and nothing proactive counts on the run', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const { file, bridge } = fileBridge({ lastRunVersion: '0.2.5', firstLaunchAt: '2026-12-01T09:00:00.000Z' })
    const session = vi.fn(async (): Promise<unknown> => {
      throw new Error('command desktop_session not found')
    })
    window.kitionDesktop = { ...bridge, DesktopSession: session } as never
    let service = await freshService()
    await expect(service.appSession()).rejects.toThrow('desktop_session')
    // Treated as the first session after an update, and nothing stored for it.
    expect(await service.firstSessionAfterUpdate('0.2.5')).toBe(true)
    expect(file.state).toEqual({ lastRunVersion: '0.2.5', firstLaunchAt: '2026-12-01T09:00:00.000Z' })
    expect(window.sessionStorage.length).toBe(0)

    // A shell that answers no session fails too; the next ask reads it again.
    service = await freshService()
    session.mockResolvedValueOnce({ id: 7 })
    await expect(service.appSession()).rejects.toThrow('no app session')
    session.mockResolvedValueOnce({ id: '1766-42', startedAt: 1766 })
    expect(await service.appSession()).toEqual({ id: '1766-42', startedAt: 1766 })
  })

  it('is never a window’s own on a desktop shell without the session command: nothing proactive counts on the run', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const { file, bridge } = fileBridge({ lastRunVersion: '0.2.5', firstLaunchAt: '2026-12-01T09:00:00.000Z' })
    window.kitionDesktop = bridge as never
    const service = await freshService()
    await expect(service.appSession()).rejects.toThrow('no app session command')
    expect(await service.firstSessionAfterUpdate('0.2.5')).toBe(true)
    expect(file.state).toEqual({ lastRunVersion: '0.2.5', firstLaunchAt: '2026-12-01T09:00:00.000Z' })
    expect(window.sessionStorage.length).toBe(0)
  })
})

describe('the features a tip is about', () => {
  it('stores each used feature once, and keeps the list only when it has one', async () => {
    const { file, bridge } = fileBridge({ tips: { seen: ['aiHistory'] } })
    window.kitionDesktop = bridge as never
    const service = await freshService()
    await service.recordFeatureUsed('history')
    await service.recordFeatureUsed('history')
    await service.recordFeatureUsed('commandPalette')
    expect(file.state).toMatchObject({ tips: { seen: ['aiHistory'], featuresUsed: ['history', 'commandPalette'] } })
    expect(bridge.UpdateDesktopState).toHaveBeenCalledTimes(2)

    expect(normalizeDesktopState({ tips: { seen: [], featuresUsed: ['history', 'history', 3] } }).tips).toEqual({ seen: [], featuresUsed: ['history'] })
    expect(normalizeDesktopState({ tips: { seen: [], featuresUsed: [] } })).toEqual(emptyDesktopState())
  })
})

describe('the first session', () => {
  it('is the run of the app in which Kition first ran, or one before any run', async () => {
    const { inFirstSession } = await freshService()
    const start = Date.parse('2026-12-20T09:00:00.000Z')
    const state = (firstLaunchAt: string | null) => ({ ...emptyDesktopState(), firstLaunchAt })
    expect(inFirstSession(state(null), start)).toBe(true)
    expect(inFirstSession(state('2026-12-20T09:00:00.000Z'), start)).toBe(true)
    expect(inFirstSession(state('2026-12-20T09:05:00.000Z'), start)).toBe(true)
    expect(inFirstSession(state('soon'), start)).toBe(true)
    expect(inFirstSession(state('2026-12-20T08:59:59.999Z'), start)).toBe(false)
  })
})

describe('the sessions that showed a tip', () => {
  it('keeps each session once, the latest 16, and drops a broken one', () => {
    expect(normalizeDesktopState({ tips: { seen: ['aiHistory'], shownInSessions: ['1000-1', '1000-1', 4, '2000-1'] } }).tips).toEqual({ seen: ['aiHistory'], shownInSessions: ['1000-1', '2000-1'] })
    const many = Array.from({ length: 20 }, (_, run) => `run-${run}`)
    expect(normalizeDesktopState({ tips: { seen: [], shownInSessions: many } }).tips.shownInSessions).toEqual(many.slice(-16))
    expect(normalizeDesktopState({ tips: { seen: [], shownInSessions: '1000-1' } })).toEqual(emptyDesktopState())
  })
})

describe('the update confirmed', () => {
  beforeEach(() => {
    window.sessionStorage.clear()
  })

  function shell(initial: Record<string, unknown> | null) {
    const run = { id: '1000-1', startedAt: 1000 }
    const { file, bridge } = fileBridge(initial)
    const withSession = { ...bridge, DesktopSession: vi.fn(async () => ({ ...run })) }
    window.kitionDesktop = withSession as never
    return { file, bridge: withSession, run }
  }

  it('names the version the run updated from, in every window and reload of that run, and in no later run', async () => {
    const { file, run } = shell({ lastRunVersion: '0.2.5', firstLaunchAt: '1970-01-01T00:00:00.500Z' })
    run.id = '5000-5'
    let service = await freshService()
    expect(await service.confirmedUpdate('0.2.6')).toEqual({ from: '0.2.5' })
    expect(file.state).toMatchObject({ lastRunVersion: '0.2.6', updatedInSession: '5000-5', updatedFromVersion: '0.2.5' })
    service = await freshService()
    expect(await service.confirmedUpdate('0.2.6')).toEqual({ from: '0.2.5' })
    expect(await service.firstSessionAfterUpdate('0.2.6')).toBe(true)
    run.id = '6000-6'
    service = await freshService()
    expect(await service.confirmedUpdate('0.2.6')).toBeNull()
    // The next update names its own.
    run.id = '7000-7'
    service = await freshService()
    expect(await service.confirmedUpdate('0.2.7')).toEqual({ from: '0.2.6' })
  })

  it('names none for the update that brings the version field', async () => {
    shell({ savedEdits: 4 })
    const service = await freshService()
    expect(await service.confirmedUpdate('0.2.8')).toEqual({ from: null })
  })

  it('confirms no update when the state cannot be stored, while the star prompt still counts the run as one', async () => {
    const { bridge } = shell({ lastRunVersion: '0.2.6', firstLaunchAt: '1970-01-01T00:00:00.500Z' })
    bridge.UpdateDesktopState.mockRejectedValue(new Error('disk full'))
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const service = await freshService()
    expect(await service.confirmedUpdate('0.2.6')).toBeNull()
    expect(await service.firstSessionAfterUpdate('0.2.6')).toBe(true)
  })

  it('confirms none without an app session', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const { bridge } = fileBridge({ lastRunVersion: '0.2.5' })
    window.kitionDesktop = bridge as never
    const service = await freshService()
    expect(await service.confirmedUpdate('0.2.6')).toBeNull()
  })

  it('keeps a stored version updated from and drops a broken one', () => {
    expect(normalizeDesktopState({ updatedFromVersion: '0.2.5' }).updatedFromVersion).toBe('0.2.5')
    expect(normalizeDesktopState({ updatedFromVersion: 5 })).toEqual(emptyDesktopState())
  })
})
