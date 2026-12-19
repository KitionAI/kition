import { useEffect } from 'react'
import { proactiveGate, type ProactiveBusyReason } from './proactiveGate'

/** Keeps proactive surfaces away while `active` holds (Settings open, onboarding open, an agent running). */
export function useProactiveBusy(reason: ProactiveBusyReason, active: boolean) {
  useEffect(() => (active ? proactiveGate().markBusy(reason) : undefined), [reason, active])
}
