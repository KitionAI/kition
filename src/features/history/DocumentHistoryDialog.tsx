import { useEffect, useEffectEvent, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { LoaderCircleIcon as LoaderCircle } from '@kition/tessera/icons/react'
import { cn } from '@/lib/cn'
import { Button, Modal, ModalContent, ModalDescription, ModalFooter, ModalHeader, ModalTitle } from '@kition/tessera/ui'
import { KitFrame, type EmbeddedKit } from '@/features/kits/public'
import { notify } from '@/lib/notify'
import { historyDocumentFor, type HistoryDocument } from './historyDocuments'
import { FileOriginalsSection } from './FileOriginals'
import { HistoryComparePane } from './HistoryComparePane'
import { compareEntry, compareRange, loadHistory, previewOf, restoreEntry, type CompareMode, type HistoryComparison, type HistoryEntry, type HistoryPreview, type HistoryRange } from './historyModel'

const ORIGINS = new Set(['save', 'agent', 'script', 'edit', 'open'])

function useTimeFormat() {
  const { i18n } = useTranslation('history')
  return useMemo(() => new Intl.DateTimeFormat(i18n.language, { dateStyle: 'medium', timeStyle: 'short' }), [i18n.language])
}

function HistoryItem({ entry, selected, onSelect }: { entry: HistoryEntry; selected: boolean; onSelect: () => void }) {
  const { t } = useTranslation('history')
  const time = useTimeFormat()
  const title = t(`origin.${ORIGINS.has(entry.origin) ? entry.origin : 'other'}`)
  const author = entry.author?.startsWith('agent') ? t('agent') : entry.author ? t('you') : ''
  const detail = [author, entry.label].filter(Boolean).join(' · ')
  return (
    <li>
      <button
        type="button"
        onClick={onSelect}
        aria-current={selected ? 'true' : undefined}
        data-testid="history-entry"
        data-origin={entry.origin}
        className={cn(
          'flex w-full flex-col items-start gap-0.5 rounded-md px-3 py-2 text-left transition-colors',
          selected ? 'bg-brand/10 text-foreground' : 'hover:bg-accent',
        )}
      >
        <span className="text-[13px] font-medium text-foreground">{time.format(entry.time)}</span>
        <span className="text-[12px] text-muted-foreground">{title}</span>
        {detail ? <span className="text-[12px] text-muted-foreground">{detail}</span> : null}
      </button>
    </li>
  )
}

function HistorySection({ label, entries, selected, onSelect }: { label: string; entries: HistoryEntry[]; selected: string | null; onSelect: (entry: HistoryEntry) => void }) {
  if (!entries.length) return null
  return (
    <section className="space-y-1">
      <h3 className="px-3 pt-2 text-[12px] font-semibold text-muted-foreground">{label}</h3>
      <ul className="space-y-0.5" data-testid="history-device">
        {entries.map((entry) => (
          <HistoryItem key={entry.id} entry={entry} selected={selected === entry.id} onSelect={() => onSelect(entry)} />
        ))}
      </ul>
    </section>
  )
}

function PreviewPane({ document, preview, kit }: { document: HistoryDocument; preview: HistoryPreview; kit: EmbeddedKit | null }) {
  const { t } = useTranslation('history')
  const kitPreview = useMemo(() => ({ snapshot: preview.snapshot.slice().buffer as ArrayBuffer, blobs: preview.blobs.slice().buffer as ArrayBuffer }), [preview])
  if (!kit) return <p className="p-5 text-[13px] text-muted-foreground">{t('previewFailed')}</p>
  return <KitFrame kit={kit} path={document.path} active preview={kitPreview} />
}

/** What the pane beside the list shows of the chosen version: the version itself, a comparison, or the asked span. */
type PaneMode = 'preview' | CompareMode | 'range'
const PANE_MODES: readonly PaneMode[] = ['preview', 'version', 'current']

/** A comparison's error as the pane tells it: a document whose versions are not Kit Data Model states, or any other failure. */
function compareFailure(error: unknown): 'notComparable' | 'failed' {
  return String(error instanceof Error ? error.message : error).includes('DOCUMENT_STATE_NOT_COMPARABLE') ? 'notComparable' : 'failed'
}

function ComparePaneState({ comparison }: { comparison: { diff: HistoryComparison | null; failed: 'notComparable' | 'failed' | null } | null }) {
  const { t } = useTranslation('history')
  if (comparison?.failed) return <p className="p-5 text-[13px] text-muted-foreground" role="alert">{t(`compare.${comparison.failed}`)}</p>
  if (!comparison?.diff) {
    return (
      <p className="flex items-center gap-2 p-5 text-[13px] text-muted-foreground">
        <LoaderCircle className="size-4 animate-spin" aria-hidden="true" />
        {t('compare.loading')}
      </p>
    )
  }
  return <HistoryComparePane diff={comparison.diff} />
}

/**
 * The version history of the document open at `path`: this device's checkpoints; a chosen version is shown read-only
 * (the document's kit draws it from the checkpoint's snapshot), and restored by the kit as one new change.
 */
export function DocumentHistoryDialog({ path, range, onClose, kitFor, onLoaded }: {
  path: string
  range?: HistoryRange
  onClose: () => void
  kitFor: (kitId: string) => EmbeddedKit | null
  /** The history was read and shows (not when it could not be read). */
  onLoaded?: () => void
}) {
  const { t } = useTranslation('history')
  const time = useTimeFormat()
  const document = useMemo(() => historyDocumentFor(path), [path])
  const [entries, setEntries] = useState<HistoryEntry[] | null>(null)
  const [failed, setFailed] = useState(false)
  const [selected, setSelected] = useState<HistoryEntry | null>(null)
  const [preview, setPreview] = useState<{ id: string; preview: HistoryPreview | null; failed: boolean } | null>(null)
  const [restoring, setRestoring] = useState(false)
  const [mode, setMode] = useState<PaneMode>(range ? 'range' : 'preview')
  const [comparison, setComparison] = useState<{ key: string; diff: HistoryComparison | null; failed: 'notComparable' | 'failed' | null } | null>(null)
  const loaded = useEffectEvent(() => onLoaded?.())

  useEffect(() => {
    if (!document) return undefined
    let live = true
    void loadHistory(document).then(
      (device) => {
        if (!live) return
        setEntries(device)
        loaded()
        // Asked for a span (an agent's turn): its last version, compared from where the span starts.
        const end = range ? device.find((entry) => entry.id === range.after) : undefined
        if (end) setSelected(end)
        else if (range) setMode('preview')
      },
      (error: unknown) => {
        console.warn('[history] could not read the history', error)
        if (live) setFailed(true)
      },
    )
    return () => {
      live = false
    }
  }, [document, range])

  useEffect(() => {
    if (!document || !selected) return undefined
    let live = true
    setPreview({ id: selected.id, preview: null, failed: false })
    void previewOf(document, selected).then(
      (next) => live && setPreview({ id: selected.id, preview: next, failed: false }),
      (error: unknown) => {
        console.warn('[history] could not show a version', error)
        if (live) setPreview({ id: selected.id, preview: null, failed: true })
      },
    )
    return () => {
      live = false
    }
  }, [document, selected])

  useEffect(() => {
    if (!document || !selected || !entries || mode === 'preview') return undefined
    let live = true
    const key = `${mode}:${selected.id}`
    setComparison({ key, diff: null, failed: null })
    const compared = mode === 'range' && range ? compareRange(document, range) : compareEntry(document, entries, selected, mode === 'range' ? 'version' : mode)
    void compared.then(
      (diff) => live && setComparison({ key, diff, failed: null }),
      (error: unknown) => {
        console.warn('[history] could not compare versions', error)
        if (live) setComparison({ key, diff: null, failed: compareFailure(error) })
      },
    )
    return () => {
      live = false
    }
  }, [document, entries, selected, mode, range])

  const choose = (entry: HistoryEntry) => {
    setSelected(entry)
    // The span belongs to its last version; another one shows its own changes.
    if (mode === 'range' && entry.id !== range?.after) setMode('version')
  }

  const restore = async () => {
    if (!document || !selected || restoring) return
    setRestoring(true)
    try {
      await restoreEntry(document, selected, t('restoreLabel', { time: time.format(selected.time) }))
      notify.success(t('restored'), { description: t('restoredUndoable') })
      onClose()
    } catch (error) {
      notify.error(t('restoreFailed'), { description: error instanceof Error ? error.message : String(error) })
    } finally {
      setRestoring(false)
    }
  }

  const name = path.split('/').pop() ?? path
  const empty = entries && !entries.length
  const kit = document ? kitFor(document.kitId) : null

  return (
    <Modal open onOpenChange={(open) => !open && !restoring && onClose()}>
      <ModalContent size="none" className="h-[min(720px,85vh)] gap-0 overflow-hidden p-0 md:max-w-[1040px]" data-testid="history-dialog">
        <ModalHeader className="space-y-1 border-b px-5 py-4">
          <ModalTitle>{t('title')}</ModalTitle>
          <ModalDescription>{name}</ModalDescription>
        </ModalHeader>
        <div className="flex min-h-0 flex-1">
          <nav className="w-[280px] shrink-0 overflow-y-auto border-r p-2" aria-label={t('title')}>
            {!document || failed ? (
              <p className="px-3 py-2 text-[13px] text-muted-foreground">{t('readFailed')}</p>
            ) : !entries ? (
              <p className="flex items-center gap-2 px-3 py-2 text-[13px] text-muted-foreground">
                <LoaderCircle className="size-4 animate-spin" aria-hidden="true" />
                {t('reading')}
              </p>
            ) : empty ? (
              <p className="px-3 py-2 text-[13px] text-muted-foreground" data-testid="history-empty">{t('empty')}</p>
            ) : (
              <div className="space-y-2">
                <HistorySection label={t('device')} entries={entries} selected={selected?.id ?? null} onSelect={choose} />
              </div>
            )}
            <FileOriginalsSection path={path} />
          </nav>
          <div className="flex min-w-0 flex-1 flex-col bg-surface-soft">
            {selected ? (
              <div className="flex shrink-0 items-center gap-1 border-b bg-background px-3 py-2" role="group" aria-label={t('view.label')} data-testid="history-modes">
                {(range?.after === selected.id ? [...PANE_MODES, 'range' as const] : PANE_MODES).map((each) => (
                  <Button key={each} size="sm" variant="ghost" pressed={mode === each} onClick={() => setMode(each)} data-testid={`history-mode-${each}`}>
                    {t(`view.${each}`)}
                  </Button>
                ))}
              </div>
            ) : null}
            {selected && mode !== 'preview' ? (
              <div className="min-h-0 flex-1" data-testid="history-comparison">
                <ComparePaneState comparison={comparison?.key === `${mode}:${selected.id}` ? comparison : null} />
              </div>
            ) : (
              <div className="relative min-h-0 flex-1" data-testid="history-preview">
                {!selected ? (
                  <p className="p-5 text-[13px] text-muted-foreground">{t('select')}</p>
                ) : preview?.failed ? (
                  <p className="p-5 text-[13px] text-muted-foreground" role="alert">{t('previewFailed')}</p>
                ) : !preview?.preview || !document ? (
                  <p className="flex items-center gap-2 p-5 text-[13px] text-muted-foreground">
                    <LoaderCircle className="size-4 animate-spin" aria-hidden="true" />
                    {t('previewOpening')}
                  </p>
                ) : (
                  <PreviewPane key={preview.id} document={document} preview={preview.preview} kit={kit} />
                )}
              </div>
            )}
          </div>
        </div>
        <ModalFooter className="border-t px-5 py-3">
          <Button size="md" variant="secondary" onClick={onClose} disabled={restoring}>{t('close')}</Button>
          <Button size="md" variant="primary" onClick={() => void restore()} disabled={!selected || !preview?.preview || restoring} data-testid="history-restore">
            {restoring ? <LoaderCircle className="size-4 animate-spin" aria-hidden="true" /> : null}
            {restoring ? t('restoring') : t('restore')}
          </Button>
        </ModalFooter>
      </ModalContent>
    </Modal>
  )
}
