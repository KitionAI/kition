import { useSyncExternalStore } from 'react'

/**
 * Whether the feedback dialog shows. One dialog serves every way to it: Help › Send Feedback,
 * Settings › Help & feedback and the command palette; the shell mounts it (`FeedbackDialogHost`).
 */
let open = false
const listeners = new Set<() => void>()

function set(next: boolean) {
  if (open === next) return
  open = next
  for (const listener of listeners) listener()
}

export function openFeedbackDialog() {
  set(true)
}

export function closeFeedbackDialog() {
  set(false)
}

export function useFeedbackDialogOpen(): boolean {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => open,
    () => open,
  )
}
