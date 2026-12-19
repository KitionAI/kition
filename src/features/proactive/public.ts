/**
 * Public entry of the proactive feature for other features: the one gate every proactive surface
 * (Getting Started, tips, "what's new", the star prompt) goes through. Import from here, never
 * from internal modules (enforced by tooling/dependency-cruiser.cjs).
 */
import { proactiveGate, type ProactiveSurfaceHandle } from './proactiveGate'

export type { ProactiveSurfaceHandle } from './proactiveGate'
export { useProactiveBusy } from './useProactiveBusy'

/** Whether now is a quiet moment: no modal, Settings and onboarding closed, no agent running, no typing for 1.2 s. */
export function isQuietMoment(): boolean {
  return proactiveGate().isQuietMoment()
}

/**
 * Asks to show a proactive surface: `show` runs at the next quiet moment when no other surface is
 * shown. The surface calls the handle's `release` when it closes (or to withdraw while waiting).
 */
export function requestProactiveSurface(id: string, show: () => void): ProactiveSurfaceHandle {
  return proactiveGate().requestSurface(id, show)
}

/** The person typed somewhere the window's key events do not reach (a kit's frame). */
export function noteProactiveInput(): void {
  proactiveGate().noteInput()
}
