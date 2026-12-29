/**
 * The install-level usage state: how long and how much Kition has been used on this computer,
 * and what the proactive surfaces (Getting Started, tips, "what's new", the star prompt) have
 * shown. The desktop shell keeps it as plain JSON in the app data folder
 * (`kition.desktop.state.v1.json`); the web preview keeps it in localStorage. It stays on this
 * computer: nothing here is sent anywhere, whatever the usage-statistics setting says.
 *
 * Every Kition window (each workspace window has a page of its own) shares the one state, so a change
 * is a compare-and-swap on the state's revision: `updateDesktopState` and `claimDesktopState` read
 * the stored state, apply a pure change to it and store the result only if no other window stored
 * in between; otherwise they apply the change again to what that window stored, until it is
 * stored. The shell swaps under a lock across processes, the web preview under a Web Lock. A
 * window learns of another's changes when it reads again: on focus, when it becomes visible,
 * through the `storage` event in the web preview (`watchDesktopState`), before each change, and on
 * `refreshDesktopState`.
 */
import { getDesktopBridge } from '@/services/desktopClient/bridge'

const STATE_STORAGE_KEY = 'kition.desktop.state.v1'

export type DesktopOnboardingOutcome = 'completed' | 'dismissed'

/**
 * The Getting Started checklist's items, in the order it lists them: each is checked off when the
 * person does the real thing. The checklist itself is `src/features/checklist/`.
 */
export const CHECKLIST_ITEMS = ['openFile', 'editAndSave', 'commandPalette', 'agentChange', 'history', 'secondKind'] as const
export type ChecklistItem = typeof CHECKLIST_ITEMS[number]

/**
 * How the person chose to use AI, the first time AI Chat asked: a Kition account, their own API
 * key, an agent on this computer, or not now.
 */
export type DesktopAiChoice = 'account' | 'apiKey' | 'localAgent' | 'notNow'

const AI_CHOICES: readonly DesktopAiChoice[] = ['account', 'apiKey', 'localAgent', 'notNow']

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
    /**
     * The kinds of document opened (the name of the kit that opened each), kept until a second
     * kind checks off `secondKind`; absent before the first.
     */
    openedKinds?: string[]
    /** When the person hid the checklist from the workspace's home (ISO 8601); absent while it shows. */
    checklistHiddenAt?: string
    /** How the person chose to use AI in AI Chat; `null` until they chose. */
    aiChoice: DesktopAiChoice | null
    /** When they chose (ISO 8601). */
    aiChoiceAt: string | null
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
    /**
     * The features a tip is about that the person has used (`commandPalette`, `history`): a tip
     * about one of them is skipped. Absent until the first is used.
     */
    featuresUsed?: string[]
    /**
     * The app sessions (`appSession`) in which a tip showed, the latest last (at most
     * `TIP_SESSIONS_KEPT`): one tip a session, also in a window of an older run still open.
     */
    shownInSessions?: string[]
  }
  /** The app version whose "what's new" the person has seen. */
  whatsNewSeenVersion: string | null
  /**
   * The app version that ran last on this computer, stored at each launch: another version at a
   * launch means this is the first session after an update. Absent before the first such launch.
   */
  lastRunVersion?: string
  /**
   * The app session (`appSession`) in which `lastRunVersion` first ran after another version: its
   * other windows and reloads are the first session after the update too. Absent otherwise.
   */
  updatedInSession?: string
  /**
   * The app version that ran last before `updatedInSession`'s update: an update to a later version
   * is an upgrade. Absent when the state stored none (written by a version before `lastRunVersion`).
   */
  updatedFromVersion?: string
}

/** How many of the latest sessions in which a tip showed are kept (`tips.shownInSessions`). */
export const TIP_SESSIONS_KEPT = 16

/**
 * What changed the state, for subscribers that react to a value moment. `refresh`: another window
 * changed it, and this one read it again.
 */
export type DesktopStateCause = 'activity' | 'save' | 'agentTask' | 'checklist' | 'update' | 'refresh'

type Listener = (state: DesktopUsageState, cause: DesktopStateCause) => void

