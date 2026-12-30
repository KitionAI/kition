import { useEffect } from 'react'

import { useTranslation } from 'react-i18next'
import { holdAgentWrites, openFilesWithUnsavedEdits, runAllBeforeClose, saveOpenEditor, saveUntitledDocument, untitledDocumentsWithEdits } from '@/features/kits/public'
import { notify } from '@/lib/notify'
import type { UnsavedCloseChoice, UnsavedCloseScope } from '@/features/workspace/components/UnsavedCloseDialog'
import { getWorkspaceItemTitle } from '@/features/workspace/lib/workspace'
import { triggerWindowAction } from '@/services/desktop'
import { setDesktopLeaveGuard, setDesktopLeavePause } from '@/services/desktopLeave'

/**
 * Asks before the desktop window closes, quits, or reloads while kit documents have unsaved edits
 * (workspace files, and documents in a tab of their own: one a kit made, never saved, or a file
 * from outside the workspace with edits): Save saves every one (the first save of a kit-made one
 * asks where) and leaves only when all saved, Don't save leaves, Cancel stays. Unless the
 * person dropped the edits, the commands kits asked to run before their documents close run first
 * (host action `document.beforeClose`); a failure keeps the window once and says why. What is
 * edited while they are saved is asked about again (`desktopLeave.ts`). Before Kition quits, the
 * agent's step on a document ends first and its next ones wait; a step that does not end keeps the
 * window.
 */
export function useUnsavedLeaveGuard(askUnsavedClose: (scope: UnsavedCloseScope) => Promise<UnsavedCloseChoice>) {
  const { t } = useTranslation('workspace')
  useEffect(() => setDesktopLeavePause(async () => {
    const resume = await holdAgentWrites()
    if (!resume) {
      void triggerWindowAction('front').catch((error: unknown) => console.warn('[desktop] could not bring the window to the front', error))
      notify.error(t('kitEditor.agentStillEditing'))
    }
    return resume
  }), [t])
  useEffect(() => {
    let dropped = false
    /** The new documents saved: each counts as not saved until its tab is the file's. */
    const settled = new Set<string>()
    return setDesktopLeaveGuard(
      async () => {
        dropped = false
        settled.clear()
        const failed = (message: string) => notify.error(t('kitEditor.beforeCloseFailed'), { description: message })
        const paths = openFilesWithUnsavedEdits()
        const untitled = untitledDocumentsWithEdits()
        if (!paths.length && !untitled.length) return runAllBeforeClose(failed)
        const names = [...paths.map((path) => path.split('/').pop() ?? path), ...untitled.map((document) => document.title ?? document.name)]
        // Quit from the Dock or a logout may find the window minimized or behind another app's.
        void triggerWindowAction('front').catch((error: unknown) => console.warn('[desktop] could not bring the window to the front', error))
        const choice = await askUnsavedClose({ kind: 'window', names: names.map((name) => getWorkspaceItemTitle(name)) })
        if (choice === 'cancel') return false
        if (choice === 'discard') return (dropped = true)
        const saved = await Promise.all(paths.map((path) => saveOpenEditor(path).catch(() => false)))
        // One at a time: the first save of each kit-made document asks where.
        for (const document of untitled) {
          const done = await saveUntitledDocument(document.id)
          saved.push(done)
          if (done && !document.external) settled.add(document.id)
        }
        return saved.every((done) => done === true) && (await runAllBeforeClose(failed))
      },
      () => !dropped && (openFilesWithUnsavedEdits().length > 0 || untitledDocumentsWithEdits().some(({ id }) => !settled.has(id))),
    )
  }, [askUnsavedClose, t])
}
