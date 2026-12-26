import { useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Button, Modal, ModalContent, ModalDescription, ModalFooter, ModalHeader, ModalTitle } from '@kition/tessera/ui'
import { formatUpdateBytes } from '@/features/updates/public'
import { fileManagerContext } from '@/lib/fileManager'
import { notify } from '@/lib/notify'
import { getDesktopBridge } from '@/services/desktopClient/bridge'
import { copyFileOriginal, listFileOriginals, servesFileOriginals, type FileOriginal, type FileOriginalsOf } from '@/services/desktopClient/fileOriginals'

const OPEN_EVENT = 'kition:originals:open'

type Shown = { of: FileOriginalsOf; name: string }

/** Whether this Kition keeps files as they were before it wrote over them (the desktop app). */
export { servesFileOriginals as canShowFileOriginals }

/** Asks the window to show what is kept of the file `name` as it was before Kition wrote over it. */
export function requestFileOriginals(of: FileOriginalsOf, name: string) {
  window.dispatchEvent(new CustomEvent<Shown>(OPEN_EVENT, { detail: { of, name } }))
}

/** What is kept of a file: `null` while it is read, `'failed'` when it does not read. */
function useFileOriginals(of: FileOriginalsOf): FileOriginal[] | 'failed' | null {
  const [kept, setKept] = useState<FileOriginal[] | 'failed' | null>(null)
  const path = 'path' in of ? of.path : null
  const external = 'external' in of ? of.external : null
  useEffect(() => {
    let live = true
    setKept(null)
    const read = !servesFileOriginals() ? Promise.resolve([]) : listFileOriginals(external === null ? { path: path! } : { external })
    void read.then(
      (originals) => live && setKept(originals),
      (error: unknown) => {
        console.warn('[history] could not read the files kept from before Kition', error)
        if (live) setKept('failed')
      },
    )
    return () => {
      live = false
    }
  }, [path, external])
  return kept
}

/** The kept files, each with the button that writes it as a new file beside the document. */
function OriginalRows({ of, kept }: { of: FileOriginalsOf; kept: FileOriginal[] }) {
  const { t, i18n } = useTranslation('history')
  const { t: tWorkspace } = useTranslation('workspace')
  const time = useMemo(() => new Intl.DateTimeFormat(i18n.language, { dateStyle: 'medium', timeStyle: 'short' }), [i18n.language])
  const [busy, setBusy] = useState(false)

  const save = async (original: FileOriginal) => {
    setBusy(true)
    try {
      const copy = await copyFileOriginal(of, original.sha256)
      const reveal = getDesktopBridge()?.RevealChosenFile
      notify.success(t('originals.saved', { name: copy.name }), {
        duration: 8000,
        ...(reveal ? { action: { label: tWorkspace('kitEditor.sendCopy.reveal', fileManagerContext()), onClick: () => void reveal(copy.reveal).catch(() => undefined) } } : {}),
      })
    } catch (error) {
      notify.error(t('originals.saveFailed'), { description: error instanceof Error ? error.message : String(error) })
    } finally {
      setBusy(false)
    }
  }

  return (
    <ul className="space-y-0.5">
      {kept.map((original) => (
        <li key={original.sha256} className="flex items-center justify-between gap-2 rounded-md px-3 py-2" data-testid="file-original">
          <span className="flex min-w-0 flex-col gap-0.5">
            <span className="truncate text-[13px] font-medium text-foreground" title={original.name}>{original.name}</span>
            <span className="text-[12px] text-muted-foreground">{`${time.format(original.at)} · ${formatUpdateBytes(original.size)}`}</span>
          </span>
          <Button size="sm" variant="secondary" className="shrink-0" disabled={busy} onClick={() => void save(original)} data-testid="file-original-save">
            {t('originals.save')}
          </Button>
        </li>
      ))}
    </ul>
  )
}

/** In the version history: the file as it was before Kition, when one is kept; else nothing. */
export function FileOriginalsSection({ path }: { path: string }) {
  const { t } = useTranslation('history')
  const kept = useFileOriginals({ path })
  if (!Array.isArray(kept) || !kept.length) return null
  return (
    <section className="space-y-1 border-t pt-2" data-testid="file-originals-section">
      <h3 className="px-3 pt-2 text-[12px] font-semibold text-muted-foreground">{t('originals.title')}</h3>
      <OriginalRows of={{ path }} kept={kept} />
    </section>
  )
}

function FileOriginalsDialog({ of, name, onClose }: Shown & { onClose: () => void }) {
  const { t } = useTranslation('history')
  const kept = useFileOriginals(of)
  return (
    <Modal open onOpenChange={(open) => !open && onClose()}>
      <ModalContent size="md" data-testid="file-originals-dialog">
        <ModalHeader>
          <ModalTitle>{t('originals.title')}</ModalTitle>
          <ModalDescription>{t('originals.description', { name })}</ModalDescription>
        </ModalHeader>
        {kept === null ? (
          <p className="text-[13px] text-muted-foreground">{t('reading')}</p>
        ) : kept === 'failed' ? (
          <p className="text-[13px] text-muted-foreground" role="alert">{t('originals.readFailed')}</p>
        ) : !kept.length ? (
          <p className="text-[13px] text-muted-foreground" data-testid="file-originals-none">{t('originals.none')}</p>
        ) : (
          <OriginalRows of={of} kept={kept} />
        )}
        <ModalFooter>
          <Button size="md" variant="secondary" onClick={onClose}>{t('close')}</Button>
        </ModalFooter>
      </ModalContent>
    </Modal>
  )
}

/** The window's dialog `requestFileOriginals` opens. */
export function FileOriginalsHost() {
  const [shown, setShown] = useState<Shown | null>(null)
  useEffect(() => {
    const open = (event: Event) => setShown((event as CustomEvent<Shown>).detail)
    window.addEventListener(OPEN_EVENT, open)
    return () => window.removeEventListener(OPEN_EVENT, open)
  }, [])
  return shown ? <FileOriginalsDialog {...shown} onClose={() => setShown(null)} /> : null
}
