import { useEffect } from 'react'

import { useTranslation } from 'react-i18next'
import { openFilesWithUnsavedEdits, runAllBeforeClose, saveOpenEditor } from '@/features/kits/public'
import { notify } from '@/lib/notify'
import type { UnsavedCloseChoice, UnsavedCloseScope } from '@/features/workspace/components/UnsavedCloseDialog'
import { getWorkspaceItemTitle } from '@/features/workspace/lib/workspace'
import { setDesktopLeaveGuard } from '@/services/desktopLeave'

/**
 * Asks before the desktop window closes, quits, or reloads while kit documents have unsaved edits:
 * Save saves every one and leaves only when all saved, Don't save leaves, Cancel stays. Unless the
 * person dropped the edits, the commands kits asked to run before their documents close run first
 * (host action `document.beforeClose`); a failure keeps the window once and says why.
 */
export function useUnsavedLeaveGuard(askUnsavedClose: (scope: UnsavedCloseScope) => Promise<UnsavedCloseChoice>) {
  const { t } = useTranslation('workspace')
  useEffect(
    () =>
      setDesktopLeaveGuard(async () => {
        const failed = (message: string) => notify.error(t('kitEditor.beforeCloseFailed'), { description: message })
        const paths = openFilesWithUnsavedEdits()
        if (!paths.length) return runAllBeforeClose(failed)
        const choice = await askUnsavedClose({ kind: 'window', names: paths.map((path) => getWorkspaceItemTitle(path.split('/').pop() ?? path)) })
        if (choice === 'cancel') return false
        if (choice === 'discard') return true
        const saved = await Promise.all(paths.map((path) => saveOpenEditor(path).catch(() => false)))
        return saved.every((done) => done === true) && (await runAllBeforeClose(failed))
      }),
    [askUnsavedClose, t],
  )
}
