import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { FileIcon as File, FolderIcon as Folder, UploadIcon as Upload } from '@kition/tessera/icons/react'
import { Button, Modal, ModalContent, ModalDescription, ModalFooter, ModalHeader, ModalTitle, TextInput } from '@kition/tessera/ui'
import { cn } from '@/lib/cn'
import { listWorkspaceDocuments, type WorkspaceDocumentTreeItem } from '@/services/desktop'
import { hasSpaceAround } from '@/services/workspaceFiles'
import { extensionOf, sanitizeFileName } from '@kition/sdk/host'
import type { KitFilesPickParams, KitLinksPickParams } from '@kition/sdk/protocol'
import { visiblePath } from './kitionFiles'
import { KITION_KIT_HOST } from './kitionHost'
import { chosenPlaceToken, hasSystemPicker, pickFromComputer } from './pickWorkspaceFile'

type Entry = { path: string; name: string; folder: string; kind: 'file' | 'folder' }

/**
 * What a kit asks the picker for: files, a folder, or a place to save (`files/pick`), or existing
 * files to link where they are (`links/pick`, mode `link`). `confirmReplacement` hears the one file the person
 * was asked about and chose to replace, and the version it had when they were asked; without it, nothing may be replaced.
 */
export type WorkspacePickRequest = (KitFilesPickParams & { workspaceOnly?: boolean; confirmReplacement?: (path: string, version?: string) => void }) | ({ mode: 'link' } & KitLinksPickParams)

const parentOf = (path: string) => path.split('/').slice(0, -1).join('/')

function flatten(items: WorkspaceDocumentTreeItem[], out: Entry[] = []) {
  for (const item of items) {
    if (!visiblePath(item.path)) continue
    out.push({ path: item.path, name: item.name, folder: parentOf(item.path), kind: item.type })
    if (item.type === 'folder') flatten(item.children ?? [], out)
  }
  return out
}

/** The version of the file at `path` now, as the file system finds it: under another case where names have none, or made since the workspace was listed. */
const versionOf = (path: string) => KITION_KIT_HOST.stamp(path).catch(() => null)

/** Why no editor is given the file `path`: Kition's paths would name its neighbour without the spaces around it, or the file in the folder its backslash stands for. */
function refusal(path: string) {
  if (hasSpaceAround(path)) return 'spaceAroundName'
  return chosenPlaceToken(path) || visiblePath(path) ? null : 'backslashInName'
}

/**
 * The workspace picker a kit's `files/pick` opens (KitFiles 1.2 FA6): only the workspace's own
 * files and folders, never hidden ones; "Import from this computer" copies files into the
 * workspace first, beside the document. In Kition Desktop the system's own dialog is offered for
 * every mode: a folder of the workspace, or a place to save anywhere on this computer. For `links/pick` (mode `link`, Kit UI protocol
 * UI-N2) it offers only existing workspace files of `accept`, not the document itself, and no
 * import: a linked file stays where it is. Answers the chosen workspace paths; none when cancelled.
 */
