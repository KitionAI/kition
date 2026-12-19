/**
 * The one gate every proactive surface (Getting Started, tips, "what's new", the star prompt) goes
 * through: it shows a surface only at a quiet moment, and only one at a time.
 *
 * A quiet moment: no modal dialog open, Settings closed, onboarding and the first run closed, no
 * agent running, and no typing for `TYPING_QUIET_MS`.
 */

/** How long after the last key press the person counts as no longer typing. */
export const TYPING_QUIET_MS = 1200
/** How often a waiting surface checks again while the moment is not quiet. */
const RETRY_MS = 500

/** What keeps the moment from being quiet, besides a modal dialog and typing. */
export type ProactiveBusyReason = 'settings' | 'onboarding' | 'agent'

/** A surface's place in the gate: waiting, then shown, until it is released. */
export type ProactiveSurfaceHandle = {
  readonly id: string
  /** Whether the gate has shown the surface. */
  readonly shown: boolean
  /** Gives the place up: a waiting surface is never shown, a shown one lets the next surface show. */
  release: () => void
}

export type ProactiveGateEnvironment = {
  now: () => number
  /** Whether a modal dialog is open. */
  modalOpen: () => boolean
  /** Runs `run` after `ms`; answers the function that cancels it. */
  schedule: (run: () => void, ms: number) => () => void
}

type Entry = {
  handle: ProactiveSurfaceHandle
  show: () => void
  shown: boolean
  released: boolean
}

export function createProactiveGate(environment: ProactiveGateEnvironment) {
  const busy: Record<ProactiveBusyReason, number> = { settings: 0, onboarding: 0, agent: 0 }
  let lastInputAt = Number.NEGATIVE_INFINITY
  const waiting: Entry[] = []
  let active: Entry | null = null
  let cancelRetry: (() => void) | null = null

  const typingFor = () => TYPING_QUIET_MS - (environment.now() - lastInputAt)

  function isQuietMoment() {
    if (environment.modalOpen()) return false
    if (busy.settings > 0 || busy.onboarding > 0 || busy.agent > 0) return false
    return typingFor() <= 0
  }

  function retryLater(ms: number) {
    cancelRetry?.()
    cancelRetry = environment.schedule(() => {
      cancelRetry = null
      pump()
    }, ms)
  }

  function pump() {
    if (active || waiting.length === 0) {
      cancelRetry?.()
      cancelRetry = null
      return
    }
    if (!isQuietMoment()) {
      retryLater(Math.max(RETRY_MS, typingFor()))
      return
    }
    const next = waiting.shift()
    if (!next) return
    active = next
    next.shown = true
    try {
      next.show()
    } catch (error) {
      console.warn(`[proactive] surface ${next.handle.id} failed to show`, error)
      next.handle.release()
    }
  }

  function release(entry: Entry) {
    if (entry.released) return
    entry.released = true
    if (active === entry) {
      active = null
    } else {
      const index = waiting.indexOf(entry)
      if (index >= 0) waiting.splice(index, 1)
    }
    pump()
  }

  /**
   * Asks to show a surface: `show` runs at the next quiet moment when no other surface is shown,
   * in the order asked. A surface whose id is waiting or shown already answers that handle (its
   * first `show` stays). The surface calls `release` when it closes.
   */
  function requestSurface(id: string, show: () => void): ProactiveSurfaceHandle {
    const existing = active?.handle.id === id ? active : waiting.find((entry) => entry.handle.id === id)
    if (existing) return existing.handle
    const entry: Entry = {
      show,
      shown: false,
      released: false,
      handle: {
        id,
        get shown() {
          return entry.shown && !entry.released
        },
        release: () => release(entry),
      },
    }
    waiting.push(entry)
    pump()
    return entry.handle
  }

  /** Marks the moment busy for `reason` until the answered function is called (once). */
  function markBusy(reason: ProactiveBusyReason): () => void {
    busy[reason] += 1
    let done = false
    return () => {
      if (done) return
      done = true
      busy[reason] -= 1
      pump()
    }
  }

  /** The person typed: no surface shows for `TYPING_QUIET_MS`. */
  function noteInput() {
    lastInputAt = environment.now()
  }

  /** The id of the surface shown now, if any. */
  function shownSurface() {
    return active?.handle.id ?? null
  }

  return { isQuietMoment, requestSurface, markBusy, noteInput, shownSurface }
}

export type ProactiveGate = ReturnType<typeof createProactiveGate>

function anyModalOpen() {
  return typeof document !== 'undefined' && document.querySelector('[aria-modal="true"], dialog[open]') !== null
}

let appGate: ProactiveGate | null = null

/** The app's gate, which follows key presses in this window from its first use. */
export function proactiveGate(): ProactiveGate {
  if (appGate) return appGate
  const gate = createProactiveGate({
    now: () => Date.now(),
    modalOpen: anyModalOpen,
    schedule: (run, ms) => {
      const timer = setTimeout(run, ms)
      return () => clearTimeout(timer)
    },
  })
  if (typeof window !== 'undefined') window.addEventListener('keydown', () => gate.noteInput(), true)
  appGate = gate
  return gate
}
