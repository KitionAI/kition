import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { EmbeddedKit } from '@/features/kits/public'
import { notify } from '@/lib/notify'
import { documentStoreStatus, onDocumentStoreAccess, type DocumentStoreStatus } from '@/services/desktop'
import { recordChecklistItem, recordFeatureUsed } from '@/services/desktopState'
import { DocumentHistoryDialog } from './DocumentHistoryDialog'
import { FileOriginalsHost } from './FileOriginals'
import { historyDocumentFor } from './historyDocuments'
import type { HistoryRange } from './historyModel'

const OPEN_EVENT = 'kition:history:open'
const STORE_NOTICE = 'document-store-read-only'

/**
 * Asks the window to show the version history of the document open at `path`; with `range`, chosen at its `after`
 * and comparing the span (what an agent's turn changed).
 */
export function requestDocumentHistory(path: string, range?: HistoryRange) {
  window.dispatchEvent(new CustomEvent(OPEN_EVENT, { detail: { path, ...(range ? { range } : {}) } }))
}

/** Whether the document open at `path` has a version history to show (an open document or kit document). */
export function canShowDocumentHistory(path: string) {
  return historyDocumentFor(path) !== null
}

/** Shows the version history of the document open at `path` (a kit's File > Version History); false when it has none. */
export function showDocumentHistory(path: string) {
  if (!canShowDocumentHistory(path)) return false
  requestDocumentHistory(path)
  return true
}

/**
 * Tells the person when this window does not write the workspace's document store (another Kition holds its lock,
 * on this computer or on another device that syncs the workspace, or an older Kition's store could not be moved into
 * place), and when it takes the store over.
 */
function useDocumentStoreNotice() {
  const { t } = useTranslation('history')
  useEffect(() => {
    let live = true
    let readOnly = false
    const show = (status: DocumentStoreStatus) => {
      if (!live) return
      if (status.writable) {
        if (readOnly) {
          notify.dismiss(STORE_NOTICE)
          notify.success(t('store.writable'))
        }
        readOnly = false
        return
      }
      readOnly = true
      const holder = status.holder
      const description = status.moveFailed
        ? t('store.moveFailed', { reason: status.moveFailed })
        : !holder
          ? t('store.readOnlyUnknown')
          : holder.sameHost
            ? t('store.readOnlySame')
            : t('store.readOnlyOther', { host: holder.host })
      notify.warning(t('store.readOnlyTitle'), { id: STORE_NOTICE, description, duration: Number.POSITIVE_INFINITY })
    }
    void documentStoreStatus().then(show, () => undefined)
    const stop = onDocumentStoreAccess(show)
    return () => {
      live = false
      stop()
    }
  }, [t])
}

/**
 * The window's version history: the dialog `requestDocumentHistory` opens, the one with the files as they were before
 * Kition (`requestFileOriginals`), and the notice of a read-only document store. `kitFor` names the kit package that shows a kit document's past versions.
 */
export function DocumentHistoryHost({ kitFor }: { kitFor: (kitId: string) => EmbeddedKit | null }) {
  const [shown, setShown] = useState<{ path: string; range?: HistoryRange; seq: number } | null>(null)
  useDocumentStoreNotice()
  useEffect(() => {
    let seq = 0
    const open = (event: Event) => {
      const detail = (event as CustomEvent<{ path?: string; range?: HistoryRange }>).detail
      seq += 1
      if (!detail?.path) return
      setShown({ path: detail.path, ...(detail.range ? { range: detail.range } : {}), seq })
      // The person found the version history: the tips that point to it are skipped from now on.
      void recordFeatureUsed('history')
    }
    window.addEventListener(OPEN_EVENT, open)
    return () => window.removeEventListener(OPEN_EVENT, open)
  }, [])
  // The person looked at a document's history once it was read (Getting Started, kept on this computer only).
  return (
    <>
      {shown ? <DocumentHistoryDialog key={`${shown.path}:${shown.seq}`} path={shown.path} range={shown.range} kitFor={kitFor} onClose={() => setShown(null)} onLoaded={() => void recordChecklistItem('history')} /> : null}
      <FileOriginalsHost />
    </>
  )
}