function WorkspaceFilePicker({ request, documentPath, onSettle }: { request: WorkspacePickRequest; documentPath: string; onSettle: (paths: string[]) => void }) {
  const { t } = useTranslation('workspace')
  const [entries, setEntries] = useState<Entry[] | null>(null)
  const [query, setQuery] = useState('')
  const [chosen, setChosen] = useState<string[]>([])
  const [folder, setFolder] = useState(parentOf(documentPath))
  const suggestedName = request.mode === 'link' ? undefined : request.suggestedName
  const [name, setName] = useState(suggestedName ? sanitizeFileName(suggestedName) : '')
  const files = request.mode === 'open' || request.mode === 'link'
  const multiple = files && Boolean(request.multiple)
  const [importing, setImporting] = useState(false)
  const [outsideFolder, setOutsideFolder] = useState(false)
  const [refused, setRefused] = useState<{ name: string; why: NonNullable<ReturnType<typeof refusal>> } | null>(null)
  const accept = request.accept.map((extension) => extension.toLowerCase())

  useEffect(() => {
    let cancelled = false
    void listWorkspaceDocuments()
      .then((answer) => {
        if (!cancelled) setEntries(flatten(answer.items ?? []))
      })
      .catch(() => {
        if (!cancelled) setEntries([])
      })
    return () => {
      cancelled = true
    }
  }, [])

  const shown = useMemo(() => {
    const wanted = query.trim().toLowerCase()
    return (entries ?? [])
      .filter((entry) => (files ? entry.kind === 'file' && (!accept.length || accept.includes(extensionOf(entry.name))) : entry.kind === 'folder'))
      .filter((entry) => request.mode !== 'link' || entry.path !== documentPath)
      .filter((entry) => !wanted || entry.path.toLowerCase().includes(wanted))
      .sort((a, b) => a.path.localeCompare(b.path))
  }, [accept, documentPath, entries, files, query, request.mode])

  /** Answers the kit with `paths`, unless one would be taken for another file (`refusal`): the person hears why. `replaced` is the version of the file they chose to replace. */
  const settle = (paths: string[], replaces = false, replaced: string | null = null) => {
    for (const name of paths) {
      const why = refusal(name)
      if (why) return setRefused({ name, why })
    }
    setRefused(null)
    if (request.mode === 'save' && replaces) {
      if (replaced === null) request.confirmReplacement?.(paths[0]!)
      else request.confirmReplacement?.(paths[0]!, replaced)
    }
    onSettle(paths)
  }
  const choose = (path: string) => {
    setRefused(null)
    if (request.mode === 'save') setFolder(path)
    else setChosen((current) => (multiple ? (current.includes(path) ? current.filter((item) => item !== path) : [...current, path]) : [path]))
  }
  const savedName = sanitizeFileName(name || suggestedName || '')
  const saveExtension = extensionOf(savedName)
  const canSave = Boolean(name.trim()) && (!accept.length || accept.includes(saveExtension))
  const target = folder ? `${folder}/${savedName}` : savedName
  // What is at the place to save to, `null` for nothing. Nobody saves there before it is known: the version the person is
  // asked about is the one that is replaced.
  const [found, setFound] = useState<{ path: string; version: string | null } | null>(null)
  const there = found?.path === target ? found : null
  useEffect(() => {
    if (request.mode !== 'save' || !canSave) return
    let cancelled = false
    void versionOf(target).then((version) => {
      if (!cancelled) setFound({ path: target, version })
    })
    return () => {
      cancelled = true
    }
  }, [canSave, request.mode, target])
  const replaces = request.mode === 'save' && canSave && (there?.version != null || Boolean(entries?.some((entry) => entry.kind === 'file' && entry.path === target)))
  const confirm = () => {
    if (request.mode === 'save') settle(canSave ? [target] : [], replaces, there?.version)
    else settle(chosen)
  }
  // The system's own dialog (KitFiles 1.2 FA6): files to open (copied in from outside the
  // workspace), a folder of the workspace, or a place to save anywhere on this computer.
  const fromComputer = request.mode === 'open' || (request.mode !== 'link' && !request.workspaceOnly && hasSystemPicker())
  const chooseOnComputer = async () => {
    if (request.mode === 'link') return
    setImporting(true)
    setOutsideFolder(false)
    try {
      const { refs, refused: outside } = await pickFromComputer(documentPath, { ...request, accept, ...(savedName ? { suggestedName: savedName } : {}) })
      // The system's dialog asked before it answered with the name of a file that is there; which version it asked about, it does not say.
      const version = request.mode === 'save' && refs[0] && !chosenPlaceToken(refs[0]) ? await versionOf(refs[0]) : null
      if (refs.length) settle(multiple ? refs : refs.slice(0, 1), version !== null, version)
      else if (outside) setOutsideFolder(true)
    } finally {
      setImporting(false)
    }
  }

  const title = t(`kitEditor.filePicker.title.${request.mode}`)
  const selected = (path: string) => (request.mode === 'save' ? folder === path : chosen.includes(path))
  return (
    <Modal open onOpenChange={(open) => !open && onSettle([])}>
      <ModalContent size="md" data-testid="kit-file-picker" data-mode={request.mode}>
        <ModalHeader>
          <ModalTitle>{title}</ModalTitle>
          <ModalDescription>{t(`kitEditor.filePicker.body.${request.mode}`)}</ModalDescription>
        </ModalHeader>
        {request.mode === 'save' ? (
          <label className="grid gap-1.5 text-xs font-medium text-muted-foreground">
            <span>{t('kitEditor.filePicker.name')}</span>
            <TextInput size="lg" value={name} onChange={(event) => setName(event.target.value)} data-testid="kit-file-picker-name" />
          </label>
        ) : null}
        <TextInput size="md" value={query} onChange={(event) => setQuery(event.target.value)} placeholder={t('kitEditor.filePicker.search')} aria-label={t('kitEditor.filePicker.search')} data-testid="kit-file-picker-search" />
        <div className="max-h-72 min-h-32 overflow-auto rounded-lg border border-border" role="listbox" aria-label={title} aria-multiselectable={multiple ? true : undefined}>
          {request.mode === 'save' ? (
            <PickerRow icon={<Folder className="size-4" />} name={t('kitEditor.filePicker.workspaceRoot')} detail="" selected={folder === ''} onSelect={() => choose('')} testId="kit-file-picker-root" />
          ) : null}
          {entries === null ? <p className="px-3 py-4 text-[13px] text-muted-foreground">{t('kitEditor.filePicker.loading')}</p> : null}
          {entries !== null && !shown.length && request.mode !== 'save' ? <p className="px-3 py-4 text-[13px] text-muted-foreground" data-testid="kit-file-picker-empty">{t('kitEditor.filePicker.empty')}</p> : null}
          {shown.map((entry) => (
            <PickerRow
              key={entry.path}
              icon={entry.kind === 'folder' ? <Folder className="size-4" /> : <File className="size-4" />}
              name={entry.name}
              detail={entry.folder}
              selected={selected(entry.path)}
              onSelect={() => choose(entry.path)}
              onConfirm={request.mode === 'save' ? undefined : () => settle([entry.path])}
              testId="kit-file-picker-entry"
            />
          ))}
        </div>
        {outsideFolder ? <p className="text-[13px] text-muted-foreground" data-testid="kit-file-picker-outside">{t('kitEditor.filePicker.outsideWorkspace')}</p> : null}
        {refused !== null ? <p className="text-[13px] text-muted-foreground" role="alert" data-testid="kit-file-picker-space">{t(`kitHost.${refused.why}`, { name: refused.name })}</p> : null}
        {replaces ? <p className="text-[13px] text-muted-foreground" data-testid="kit-file-picker-replaces">{t('kitEditor.filePicker.replaces', { name: savedName })}</p> : null}
        <ModalFooter>
          {fromComputer ? (
            <Button size="md" variant="subtle" className="mr-auto" disabled={importing} onClick={() => void chooseOnComputer()} data-testid="kit-file-picker-import">
              <Upload className="size-4" />
              {t(request.mode === 'open' ? 'kitEditor.filePicker.import' : `kitEditor.filePicker.computer.${request.mode}`)}
            </Button>
          ) : null}
          <Button size="md" variant="subtle" onClick={() => onSettle([])} data-testid="kit-file-picker-cancel">
            {t('kitEditor.filePicker.cancel')}
          </Button>
          <Button size="md" variant="primary" disabled={request.mode === 'save' ? entries === null || !canSave || there === null : !chosen.length} onClick={confirm} data-testid="kit-file-picker-confirm">
            {t(`kitEditor.filePicker.confirm.${request.mode}`)}
          </Button>
        </ModalFooter>
      </ModalContent>
    </Modal>
  )
}

