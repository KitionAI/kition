import { useCallback, useEffect, useRef } from 'react'

import { useTranslation } from 'react-i18next'
import { forgetUntitledDocument, openWithUnsavedEdits, runBeforeClose, saveOpenEditor, saveUntitledDocument, UNTITLED_OPEN_EVENT, UNTITLED_SAVED_EVENT, untitledHasEdits } from '@/features/kits/public'
import { notify } from '@/lib/notify'
import type { UnsavedCloseChoice, UnsavedCloseScope } from '@/features/workspace/components/UnsavedCloseDialog'
import type { WorkspaceTab } from '@/features/workspace/lib/workspace'
import { getWorkspaceItemTitle } from '@/features/workspace/lib/workspace'
import type { FileTab } from '@/features/workspace/state/tabs'
import { useAppShortcut } from '@/features/settings/public'
import type { WorkspaceDocumentFormat } from '@/services/desktop'

type UseWorkspaceTabControllersOptions = {
  workspaceTabs: WorkspaceTab[]
  activeWorkspaceTabId: string
  closeWorkspaceTab: (tabId: string) => void
  /** The person closed the tab of a file: an agent does not bring it back. */
  notePersonClosed?: (path: string) => void
  /** Opens a file for an agent, in a tab or out of the person's sight (`state/tabs.ts`). */
  showTabForAgent?: (tab: FileTab, options: { unseen?: boolean; asked?: boolean }) => void
  upsertWorkspaceTab: (tab: WorkspaceTab) => void
  openDocument: (path: string) => Promise<void>
  /** Asks the person what to do with a tab's unsaved edits before it closes (`useUnsavedCloseQuestion`). */
  askUnsavedClose: (scope: UnsavedCloseScope) => Promise<UnsavedCloseChoice>
}

/**
 * Tab-strip behavior that is not tab-list state: closing a tab (asking first
 * when its kit editor has unsaved edits), the Cmd/Ctrl+W shortcut, opening a
 * file into the right tab type, and kit links' open-path requests.
 */
export function useWorkspaceTabControllers({
  workspaceTabs,
  activeWorkspaceTabId,
  closeWorkspaceTab,
  notePersonClosed,
  showTabForAgent,
  upsertWorkspaceTab,
  openDocument,
  askUnsavedClose,
}: UseWorkspaceTabControllersOptions) {
  const { t } = useTranslation('workspace')
  const workspaceTabsRef = useRef<WorkspaceTab[]>([])
  workspaceTabsRef.current = workspaceTabs
  const handleCloseWorkspaceTabById = useCallback(async (tabId: string) => {
    const closing = workspaceTabsRef.current.find((tab) => tab.id === tabId)
    if (!closing) return
    // A kit document's unsaved edits live only in its editor: closing the tab would lose them.
    let discarded = false
    if (closing.type === 'file-viewer' && openWithUnsavedEdits(closing.path)) {
      const choice = await askUnsavedClose({ kind: 'tab', names: [closing.title] })
      if (choice === 'cancel') return
      // A save that fails (the file changed on disk, a refused write) keeps the tab; the kit says why.
      if (choice === 'save' && (await saveOpenEditor(closing.path).catch(() => false)) !== true) return
      discarded = choice === 'discard'
    }
    // The command the kit asked to run before its document closes (host action
    // `document.beforeClose`), unless the person dropped the edits; a failure keeps the tab once.
    if (closing.type === 'file-viewer' && !discarded) {
      const failed = (message: string) => notify.error(t('kitEditor.beforeCloseFailed'), { description: message })
      if (!(await runBeforeClose(closing.path, failed))) return
    }
    // A document a kit made was never saved: closing its tab loses it, unless it is saved first
    // (which asks where, and then opens the saved file in a tab of its own). A file opened from
    // outside the workspace asks only when its editor has edits it has not saved.
    if (closing.type === 'untitled' && untitledHasEdits(closing.untitledId)) {
      const choice = await askUnsavedClose({ kind: 'tab', names: [closing.title] })
      if (choice === 'cancel') return
      if (choice === 'save' && !(await saveUntitledDocument(closing.untitledId))) return
    }
    const tabs = workspaceTabsRef.current
    if (!tabs.some((tab) => tab.id === tabId)) return
    closeWorkspaceTab(tabId)
    if (closing.type === 'file-viewer') notePersonClosed?.(closing.path)
    if (closing.type === 'untitled') forgetUntitledDocument(closing.untitledId)
  }, [askUnsavedClose, closeWorkspaceTab, notePersonClosed, t])

  // Close tab (Cmd/Ctrl+W unless the person changed it) closes the active tab. Disabled without
  // one so an empty workspace lets the key reach the desktop shell and the browser.
  useAppShortcut('closeTab', () => void handleCloseWorkspaceTabById(activeWorkspaceTabId), { enabled: Boolean(activeWorkspaceTabId) })

  const openFileViewerTab = useCallback((path: string, format: WorkspaceDocumentFormat, forAgent?: { unseen?: boolean; asked?: boolean }) => {
    const filename = String(path || '').split('/').filter(Boolean).pop() || path
    const tab: FileTab = {
      id: `file-viewer:${path}`,
      type: 'file-viewer',
      title: getWorkspaceItemTitle(filename),
      path,
      format,
    }
    if (forAgent && showTabForAgent) showTabForAgent(tab, forAgent)
    else upsertWorkspaceTab(tab)
  }, [showTabForAgent, upsertWorkspaceTab])

  // A kit made a document and asked to open it (KitFiles 1.2 `files/openDocument`): a new tab of
  // its own; once saved in the workspace, the saved file's tab takes its place.
  useEffect(() => {
    const opened = (event: Event) => {
      const detail = (event as CustomEvent).detail as { id?: string; name?: string; title?: string; format?: WorkspaceDocumentFormat }
      if (!detail?.id || !detail.name || !detail.format) return
      upsertWorkspaceTab({ id: `untitled:${detail.id}`, type: 'untitled', title: getWorkspaceItemTitle(detail.title ?? detail.name), untitledId: detail.id, name: detail.name, format: detail.format })
    }
    const saved = (event: Event) => {
      const detail = (event as CustomEvent).detail as { id?: string; path?: string }
      if (!detail?.id || !detail.path) return
      const tabId = `untitled:${detail.id}`
      void openDocument(detail.path).then(() => {
        if (workspaceTabsRef.current.some((tab) => tab.id === tabId)) closeWorkspaceTab(tabId)
        forgetUntitledDocument(detail.id!)
      })
    }
    window.addEventListener(UNTITLED_OPEN_EVENT, opened)
    window.addEventListener(UNTITLED_SAVED_EVENT, saved)
    return () => {
      window.removeEventListener(UNTITLED_OPEN_EVENT, opened)
      window.removeEventListener(UNTITLED_SAVED_EVENT, saved)
    }
  }, [closeWorkspaceTab, openDocument, upsertWorkspaceTab])

  // A kit link asks to open a path; route it by file type.
  useEffect(() => {
    const handler = (event: Event) => {
      const detail = (event as CustomEvent).detail as { path?: string; vaultPath?: string; savedFrom?: string }
      const path = detail?.path || detail?.vaultPath
      if (!path) return
      void openDocument(path).then(() => {
        if (detail.savedFrom && detail.savedFrom !== path) closeWorkspaceTab(`file-viewer:${detail.savedFrom}`)
      })
    }
    window.addEventListener('kition:workspace:open-path', handler)
    return () => window.removeEventListener('kition:workspace:open-path', handler)
  }, [closeWorkspaceTab, openDocument])

  return { handleCloseWorkspaceTabById, openFileViewerTab }
}
