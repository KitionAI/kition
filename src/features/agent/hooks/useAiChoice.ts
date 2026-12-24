import { useCallback, useEffect, useState, useSyncExternalStore } from 'react'

import {
  desktopStateSnapshot,
  loadDesktopState,
  recordAiChoice,
  subscribeDesktopState,
  type DesktopAiChoice,
} from '@/services/desktopState'

// Help & feedback › Getting started asks the question again, until it is answered, and an API key
// that is chosen is still to be typed in Settings; kept for this window only, so a reload goes back
// to the stored answer.
let askedAgain = false
const askListeners = new Set<() => void>()

function subscribeAsk(listener: () => void) {
  askListeners.add(listener)
  return () => { askListeners.delete(listener) }
}

/** Shows "Choose how to use AI" in AI Chat again, whatever was answered before. */
export function askAiChoiceAgain() {
  askedAgain = true
  askListeners.forEach((listener) => listener())
}

function settleAsk() {
  if (!askedAgain) return
  askedAgain = false
  askListeners.forEach((listener) => listener())
}

/**
 * The person's answer to "Choose how to use AI" (install-level state, on this computer only) and
 * whether AI Chat asks it now: until it is answered, and again when Getting Started is reopened.
 * Nothing is asked before the stored state is read.
 */
export function useAiChoice() {
  const [loaded, setLoaded] = useState(() => desktopStateSnapshot() !== null)
  const [choice, setChoice] = useState<DesktopAiChoice | null>(() => desktopStateSnapshot()?.onboarding.aiChoice ?? null)
  const asked = useSyncExternalStore(subscribeAsk, () => askedAgain)

  useEffect(() => {
    let alive = true
    void loadDesktopState().then((state) => {
      if (!alive) return
      setChoice(state.onboarding.aiChoice)
      setLoaded(true)
    }).catch(() => {
      if (alive) setLoaded(true)
    })
    const stop = subscribeDesktopState((state) => setChoice(state.onboarding.aiChoice))
    return () => {
      alive = false
      stop()
    }
  }, [])

  const choose = useCallback((next: DesktopAiChoice) => {
    // An API key is typed in Settings: without one there, the other ways still show on the way back.
    if (next === 'apiKey') askAiChoiceAgain()
    else settleAsk()
    // Shown at once; the stored answer follows.
    setChoice((current) => (next === 'notNow' && current ? current : next))
    void recordAiChoice(next)
  }, [])

  return { choice, asking: loaded && (choice === null || asked), choose }
}
