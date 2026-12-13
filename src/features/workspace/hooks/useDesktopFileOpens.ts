import { useEffect, useEffectEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { notify } from '@/lib/notify'
import { getDesktopBridge, type DesktopFileOpen } from '@/services/desktop'

/** Wait for the initial document selection, then use the same tab flow as a file in the tree. */
export function useDesktopFileOpens(
  root: string,
  openDocument: (path: string) => Promise<void>,
  refresh: (path: string | undefined, options: { silent: boolean; treeOnly: boolean }) => Promise<boolean>,
) {
  const { t } = useTranslation('workspace')
  const show = useEffectEvent(async (files: DesktopFileOpen[]) => {
    let imported = false
    for (const file of files) {
      if ('error' in file) {
        notify.error(t('kitEditor.openFailedTitle', { name: file.name }), { description: file.error })
        continue
      }
      await openDocument(file.path)
      if (file.imported) {
        imported = true
        notify.info(t('feedback.openedCopy', { name: file.path }))
      }
    }
    if (imported) await refresh(undefined, { silent: true, treeOnly: true })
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
