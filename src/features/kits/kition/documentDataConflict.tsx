import { useSyncExternalStore } from 'react'
import i18next from 'i18next'
import { useTranslation } from 'react-i18next'
import { RefreshCwIcon as RefreshCw, TriangleAlertIcon as TriangleAlert } from '@kition/tessera/icons/react'
import { Button } from '@kition/tessera/ui'
import { notify } from '@/lib/notify'
import type { HeldDocumentData } from './kitionHost'

/** The capability of a kit that tells the person of a refused document-data commit itself (Kit UI protocol UI-R9). */
const DATA_CONFLICT_CAPABILITY = 'data-conflict'

/**
 * One editor's document-data conflict: another writer committed since the editor read, so its comments and history
 * were refused (document-data standard D7). A kit that does not list `data-conflict` may take the refusal for a finished
 * save, so Kition tells the person (D18) and, until the document is opened again, takes its comments as not saved.
 */
export function documentDataConflict() {
  let standing = false
  const listeners = new Set<() => void>()
  const set = (next: boolean) => {
    if (standing === next) return
    standing = next
    listeners.forEach((listener) => listener())
  }
  return {
    /** The editor opens the document (again), and reads its data anew: what it holds of it. */
    opening: (): HeldDocumentData => {
      set(false)
      return {}
    },
    /** A commit was refused: to the document itself, or to `destination`, the file a Save As just wrote. */
    refused: (capabilities: readonly string[] | undefined, destination?: string) => {
      if (capabilities?.includes(DATA_CONFLICT_CAPABILITY)) return
      if (destination === undefined) set(true)
      else notify.error(i18next.t('kitEditor.dataConflictElsewhere', { ns: 'workspace', name: destination.split('/').pop() }))
    },
    standing: () => standing,
    subscribe: (listener: () => void) => {
      listeners.add(listener)
      return () => void listeners.delete(listener)
    },
  }
}

/** The notice above the document while its conflict stands; reloading opens it again with the data stored now. */
export function DocumentDataConflictBanner({ conflict, onReload }: { conflict: ReturnType<typeof documentDataConflict>; onReload: () => void }) {
  const { t } = useTranslation('workspace')
  if (!useSyncExternalStore(conflict.subscribe, conflict.standing)) return null
  return (
    <div className="document-revision-toolbar" data-testid="data-conflict" role="alert">
      <div className="document-revision-toolbar__summary">
        <span className="document-revision-toolbar__icon" aria-hidden="true">
          <TriangleAlert />
        </span>
        <span className="min-w-0">
          <strong>{t('kitEditor.dataConflictTitle')}</strong>
          <span>{t('kitEditor.dataConflictHint')}</span>
        </span>
      </div>
      <div className="document-revision-toolbar__actions">
        <Button variant="primary" size="sm" type="button" onClick={onReload} data-testid="data-conflict-reload">
          <RefreshCw />
          {t('kitEditor.dataConflictReload')}
        </Button>
      </div>
    </div>
  )
}
