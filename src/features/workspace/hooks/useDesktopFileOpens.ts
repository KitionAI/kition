import { useEffect, useEffectEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { openExternalDocument, whenUntitledDocumentOpens } from '@/features/kits/public'
import { recordOpenedOnceShown } from '@/features/workspace/lib/checklistOpens'
import { notify } from '@/lib/notify'
import { getDesktopBridge, type DesktopFileOpen } from '@/services/desktop'

/**
 * Wait for the initial document selection, then use the same tab flow as a file in the tree. A file
 * outside the workspace opens where it is, in a tab of its own: nothing is copied into the workspace.
 */
export function useDesktopFileOpens(root: string, openDocument: (path: string) => Promise<void>) {
  const { t } = useTranslation('workspace')
  const show = useEffectEvent(async (files: DesktopFileOpen[]) => {
    const bridge = getDesktopBridge()
    for (const file of files) {
      if ('error' in file) {
        notify.error(t('kitEditor.openFailedTitle', { name: file.name }), { description: file.error })
        continue
      }
      if ('path' in file) {
        await openDocument(file.path)
        continue
      }
      try {
        const read = bridge?.ReadExternalFile
        if (!read) throw new Error('this build cannot read files outside the workspace')
        const { id, format } = openExternalDocument({ token: file.external, name: file.name, bytes: await read(file.external) })
        // The person opened it (Getting Started), once its editor opened it.
        recordOpenedOnceShown(format, (wait) => whenUntitledDocumentOpens(id, wait))
      } catch (error) {
        void bridge?.ForgetExternalFile?.(file.external).catch(() => {})
        notify.error(t('kitEditor.openFailedTitle', { name: file.name }), { description: error instanceof Error ? error.message : String(error) })
      }
    }
  })

  useEffect(() => {
    if (!root) return
    const { ListenForFileOpens, TakeOpenFiles } = getDesktopBridge() ?? {}
    if (!ListenForFileOpens || !TakeOpenFiles) return
    let disposed = false
    let stop: (() => void) | undefined
    let pending = Promise.resolve()
    const failed = (error: unknown) => {
      if (!disposed) notify.error(error instanceof Error ? error.message : String(error))
    }
    // Serialize bursts from Explorer, which can launch one process per selected file.
    const wake = () => {
      pending = pending.then(async () => {
        if (disposed) return
        const files = await TakeOpenFiles(root)
        if (!disposed) await show(files)
      }).catch(failed)
    }
    // Subscribe before taking the initial batch so a file arriving during startup cannot be lost.
    void ListenForFileOpens(wake).then((unlisten) => {
      if (disposed) return unlisten()
      stop = unlisten
      wake()
    }, failed)
    return () => {
      disposed = true
      stop?.()
    }
  }, [root])
}
