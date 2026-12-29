import { useEffect } from 'react'

import type { WorkspaceTab } from '@/features/workspace/lib/workspace'
import { getDesktopBridge } from '@/services/desktopClient/bridge'

/** What the tab shows, by its file's name with the extension: `report.kidoc` is not `report.kisheet`. */
function documentName(tab: WorkspaceTab | null | undefined) {
  if (!tab) return null
  if (tab.type === 'file-viewer') return tab.path.split('/').pop() || tab.title
  return tab.type === 'untitled' ? tab.name : tab.title
}

/**
 * Names the document of the tab in front in the title of the desktop window, by which the system lists
 * the window (macOS in the Window menu and the Dock).
 */
export function useWindowDocument(tab: WorkspaceTab | null | undefined) {
  const name = documentName(tab)
  useEffect(() => {
    void getDesktopBridge()?.SetWindowDocument?.(name)?.catch((error: unknown) => console.warn('[desktop] could not name the window', error))
  }, [name])
  // The launcher shows no document.
  useEffect(() => () => {
    void getDesktopBridge()?.SetWindowDocument?.(null)?.catch(() => undefined)
  }, [])
}
