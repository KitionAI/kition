/**
 * The install-level usage state: how long and how much Kition has been used on this computer,
 * and what the proactive surfaces (Getting Started, tips, "what's new", the star prompt) have
 * shown. The desktop shell keeps it as plain JSON in the app data folder
 * (`kition.desktop.state.v1.json`); the web preview keeps it in localStorage. It stays on this
 * computer: nothing here is sent anywhere, whatever the usage-statistics setting says.
 *
 * Every Kition window (each workspace window is its own process) shares the one state, so a change
 * is a compare-and-swap on the state's revision: `updateDesktopState` and `claimDesktopState` read
 * the stored state, apply a pure change to it and store the result only if no other window stored
 * in between; otherwise they apply the change again to what that window stored. A window learns of
 * another's changes when it reads again: on focus, when it becomes visible, through the `storage`
 * event in the web preview (`watchDesktopState`), before each change, and on `refreshDesktopState`.
 */
import { getDesktopBridge } from '@/services/desktopClient/bridge'

const STATE_STORAGE_KEY = 'kition.desktop.state.v1'

export type DesktopOnboardingOutcome = 'completed' | 'dismissed'

export type DesktopUsageState = {
  /** When Kition first ran on this computer (ISO 8601). */
  firstLaunchAt: string | null
  /** The number of distinct local days with activity. */
  activeDays: number
  /** The last local day with activity, `YYYY-MM-DD`. */
  lastActiveDay: string | null
  /** Documents saved successfully. */
  savedEdits: number
  /** Agent turns that ended without an error. */
  agentTasksDone: number
  onboarding: {
    /** The version of the onboarding flow the person last saw; 0 before any. */
    flowVersion: number
    /** When the person closed the onboarding flow (ISO 8601). */
    closedAt: string | null
    outcome: DesktopOnboardingOutcome | null
    /** Each checklist item done, by its id: when it was done (ISO 8601). */
    checklist: Record<string, string>
  }
  starPrompt: {
    /** Asked and answered for good: it never shows again. */
    completed: boolean
    /** The factor the prompt's usage thresholds are multiplied by; it grows each time it is put off. */
    nextThreshold: number
    /** Not shown before this time (ISO 8601). */
    deferredUntil: string | null
    askedCount: number
  }
  tips: {
    /** The ids of the tips shown. */
    seen: string[]
  }
  /** The app version whose "what's new" the person has seen. */
  whatsNewSeenVersion: string | null
}

/**
 * What changed the state, for subscribers that react to a value moment. `refresh`: another window
 * changed it, and this one read it again.
 */
export type DesktopStateCause = 'activity' | 'save' | 'agentTask' | 'update' | 'refresh'

type Listener = (state: DesktopUsageState, cause: DesktopStateCause) => void

export function emptyDesktopState(): DesktopUsageState {
  return {
    firstLaunchAt: null,
    activeDays: 0,
    lastActiveDay: null,
    savedEdits: 0,
    agentTasksDone: 0,
    onboarding: { flowVersion: 0, closedAt: null, outcome: null, checklist: {} },
    starPrompt: { completed: false, nextThreshold: 1, deferredUntil: null, askedCount: 0 },
    tips: { seen: [] },
    whatsNewSeenVersion: null,
  }
}

function record(value: unknown): Record<string, unknown> {
  return value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : {}
}

function count(value: unknown, fallback = 0) {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 ? Math.floor(value) : fallback
}

function text(value: unknown) {
  return typeof value === 'string' && value.trim() ? value : null
}

function day(value: unknown) {
  return typeof value === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(value) ? value : null
}

/** A stored object as a complete state: unknown or broken fields take their empty value. */
export function normalizeDesktopState(raw: unknown): DesktopUsageState {
  const empty = emptyDesktopState()
  const stored = record(raw)
  const onboarding = record(stored.onboarding)
  const starPrompt = record(stored.starPrompt)
  const tips = record(stored.tips)
  const outcome = onboarding.outcome === 'completed' || onboarding.outcome === 'dismissed' ? onboarding.outcome : null
  const checklist = Object.fromEntries(
    Object.entries(record(onboarding.checklist)).filter((entry): entry is [string, string] => typeof entry[1] === 'string'),
  )
  const threshold = typeof starPrompt.nextThreshold === 'number' && Number.isFinite(starPrompt.nextThreshold) && starPrompt.nextThreshold > 0
    ? starPrompt.nextThreshold
    : empty.starPrompt.nextThreshold
  return {
    firstLaunchAt: text(stored.firstLaunchAt),
    activeDays: count(stored.activeDays),
    lastActiveDay: day(stored.lastActiveDay),
    savedEdits: count(stored.savedEdits),
    agentTasksDone: count(stored.agentTasksDone),
    onboarding: {
      flowVersion: count(onboarding.flowVersion),
      closedAt: text(onboarding.closedAt),
      outcome,
      checklist,
    },
    starPrompt: {
      completed: starPrompt.completed === true,
      nextThreshold: threshold,
      deferredUntil: text(starPrompt.deferredUntil),
      askedCount: count(starPrompt.askedCount),
    },
    tips: { seen: Array.isArray(tips.seen) ? Array.from(new Set(tips.seen.filter((id): id is string => typeof id === 'string'))) : [] },
    whatsNewSeenVersion: text(stored.whatsNewSeenVersion),
  }
}

