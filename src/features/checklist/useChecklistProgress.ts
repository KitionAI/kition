import { useEffect, useState } from 'react'
import { desktopStateSnapshot, loadDesktopState, subscribeDesktopState, type DesktopUsageState } from '@/services/desktopState'
import { checklistProgress, type ChecklistProgress } from './checklistModel'

/** The checklist's progress, kept up to date with the usage state; `null` until it is read. */
export function useChecklistProgress(): ChecklistProgress | null {
  const [state, setState] = useState<DesktopUsageState | null>(desktopStateSnapshot)
  useEffect(() => {
    let live = true
    const stop = subscribeDesktopState((next) => setState(next))
    void loadDesktopState().then(
      (loaded) => {
        if (live) setState((current) => current ?? loaded)
      },
      (error: unknown) => console.warn('[checklist] could not read the usage state', error),
    )
    return () => {
      live = false
      stop()
    }
  }, [])
  return state ? checklistProgress(state) : null
}
