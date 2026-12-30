import { useEffect, useEffectEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { openExternalDocument, openUntitledDocument, warnDataLeft, warnLinkedAside, whenUntitledDocumentOpens } from '@/features/kits/public'
import { recordOpenedOnceShown } from '@/features/workspace/lib/checklistOpens'
import { notify } from '@/lib/notify'
import { getDesktopBridge, type DesktopFileOpen } from '@/services/desktop'

/**
 * Wait for the initial document selection, then use the same tab flow as a file in the tree. A file
 * outside the workspace opens where it is, in a tab of its own: nothing is copied into the workspace.
 * A copy someone sent is in the workspace by now, unpacked, and the person is told where. An earlier design opens
 * as its copy, unsaved when none can be written beside it.
 */
export function useDesktopFileOpens(root: string, openDocument: (path: string) => Promise<void>) {
  const { t } = useTranslation('workspace')
  const show = useEffectEvent(async (files: DesktopFileOpen[]) => {
    const bridge = getDesktopBridge()
    for (const file of files) {
      if ('unsaved' in file) {
        try {
          const read = bridge?.ReadRenewedDocument
          if (!read) throw new Error('this build cannot copy the document')
          const id = crypto.randomUUID()
          const opened = openUntitledDocument({ id, bytes: new Uint8Array(await read({ external: file.unsaved })), name: file.name, whenSaved: t('kitEditor.earlierVersionsStay', { name: file.earlier }) })
          if (!opened) throw new Error(t('kitEditor.earlierCopyNoEditor', { name: file.name }))
          // Said once its editor has it: a tab closed before that, or one that says it could not open it, has no copy to save.
          void whenUntitledDocumentOpens(id, 60_000).then((shown) => {
            if (shown) notify.error(t('kitEditor.earlierDesignUnsaved', { name: file.earlier, path: file.name }), { description: file.error, duration: 20_000 })
          })
        } catch (error) {
          notify.error(t('kitEditor.openFailedTitle', { name: file.earlier }), { description: error instanceof Error ? error.message : String(error) })
        }
        void bridge?.ForgetExternalFile?.(file.unsaved).catch(() => {})
        continue
      }
      if ('error' in file) {
        notify.error(t('kitEditor.openFailedTitle', { name: file.name }), { description: file.error })
        continue
      }
      if ('path' in file) {
        await openDocument(file.path)
        continue
      }
      if ('retired' in file) {
        // Its tab says that nothing opens it, and where it is: the file is never read, for it may be of any size.
        openExternalDocument({ token: file.retired, name: file.name, bytes: new ArrayBuffer(0) })
        continue
      }
      if ('received' in file) {
        const name = file.received.split('/').pop() ?? file.received
        notify.info(t('kitEditor.receivedCopy', { name, path: file.received }), { duration: 10_000 })
        warnLinkedAside(file.received, file.aside, t)
        if (file.incomplete) warnDataLeft(file.received, t)
        await openDocument(file.received)
        continue
      }
      try {
        const read = bridge?.ReadExternalFile
        if (!read) throw new Error('this build cannot read files outside the workspace')
        const { id, format } = openExternalDocument({ token: file.external, name: file.name, bytes: await read(file.external), version: file.version })
        if (file.earlier) notify.info(t('kitEditor.earlierDesign', { name: file.earlier, path: file.name }), { duration: 10_000 })
        // The person opened it (Getting Started), once its editor or the Viewer shows it.
        void recordOpenedOnceShown(format, { untitledId: id })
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