function PickerRow({ icon, name, detail, selected, onSelect, onConfirm, testId }: {
  icon: ReactNode
  name: string
  detail: string
  selected: boolean
  onSelect: () => void
  onConfirm?: () => void
  testId: string
}) {
  return (
    <button
      type="button"
      role="option"
      aria-selected={selected}
      className={cn('flex w-full min-w-0 items-center gap-2 px-3 py-2 text-left text-[13px] hover:bg-muted/60', selected && 'bg-accent text-accent-foreground')}
      onClick={onSelect}
      onDoubleClick={onConfirm}
      data-testid={testId}
    >
      <span className="shrink-0 text-muted-foreground">{icon}</span>
      <span className="min-w-0 flex-1 truncate font-medium text-foreground">{name}</span>
      {detail ? <span className="min-w-0 truncate text-xs text-muted-foreground">{detail}</span> : null}
    </button>
  )
}

/**
 * The workspace picker a kit editing `documentPath` asks for (`pick` answers the chosen workspace
 * paths, none when cancelled); `dialog` is the picker while one is open.
 */
export function useWorkspacePicker(documentPath: string): { pick: (request: WorkspacePickRequest) => Promise<string[]>; dialog: ReactNode } {
  const [asked, setAsked] = useState<{ request: WorkspacePickRequest; settle: (paths: string[]) => void } | null>(null)
  const pending = useRef<((paths: string[]) => void) | null>(null)
  useEffect(() => () => {
    pending.current?.([])
    pending.current = null
  }, [documentPath])
  const pick = useCallback((request: WorkspacePickRequest) => new Promise<string[]>((settle) => {
    if (pending.current) return settle([])
    pending.current = settle
    setAsked({ request, settle })
  }), [])
  const dialog = asked ? (
    <WorkspaceFilePicker
      request={asked.request}
      documentPath={documentPath}
      onSettle={(paths) => {
        pending.current = null
        asked.settle(paths)
        setAsked(null)
      }}
    />
  ) : null
  return { pick, dialog }
}
