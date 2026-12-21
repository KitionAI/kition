import { useSyncExternalStore } from 'react'
import { installUpdate } from '@/services/desktopUpdates'

/**
 * Whether the last install of the downloaded update failed, for every surface of the window: the
 * pill and Settings › Updates install the same update, and either shows a failure of the other.
 */
let failed = false
const listeners = new Set<() => void>()

function report(next: boolean) {
  if (failed === next) return
  failed = next
  for (const listener of listeners) listener()
}

/**
 * Installs the downloaded update (asking first when open editors hold unsaved edits) and publishes
 * whether it failed; answers `stayed` when the person kept their edits.
 */
export async function installDownloadedUpdate() {
  report(false)
  try {
    return await installUpdate()
  } catch (error) {
    report(true)
    throw error
  }
}

/** Whether the last install of the downloaded update failed. */
export function useUpdateInstallFailed() {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => failed,
    () => failed,
  )
}