export function emptyDesktopState(): DesktopUsageState {
  return {
    firstLaunchAt: null,
    activeDays: 0,
    lastActiveDay: null,
    savedEdits: 0,
    agentTasksDone: 0,
    onboarding: { flowVersion: 0, closedAt: null, outcome: null, checklist: {}, aiChoice: null, aiChoiceAt: null },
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

/** A stored list of names, each once. */
function names(value: unknown) {
  return Array.isArray(value) ? Array.from(new Set(value.filter((name): name is string => typeof name === 'string'))) : []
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
  const openedKinds = Array.isArray(onboarding.openedKinds)
    ? Array.from(new Set(onboarding.openedKinds.filter((kind): kind is string => typeof kind === 'string' && kind.trim() !== '')))
    : []
  const checklistHiddenAt = text(onboarding.checklistHiddenAt)
  const threshold = typeof starPrompt.nextThreshold === 'number' && Number.isFinite(starPrompt.nextThreshold) && starPrompt.nextThreshold > 0
    ? starPrompt.nextThreshold
    : empty.starPrompt.nextThreshold
  const lastRunVersion = text(stored.lastRunVersion)
  const updatedInSession = text(stored.updatedInSession)
  const featuresUsed = names(tips.featuresUsed)
  const shownInSessions = names(tips.shownInSessions).slice(-TIP_SESSIONS_KEPT)
  const updatedFromVersion = text(stored.updatedFromVersion)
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
      ...(openedKinds.length ? { openedKinds } : {}),
      ...(checklistHiddenAt ? { checklistHiddenAt } : {}),
      aiChoice: AI_CHOICES.find((choice) => choice === onboarding.aiChoice) ?? null,
      aiChoiceAt: text(onboarding.aiChoiceAt),
    },
    starPrompt: {
      completed: starPrompt.completed === true,
      nextThreshold: threshold,
      deferredUntil: text(starPrompt.deferredUntil),
      askedCount: count(starPrompt.askedCount),
    },
    tips: { seen: names(tips.seen), ...(featuresUsed.length ? { featuresUsed } : {}), ...(shownInSessions.length ? { shownInSessions } : {}) },
    whatsNewSeenVersion: text(stored.whatsNewSeenVersion),
    ...(lastRunVersion ? { lastRunVersion } : {}),
    ...(updatedInSession ? { updatedInSession } : {}),
    ...(updatedFromVersion ? { updatedFromVersion } : {}),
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

/** The state with checklist item `item` done at `now`; an item done before keeps its first time. */
export function withChecklistItem(state: DesktopUsageState, item: ChecklistItem, now: Date): DesktopUsageState {
  if (state.onboarding.checklist[item]) return state
  return { ...state, onboarding: { ...state.onboarding, checklist: { ...state.onboarding.checklist, [item]: now.toISOString() } } }
}

/**
 * The state after the person answered "Choose how to use AI" at `now`. Not now after an earlier
 * choice keeps that choice: it only puts the question away again.
 */
export function withAiChoice(state: DesktopUsageState, choice: DesktopAiChoice, now: Date): DesktopUsageState {
  if (choice === 'notNow' && state.onboarding.aiChoice) return state
  return { ...state, onboarding: { ...state.onboarding, aiChoice: choice, aiChoiceAt: now.toISOString() } }
}

/**
 * The state after the person had a document of `kind` (the name of the kit that opens it) in front
 * of them: a kind other than the first checks off `secondKind`, after which the kinds are no longer
 * kept. `openFile` is not touched (the document in front when they look for a second kind).
 */
export function withOpenedKind(state: DesktopUsageState, kind: string | null, now: Date): DesktopUsageState {
  if (!kind || state.onboarding.checklist.secondKind) return state
  const kinds = state.onboarding.openedKinds ?? []
  if (kinds.includes(kind)) return state
  if (kinds.length === 0) return { ...state, onboarding: { ...state.onboarding, openedKinds: [kind] } }
  const { openedKinds: _done, ...onboarding } = withChecklistItem(state, 'secondKind', now).onboarding
  return { ...state, onboarding }
}

/**
 * The state after a document of `kind` (the name of the kit that opened it) was opened: `openFile`
 * is done, and its kind counts for `secondKind` (`withOpenedKind`). A file no kit opens (`kind`
 * null) counts only as an opened file.
 */
export function withOpenedDocument(state: DesktopUsageState, kind: string | null, now: Date): DesktopUsageState {
  return withOpenedKind(withChecklistItem(state, 'openFile', now), kind, now)
}

/** The state with the checklist hidden from the workspace's home at `now`, or shown again (`null`). */
export function withChecklistHidden(state: DesktopUsageState, hiddenAt: Date | null): DesktopUsageState {
  const { checklistHiddenAt: _hidden, ...onboarding } = state.onboarding
  return { ...state, onboarding: hiddenAt ? { ...onboarding, checklistHiddenAt: hiddenAt.toISOString() } : onboarding }
}

/** The stored state and its revision, which a change names (compare-and-swap). */
type Stored = { state: DesktopUsageState; revision: number }

/** A swap's answer: stored (with the new revision), or lost to another window (what is stored now). */
type Swap = { written: boolean; stored: Stored }

/**
 * The largest revision: JavaScript's largest safe integer, so the renderer and the shell compare
 * every revision exactly. A stored revision outside 0..MAX_REVISION is revision 0, on both sides.
 */
const MAX_REVISION = Number.MAX_SAFE_INTEGER

/** The Web Lock that orders the web preview's swaps across its tabs (the origin's lock of this name). */
const STATE_LOCK = STATE_STORAGE_KEY

function revisionOf(value: unknown) {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 ? value : 0
}

/** The revision a stored change gets: one more, and 1 after the largest (as the shell does). */
function nextRevision(revision: number) {
  return revision >= MAX_REVISION ? 1 : revision + 1
}

function stored(raw: unknown, revision: unknown): Stored {
  return { state: normalizeDesktopState(raw), revision: revisionOf(revision) }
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

/** The web preview's compare-and-swap on localStorage: the read, the comparison and the write. */
function swapLocal(expected: number, next: DesktopUsageState): Swap {
  const current = readLocal()
  if (current.revision !== expected) return { written: false, stored: current }
  const revision = nextRevision(expected)
  window.localStorage.setItem(STATE_STORAGE_KEY, JSON.stringify({ ...next, revision }))
  return { written: true, stored: { state: next, revision } }
}

/**
 * Stores `next` if the stored revision is still `expected`; otherwise answers what is stored now.
 * `null`: there is nowhere to store it (neither the desktop shell nor localStorage).
 *
 * The web preview swaps under the origin's Web Lock, so no other tab reads or writes the state
 * between this tab's comparison and its write. The web preview is a development and preview
 * surface: in a browser without Web Locks (an origin that is not secure), it swaps without that
 * lock, and two tabs writing at the same moment can still lose one change.
 */
async function swapStored(expected: number, next: DesktopUsageState): Promise<Swap | null> {
  const bridge = getDesktopBridge()
  if (bridge?.UpdateDesktopState) {
    const answer = await bridge.UpdateDesktopState({ expected_revision: expected, state: next })
    return { written: answer?.written === true, stored: stored(answer?.state, answer?.revision) }
  }
  if (!hasLocalStorage()) return null
  const locks = (navigator as { locks?: LockManager }).locks
  return locks ? locks.request(STATE_LOCK, () => swapLocal(expected, next)) : swapLocal(expected, next)
}

let cached: Stored | null = null
let queue: Promise<unknown> = Promise.resolve()
const listeners = new Set<Listener>()

/** Tells every subscriber; one that throws neither stops the others nor fails the change. */
function notify(state: DesktopUsageState, cause: DesktopStateCause) {
  listeners.forEach((listener) => {
    try {
      listener(state, cause)
    } catch (error) {
      console.error('[desktop-state] a subscriber failed', error)
    }
  })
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

/** The wait before a lost change is tried again: random, up to 2^attempt ms and at most 200 ms, so busy windows part. */
function backoff(attempt: number) {
  const ceiling = Math.min(200, 2 ** attempt)
  return new Promise<void>((resolve) => setTimeout(resolve, Math.random() * ceiling))
}

/**
 * Applies `change` to the stored state and stores its answer with a compare-and-swap, applying it
 * again to what another window stored first, until it is stored: a lost swap means another window
 * stored, so the windows as a whole move on, and a window that keeps losing waits longer each time.
 * Subscribers hear what another window stored (`refresh`) before this window's change (`cause`).
 * Answers the stored state, `declined` when `change` answers `null` (nothing is stored), or
 * `unstored` when there is nowhere to store it.
 */
async function swapIn(
  change: (state: DesktopUsageState) => DesktopUsageState | null,
  cause: DesktopStateCause,
): Promise<DesktopUsageState | 'declined' | 'unstored'> {
  let current = await readStored()
  for (let attempt = 0; ; attempt += 1) {
    learn(current)
    const proposed = change(current.state)
    if (proposed === null) return 'declined'
    const answer = await swapStored(current.revision, normalizeDesktopState(proposed))
    if (answer === null) return 'unstored'
    if (answer.written) {
      cached = answer.stored
      notify(answer.stored.state, cause)
      return answer.stored.state
    }
    if (answer.stored.revision === current.revision) {
      throw new Error(`the desktop state was not stored at revision ${current.revision}, and no other window stored it`)
    }
    current = answer.stored
    await backoff(attempt)
  }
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
 * are kept). Changes in this window run one at a time. It fails when the state cannot be stored:
 * the shell's error, or nowhere to store it.
 */
export function updateDesktopState(
  change: (state: DesktopUsageState) => DesktopUsageState,
  cause: DesktopStateCause = 'update',
): Promise<DesktopUsageState> {
  return serially(async () => {
    const result = await swapIn(change, cause)
    // `change` never declines.
    if (typeof result === 'string') throw new Error('there is nowhere to store the desktop state')
    return result
  })
}

/**
 * Changes the state only when `claim` answers a next state for the state stored now; `null`
 * declines and stores nothing. Answers whether this window's change was stored: `false` too when
 * there is nowhere to store it. `claim` must be pure: it runs again on what another window stored
 * first, so of two windows claiming the same thing (a tip, a prompt) only one gets `true`. For
 * what shows once: the window that claimed it shows it.
 */
export function claimDesktopState(
  claim: (state: DesktopUsageState) => DesktopUsageState | null,
  cause: DesktopStateCause = 'update',
): Promise<boolean> {
  return serially(async () => typeof (await swapIn(claim, cause)) !== 'string')
}

/**
 * Waits until the changes this window started are stored (or failed), at most `timeoutMs`: before
 * the window closes or Kition quits, so that a milestone recorded just before is not lost.
 */
export function whenDesktopStateStored(timeoutMs = 3000): Promise<void> {
  return new Promise((resolve) => {
    const timer = setTimeout(resolve, timeoutMs)
    void queue.then(() => {
      clearTimeout(timer)
      resolve()
    })
  })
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

/**
 * A document saved successfully (also activity), and the checklist item `item` that save checks off,
 * if any: one change, so that quitting right after the save keeps both or neither.
 */
export function recordSavedEdit(now = new Date(), item: ChecklistItem | null = null) {
  return quietly(updateDesktopState((state) => {
    const active = withActivity(state, now)
    const saved = { ...active, savedEdits: active.savedEdits + 1 }
    return item ? withChecklistItem(saved, item, now) : saved
  }, 'save'))
}

/** An agent turn that ended without an error (also activity). */
export function recordAgentTaskDone(now = new Date()) {
  return quietly(updateDesktopState((state) => {
    const active = withActivity(state, now)
    return { ...active, agentTasksDone: active.agentTasksDone + 1 }
  }, 'agentTask'))
}

/** Changes the state only when `change` changes what was last read: a done item is not written again. */
function changeIfNeeded(change: (state: DesktopUsageState) => DesktopUsageState, cause: DesktopStateCause) {
  const known = cached?.state
  if (known && change(known) === known) return Promise.resolve(known)
  return quietly(updateDesktopState((state) => change(state), cause))
}

/** The person did what checklist item `item` asks (kept on this computer only). */
export function recordChecklistItem(item: ChecklistItem, now = new Date()) {
  return changeIfNeeded((state) => withChecklistItem(state, item, now), 'checklist')
}

/** The person opened a document of `kind` (the name of the kit that opened it; `null` for none). */
export function recordOpenedDocument(kind: string | null, now = new Date()) {
  return changeIfNeeded((state) => withOpenedDocument(state, kind, now), 'checklist')
}

/** The person has a document of `kind` in front of them (not an open: "open a file" is not checked off). */
export function recordOpenedKind(kind: string | null, now = new Date()) {
  return changeIfNeeded((state) => withOpenedKind(state, kind, now), 'checklist')
}

/**
 * Hides the checklist from the workspace's home, or shows it there again; its items stay as they
 * are. Rejects when the state could not be stored, so that the switch can say so.
 */
export function setChecklistHidden(hidden: boolean, now = new Date()) {
  return updateDesktopState((state) => withChecklistHidden(state, hidden ? now : null), 'checklist')
}

/**
 * The person used a feature a tip is about (`commandPalette`, `history`): the tips about it are
 * skipped from now on. Stored once; a feature already stored changes nothing.
 */
export function recordFeatureUsed(feature: string) {
  if (cached?.state.tips.featuresUsed?.includes(feature)) return Promise.resolve(cached.state)
  return quietly(updateDesktopState((state) => {
    const used = state.tips.featuresUsed ?? []
    return used.includes(feature) ? state : { ...state, tips: { ...state.tips, featuresUsed: [...used, feature] } }
  }))
}

/**
 * One run of Kition: from the start of the app's first process until it quits. Every window and
 * every reload of a window in that run share it (a workspace window's process inherits it), so a
 * "session" rule holds for the run, not for one page load.
 */
export type AppSession = {
  /** Unique to this run. */
  id: string
  /** When the run began (ms since the epoch). */
  startedAt: number
}

const SESSION_STORAGE_KEY = 'kition.desktop.session.v1'

function appSessionFrom(value: unknown): AppSession | null {
  const stored = record(value)
  return typeof stored.id === 'string' && stored.id.trim() && typeof stored.startedAt === 'number' && Number.isFinite(stored.startedAt)
    ? { id: stored.id, startedAt: stored.startedAt }
    : null
}

/** The web preview's session: this tab's, kept in sessionStorage so a reload stays in it. */
function tabSession(): AppSession {
  const startedAt = Math.floor(typeof performance === 'undefined' ? Date.now() : performance.timeOrigin)
  const fresh = { id: `${startedAt}-${Math.random().toString(36).slice(2, 10)}`, startedAt }
  try {
    const kept = appSessionFrom(JSON.parse(window.sessionStorage.getItem(SESSION_STORAGE_KEY) ?? 'null'))
    if (kept) return kept
    window.sessionStorage.setItem(SESSION_STORAGE_KEY, JSON.stringify(fresh))
  } catch {
    // No sessionStorage: the session is this page's load.
  }
  return fresh
}

let session: Promise<AppSession> | null = null

/** The desktop shell's run of the app; it fails when the shell cannot answer. */
async function shellSession(bridge: NonNullable<ReturnType<typeof getDesktopBridge>>): Promise<AppSession> {
  if (!bridge.DesktopSession) throw new Error('the desktop shell has no app session command')
  const answered = appSessionFrom(await bridge.DesktopSession())
  if (!answered) throw new Error('the desktop shell answered no app session')
  return answered
}

/**
 * This run of Kition: the desktop shell answers it (one per run of the app); the web preview, which
 * has no shell, keeps one per tab in sessionStorage. On the desktop a shell that cannot answer, or
 * has no such command, rejects (and is asked again next time): a window must never take a session
 * of its own there, or it could undo a rule another window of the same run keeps.
 */
export function appSession(): Promise<AppSession> {
  if (session) return session
  const bridge = getDesktopBridge()
  const pending = bridge ? shellSession(bridge) : Promise.resolve(tabSession())
  session = pending
  pending.catch(() => {
    if (session === pending) session = null
  })
  return pending
}

/**
 * Whether this session (the run of the app that began at `sessionStart`, `appSession`) is the
 * person's first on this computer: Kition first ran at or after it, or has not run yet. A first
 * launch it cannot read counts as the first session, so nothing proactive counts on it.
 */
export function inFirstSession(state: DesktopUsageState, sessionStart: number): boolean {
  if (state.firstLaunchAt === null) return true
  const firstLaunch = Date.parse(state.firstLaunchAt)
  return Number.isNaN(firstLaunch) || firstLaunch >= sessionStart
}

/**
 * Whether the stored state is one of an install used before the run that began at `sessionStart`:
 * a run before this one, or a save or an agent task already counted.
 */
function usedBefore(state: DesktopUsageState, sessionStart: number): boolean {
  return !inFirstSession(state, sessionStart) || state.savedEdits > 0 || state.agentTasksDone > 0
}

/** What this page's launch read and stored (`launchRecord`). */
type LaunchRecord = {
  /** This session is the first after an update. */
  afterUpdate: boolean
  /** The version that ran before the update; `null` when none is known or it was no update. */
  from: string | null
}

let launch: { version: string; record: Promise<LaunchRecord> } | null = null

/**
 * The first call of a page stores `version` as the one that ran last and, when another version ran
 * last, the session as the update's (`updatedInSession`) with the version it updated from
 * (`updatedFromVersion`). Both stay stored for the version, so every window and reload of the
 * updated run reads the same, even one still open after a later run of the same version began. A
 * first launch is not an update. A state used before this run that stores no version is: it was
 * written by a version before this field, so this run is the first of the version that brought it.
 * It rejects when the app session or the state cannot be read or written.
 */
function launchRecord(version: string): Promise<LaunchRecord> {
  if (launch?.version === version) return launch.record
  const record = appSession().then(async ({ id, startedAt }) => {
    let answer: LaunchRecord = { afterUpdate: false, from: null }
    await updateDesktopState((state) => {
      const previous = state.lastRunVersion
      const updated = previous === undefined ? usedBefore(state, startedAt) : previous !== version
      const ours = updated || state.updatedInSession === id
      const from = updated ? previous : ours ? state.updatedFromVersion : undefined
      answer = { afterUpdate: ours, from: from ?? null }
      // The update's session is kept until the next update; stored normalized, an absent one is dropped.
      return {
        ...state,
        lastRunVersion: version,
        updatedInSession: updated ? id : state.updatedInSession,
        updatedFromVersion: updated ? previous : state.updatedFromVersion,
      }
    })
    return answer
  })
  launch = { version, record }
  return record
}

/**
 * Whether this session (this run of the app, `appSession`) is the first after an update: another
 * version ran last on this computer (`launchRecord`). When the app session or the state cannot be
 * read or written, it answers `true`, so nothing proactive counts on it.
 */
export function firstSessionAfterUpdate(version: string): Promise<boolean> {
  return launchRecord(version).then(
    ({ afterUpdate }) => afterUpdate,
    (error: unknown) => {
      console.warn('[desktop-state] could not read the app session or store the app version', error)
      return true
    },
  )
}

/**
 * The update this session is the first after, when there is positive evidence of one: `from` is the
 * version that ran before it (`null` when the state stored none). `null` when this session is no
 * such session, or when the app session or the state cannot be read or written: something that
 * shows only after an update shows nothing on a failure.
 */
export function confirmedUpdate(version: string): Promise<{ from: string | null } | null> {
  return launchRecord(version).then(
    ({ afterUpdate, from }) => (afterUpdate ? { from } : null),
    () => null,
  )
}

/** The person answered "Choose how to use AI" in AI Chat. */
export function recordAiChoice(choice: DesktopAiChoice, now = new Date()) {
  return quietly(updateDesktopState((state) => withAiChoice(state, choice, now)))
}