/** The calendar day of `date` as `YYYY-MM-DD`, in `timeZone` (the system's when not given). */
export function localDayKey(date: Date, timeZone?: string) {
  const parts = new Intl.DateTimeFormat('en-US', { timeZone, year: 'numeric', month: '2-digit', day: '2-digit' }).formatToParts(date)
  const part = (type: Intl.DateTimeFormatPartTypes) => parts.find((entry) => entry.type === type)?.value ?? ''
  return `${part('year')}-${part('month')}-${part('day')}`
}

/**
 * The state after activity at `now`: the first launch is set once, and a day counts once, when it
 * is later than the last active day (a clock or time zone moved back counts nothing).
 */
export function withActivity(state: DesktopUsageState, now: Date, timeZone?: string): DesktopUsageState {
  const today = localDayKey(now, timeZone)
  const newDay = state.lastActiveDay === null || today > state.lastActiveDay
  return {
    ...state,
    firstLaunchAt: state.firstLaunchAt ?? now.toISOString(),
    activeDays: newDay ? state.activeDays + 1 : state.activeDays,
    lastActiveDay: newDay ? today : state.lastActiveDay,
  }
}

/** The stored state and its revision, which a change names (compare-and-swap). */
type Stored = { state: DesktopUsageState; revision: number }

/** How many times a change is tried, each time on what another window stored first, before it fails. */
const MAX_ATTEMPTS = 8

function stored(raw: unknown, revision: unknown): Stored {
  return { state: normalizeDesktopState(raw), revision: count(revision) }
}

function readLocal(): Stored {
  try {
    const raw = window.localStorage.getItem(STATE_STORAGE_KEY)
    const parsed: unknown = raw ? JSON.parse(raw) : null
    return stored(parsed, record(parsed).revision)
  } catch {
    return stored(null, 0)
  }
}

function hasLocalStorage() {
  return typeof window !== 'undefined' && Boolean(window.localStorage)
}

async function readStored(): Promise<Stored> {
  const bridge = getDesktopBridge()
  if (bridge?.ReadDesktopState) {
    const answer = await bridge.ReadDesktopState()
    return stored(answer?.state, answer?.revision)
  }
  return hasLocalStorage() ? readLocal() : stored(null, 0)
}

/**
 * Stores `next` if the stored revision is still `expected`; otherwise answers what is stored now.
 * The web preview runs the same swap on localStorage: one read and one write in a single task, so
 * nothing of this page runs between them.
 */
async function swapStored(expected: number, next: DesktopUsageState): Promise<{ written: boolean; stored: Stored }> {
  const bridge = getDesktopBridge()
  if (bridge?.UpdateDesktopState) {
    const answer = await bridge.UpdateDesktopState({ expected_revision: expected, state: next })
    return { written: answer?.written === true, stored: stored(answer?.state, answer?.revision) }
  }
  if (!hasLocalStorage()) return { written: true, stored: { state: next, revision: expected + 1 } }
  const current = readLocal()
  if (current.revision !== expected) return { written: false, stored: current }
  const revision = expected + 1
  window.localStorage.setItem(STATE_STORAGE_KEY, JSON.stringify({ ...next, revision }))
  return { written: true, stored: { state: next, revision } }
}

let cached: Stored | null = null
let queue: Promise<unknown> = Promise.resolve()
const listeners = new Set<Listener>()

function notify(state: DesktopUsageState, cause: DesktopStateCause) {
  listeners.forEach((listener) => listener(state, cause))
}

/** Keeps a state read again; subscribers hear of it (`refresh`) when another window changed it. */
function learn(fresh: Stored) {
  const known = cached
  cached = fresh
  if (known && known.revision !== fresh.revision) notify(fresh.state, 'refresh')
}

/** Runs reads again and changes one at a time in this window. */
function serially<T>(work: () => Promise<T>): Promise<T> {
  const run = queue.then(work)
  queue = run.catch(() => undefined)
  return run
}

/**
 * Applies `change` to the stored state and stores its answer with a compare-and-swap, applying it
 * again to what another window stored first; `null` from `change` stores nothing.
 */
