/**
 * The install-level usage state: how long and how much Kition has been used on this computer,
 * and what the proactive surfaces (Getting Started, tips, "what's new", the star prompt) have
 * shown. The desktop shell keeps it as plain JSON in the app data folder
 * (`kition.desktop.state.v1.json`); the web preview keeps it in localStorage. It stays on this
 * computer: nothing here is sent anywhere, whatever the usage-statistics setting says.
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

/** What changed the state, for subscribers that react to a value moment. */
export type DesktopStateCause = 'activity' | 'save' | 'agentTask' | 'update'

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

async function readStored(): Promise<unknown> {
  const bridge = getDesktopBridge()
  if (bridge?.ReadDesktopState) return (await bridge.ReadDesktopState())?.state ?? null
  if (typeof window === 'undefined' || !window.localStorage) return null
  try {
    const raw = window.localStorage.getItem(STATE_STORAGE_KEY)
    return raw ? JSON.parse(raw) : null
  } catch {
    return null
  }
}

async function writeStored(state: DesktopUsageState) {
  const bridge = getDesktopBridge()
  if (bridge?.WriteDesktopState) {
    await bridge.WriteDesktopState({ state })
    return
  }
  if (typeof window === 'undefined' || !window.localStorage) return
  window.localStorage.setItem(STATE_STORAGE_KEY, JSON.stringify(state))
}

let cached: DesktopUsageState | null = null
let queue: Promise<unknown> = Promise.resolve()
const listeners = new Set<Listener>()

/** The state as last read or written, or `null` before the first `loadDesktopState`. */
export function desktopStateSnapshot(): DesktopUsageState | null {
  return cached
}

/** The stored state, read once and then kept in memory. */
export async function loadDesktopState(): Promise<DesktopUsageState> {
  if (cached) return cached
  const loaded = normalizeDesktopState(await readStored())
  cached ??= loaded
  return cached
}

/**
 * Changes the state and stores it. Changes run one at a time, each on the stored state read again,
 * so another window's counts are kept.
 */
export function updateDesktopState(
  change: (state: DesktopUsageState) => DesktopUsageState,
  cause: DesktopStateCause = 'update',
): Promise<DesktopUsageState> {
  const run = queue.then(async () => {
    const current = normalizeDesktopState(await readStored())
    const next = normalizeDesktopState(change(current))
    await writeStored(next)
    cached = next
    listeners.forEach((listener) => listener(next, cause))
    return next
  })
  queue = run.catch(() => undefined)
  return run
}

/** Calls `listener` after each stored change; answers the function that stops it. */
export function subscribeDesktopState(listener: Listener): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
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