async function swapIn(
  change: (state: DesktopUsageState) => DesktopUsageState | null,
  cause: DesktopStateCause,
): Promise<DesktopUsageState | null> {
  let current = await readStored()
  for (let attempt = 0; attempt < MAX_ATTEMPTS; attempt += 1) {
    const proposed = change(current.state)
    if (proposed === null) {
      learn(current)
      return null
    }
    const answer = await swapStored(current.revision, normalizeDesktopState(proposed))
    if (answer.written) {
      cached = answer.stored
      notify(answer.stored.state, cause)
      return answer.stored.state
    }
    current = answer.stored
  }
  learn(current)
  throw new Error(`the desktop state kept changing in another window (${MAX_ATTEMPTS} attempts)`)
}

/** The state as last read or written, or `null` before the first `loadDesktopState`. */
export function desktopStateSnapshot(): DesktopUsageState | null {
  return cached?.state ?? null
}

/** The stored state, read once and then kept in memory (read again by `refreshDesktopState`). */
export async function loadDesktopState(): Promise<DesktopUsageState> {
  if (cached) return cached.state
  const loaded = await readStored()
  cached ??= loaded
  return cached.state
}

/**
 * Reads the stored state again, so this window sees what another one stored; subscribers hear of a
 * change with the cause `refresh`. Before a proactive surface decides from `desktopStateSnapshot`.
 */
export function refreshDesktopState(): Promise<DesktopUsageState> {
  return serially(async () => {
    learn(await readStored())
    return (cached ?? stored(null, 0)).state
  })
}

/**
 * Changes the state and stores it. `change` must be pure: it may run more than once, each time on
 * the stored state read again, until no other window stored in between (another window's counts
 * are kept). Changes in this window run one at a time; it fails after repeated conflicts.
 */
export function updateDesktopState(
  change: (state: DesktopUsageState) => DesktopUsageState,
  cause: DesktopStateCause = 'update',
): Promise<DesktopUsageState> {
  // `change` never declines, so a change that ends without an error was stored.
  return serially(async () => (await swapIn(change, cause)) as DesktopUsageState)
}

/**
 * Changes the state only when `claim` answers a next state for the state stored now; `null`
 * declines and stores nothing. Answers whether this window's change was stored. `claim` must be
 * pure: it runs again on what another window stored first, so of two windows claiming the same
 * thing (a tip, a prompt) only one gets `true`. For what shows once: the window that claimed it
 * shows it.
 */
export function claimDesktopState(
  claim: (state: DesktopUsageState) => DesktopUsageState | null,
  cause: DesktopStateCause = 'update',
): Promise<boolean> {
  return serially(async () => (await swapIn(claim, cause)) !== null)
}

/** Calls `listener` after each stored change; answers the function that stops it. */
export function subscribeDesktopState(listener: Listener): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/**
 * Reads the state again whenever another window may have changed it: when this window gets the
 * focus or becomes visible, and on the `storage` event of another tab (web preview). Answers the
 * function that stops it.
 */
export function watchDesktopState(): () => void {
  if (typeof window === 'undefined') return () => undefined
  const refresh = () => {
    refreshDesktopState().catch((error: unknown) => console.warn('[desktop-state] could not read the usage state', error))
  }
  const onVisibility = () => {
    if (document.visibilityState === 'visible') refresh()
  }
  const onStorage = (event: StorageEvent) => {
    if (event.key === STATE_STORAGE_KEY || event.key === null) refresh()
  }
  window.addEventListener('focus', refresh)
  document.addEventListener('visibilitychange', onVisibility)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener('focus', refresh)
    document.removeEventListener('visibilitychange', onVisibility)
    window.removeEventListener('storage', onStorage)
  }
}

function quietly(change: Promise<DesktopUsageState>) {
  return change.catch((error: unknown) => {
    console.warn('[desktop-state] could not store the usage state', error)
    return null
  })
}

/** Activity now: sets the first launch, and counts the day once. */
export function recordDesktopActivity(now = new Date()) {
  return quietly(updateDesktopState((state) => withActivity(state, now), 'activity'))
}

/** A document saved successfully (also activity). */
export function recordSavedEdit(now = new Date()) {
  return quietly(updateDesktopState((state) => {
    const active = withActivity(state, now)
    return { ...active, savedEdits: active.savedEdits + 1 }
  }, 'save'))
}

/** An agent turn that ended without an error (also activity). */
export function recordAgentTaskDone(now = new Date()) {
  return quietly(updateDesktopState((state) => {
    const active = withActivity(state, now)
    return { ...active, agentTasksDone: active.agentTasksDone + 1 }
  }, 'agentTask'))
}
