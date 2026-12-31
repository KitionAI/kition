import { useEffect, useRef, useState, type ReactNode } from 'react'
import i18next from 'i18next'
import { useTranslation } from 'react-i18next'
import { getCurrentLocale } from '@/i18n'
import { LoaderCircleIcon as Loader2 } from '@kition/tessera/icons/react'
import { WORKSPACE_RELOAD_EVENT } from '@/api/invalidation'
import { notifyKitFileChanged, writeKitFile } from '@/api/kits'
import { Button } from '@kition/tessera/ui'
import { DocumentSchemaBanner } from '@/components/DocumentSchemaBanner'
import { FileNotice } from '@/components/states'
import { notify } from '@/lib/notify'
import { kitCommentIdentity } from '@/services/documentComments'
import { useDocumentSchemaNotice } from '@/services/documentSchema'
import { fileError, mountKit, type KitConnection, type KitHostHandlers, type KitLinksPickParams, type KitOpenParams, type KitOpenResult, type KitUiConfig } from '@kition/sdk/host'
import { KITION_CAPABILITY_SETS } from './capabilitySets'
import { kitSchemaNotices } from './kitSchemaNotices'
import { COMPUTER_FONTS } from './computerFonts'
import { KITION_KIT_HOST, readKitFile, readKitKdmState, stampKitFile, type HeldDocumentData } from './kitionHost'
import { documentDataConflict, DocumentDataConflictBanner } from './documentDataConflict'
import { checkpointBeforeAgentWrite, kitHistoryHandlers } from './kitCheckpoints'
import { agentInspect, kitEditorState } from './editorState'
import { openWithUnsavedEdits, registerBridgeEditor, reportBridgeChange } from './kitBridge'
import { bridgeModel, bridgeReads, registerPackageSchema } from './kitBridgeModel'
import { setKitDraft } from './kitDrafts'
import { kitionActions } from './kitActions'
import { kitionHostActions, type KitHostActionContext } from './kitHostActions'
import { kitionGenerate } from './kitGenerate'
import { kitionFetchImage } from './kitFetchImage'
import { KitDraftControls } from './KitDraftReview'
import { markKitDocumentShown, registerKitConnection } from './kitConnections'
import { followKitFileChanges } from './kitFileChanges'
import { registerKitTestFrame } from './kitTestBridge'
import { kitionTheme, watchKitionTheme } from './kitionTheme'
import { openingView, useKitReveal } from './kitViews'
import { chosenPlace, pickWorkspaceFile, writeChosenPlace } from './pickWorkspaceFile'
import { readExternalDocument, registerUntitledSave, saveExternalDocument, stampExternalDocument, untitledDocument, untitledDocumentPlaced, type UntitledKitDocument } from './untitledDocuments'
import { holdReplacedData } from './replacedDocumentData'
import { untitledFirstSave } from './untitledFirstSave'
import { openConfirmedUrl, useOpenUrlConfirmation } from './KitOpenUrlDialog'
import { openFailureKind, openFailureLimit, saveFailure, saveFailureText } from './kitFailures'
import { getDesktopBridge } from '@/services/desktopClient/bridge'
import { resolveKitResourcesURL } from '@/services/workspaceFiles'
import { inferWorkspaceItemFormat, kitForWorkspaceFormat } from '@/services/workspaceFormats'
import { kitSaveAs, SAVE_AS_EVENT } from './kitSaveAs'
import { relayShortcut, useKitAppShortcuts } from './kitAppShortcuts'
import { useDesktopPaste } from './kitDesktopPaste'
import { kitAssetServices, kitFileServices, type KitFileActions } from './kitFileServices'
import { kitSendCopy, unpackBeforeOpening } from './kitPackages'
import { forgetKitLinks, kitLinkPaths, setKitLinks } from './kitLinks'
import { kitPersonalUi } from './kitPersonalUi'
import { kitionExportReveal, kitionFilesOption } from './kitionFiles'
import { kitExports, openInPlace, type KitExports } from './kitExports'
import { useWorkspacePicker, type WorkspacePickRequest } from './WorkspaceFilePicker'
import { recordSavedEdit } from '@/services/desktopState'
import { agentSaveWrites, checklistItemOfSave } from './kitSaveChecklist'
import { noteProactiveInput, noteProactiveMoment } from '@/features/proactive/public'

/** An embedded kit UI in Kition: its package under `public/kits/<dir>/`. */
export type EmbeddedKit = { kitId: string; dir: string; entry?: string }

/**
 * Kition's shortcuts the kit forwards (the kit saves itself with Cmd+S). Cmd+K stays the kit's
 * (Word, Slide, and Sheet insert links with it); Cmd+. opens Kition's command palette from
 * inside a kit instead, a key no kit binds (kit-editor's RESERVED_SHORTCUTS). Kition's other
 * shortcuts, and the combos the person changed, are the kit's first (`kitAppShortcuts.ts`).
 */
const HOST_SHORTCUTS = ['Cmd+N', 'Cmd+O', 'Cmd+W', 'Cmd+T', 'Cmd+,', 'Cmd+Q', 'Cmd+.']

/**
 * The kit editors' display modes in Kition (Kit UI protocol section 9, `ui.modes`): Menus and
 * Classic only. The frame then lists only these two, never enters Focus (its Cmd+\ does nothing),
 * and steps a narrow Classic down to Menus. An editable document opens in `preset` until the person
 * chooses; a read-only one (`preset` null) presets nothing, so the frame opens it in Menus.
 */
function kitionKitUi(preset: 'menus' | 'classic' | null): KitUiConfig {
  return { modes: { allowed: ['menus', 'classic'], ...(preset ? { default: preset } : {}) } }
}

/**
 * The mode an editable document of the kit in package `dir` opens in: the kit's own default
 * (`kit.json` `ui.display`) when it is Menus, else Classic (also in place of Single line, and for
 * a kit that names none or whose manifest does not load).
 */
async function kitOpeningMode(dir: string): Promise<'menus' | 'classic'> {
  const response = await fetch(`/kits/${dir}/kit.json`, { cache: 'no-store' }).catch(() => null)
  const manifest = response?.ok ? ((await response.json().catch(() => null)) as { ui?: { display?: unknown } } | null) : null
  return manifest?.ui?.display === 'menus' ? 'menus' : 'classic'
}

/** A workspace-relative path the kit may name: no absolute paths, nothing above the root (UI-H2). */
function workspacePath(path: string) {
  const parts = path.replace(/\\/g, '/').split('/').filter((part) => part && part !== '.')
  if (path.startsWith('/') || parts.some((part) => part === '..') || !parts.length) throw new Error(`${path} is outside the workspace`)
  return parts.join('/')
}

/** The document's own path: a kit saves only its document, and keeps only its document's KDM state. */
function documentPath(wanted: string, path: string) {
  const checked = workspacePath(wanted)
  if (checked !== workspacePath(path)) throw new Error(`${wanted} is not this editor's document`)
  return checked
}

/** A file name not taken yet: `name.ext`, then `name 2.ext`, … (exports and new files, H5). */
async function unusedPath(path: string) {
  if ((await KITION_KIT_HOST.stamp(path)) == null) return path
  const dot = path.lastIndexOf('.')
  const [stem, extension] = dot > path.lastIndexOf('/') ? [path.slice(0, dot), path.slice(dot)] : [path, '']
  for (let number = 2; number < 1000; number += 1) {
    const candidate = `${stem} ${number}${extension}`
    if ((await KITION_KIT_HOST.stamp(candidate)) == null) return candidate
  }
  throw new Error(`no free name for ${path}`)
}

/**
 * What a kit may read (`host/read`) and ask the stamp of (`host/stamp`): its own document, through
 * Kition's file service wherever the document is; and any other workspace file whose path has no
 * hidden segment, through the kit file service (which the runtime confines the same way): the
 * files beside the document, and those its links name elsewhere (film and motion clips, linked
 * pictures). Never Kition's own store (`.kition/`, other documents' KDM states and comment threads)
 * or any other hidden file or folder (rule LR2). The lent files engines read follow the same rule.
 */
function readableFile(wanted: string, path: string) {
  const checked = workspacePath(wanted)
  if (checked === workspacePath(path)) return { path: checked, own: true }
  if (checked.split('/').some((part) => part.startsWith('.'))) throw new Error(`${wanted} is not readable by a kit`)
  return { path: checked, own: false }
}

/** `host/read` from the kit editing `path`, within what it may read (`readableFile`); `readOwn` reads its own document. */
async function readForKit(path: string, { path: wanted, offset, length }: Parameters<KitHostHandlers['read']>[0], readOwn: (path: string) => Promise<{ bytes: ArrayBuffer; stamp: string | null }> = KITION_KIT_HOST.read) {
  const file = readableFile(wanted, path)
  const read = file.own ? await readOwn(file.path) : await readKitFile(file.path)
  const bytes = offset != null || length != null ? read.bytes.slice(offset ?? 0, length != null ? (offset ?? 0) + length : undefined) : read.bytes
  return { bytes, version: read.stamp ?? '', size: read.bytes.byteLength }
}

/**
 * Whether a save gives the file its password: its bytes open only with one, and the file they replace may not. No copy
 * of that file is kept then, which anybody could read. (@kition/sdk names the member from its next version on.)
 */
const protectsFile = (params: object) => 'protects' in params && params.protects === true

/**
 * `host/write` from the kit editing `path`: a save writes only that document; exports and new
 * files are new files under unused names. The runtime holds both rules too: a save names its
 * document and the version its editor holds of it, and no other write replaces a file.
 */
async function writeForKit(path: string, readOnly: boolean, params: Parameters<KitHostHandlers['write']>[0]) {
  const { path: wanted, bytes, mode, expected } = params
  if (mode === 'save' && readOnly) throw new Error(`${path} is open read-only`)
  const target = mode === 'save' ? documentPath(wanted, path) : await unusedPath(workspacePath(wanted))
  // A save over no version, with no file there: the person kept the edits of a document that was moved
  // or deleted. It is made anew, and replaces none that came there meanwhile.
  const anew = mode === 'save' && expected === null && (await KITION_KIT_HOST.stamp(target)) == null
  try {
    await writeKitFile(target, new Uint8Array(bytes), mode === 'save' && !anew ? { document: target, expected, ...(protectsFile(params) ? { protects: true } : {}) } : {})
  } catch (error) {
    throw saveFailure(error)
  }
  // The workspace tree reads the saved file's outline again.
  notifyKitFileChanged(target)
  // An export or a new file is a file the tree does not list yet, and the watcher reports no write of Kition's own.
  if (mode !== 'save' || anew) window.dispatchEvent(new CustomEvent(WORKSPACE_RELOAD_EVENT, { detail: { treeOnly: true } }))
  return { path: target, version: (await KITION_KIT_HOST.stamp(target)) ?? '' }
}

/**
 * A kit that draws its own editor (Kition platform `docs/platform/kits/ui.md`): its UI in an iframe, driven over the
 * Kit UI protocol. Kition serves its files, theme, language, and shortcuts, and forwards the Kit
 * AI bridge to it.
 */
/**
 * A KDM state a kit shows instead of its document's file (the document at a point of its version history): the kit
 * opens it read-only, saves nothing, and is no editor of the file (no agent or bridge registration).
 */
export type KitPreview = { snapshot: ArrayBuffer; blobs: ArrayBuffer }

/**
 * The version of the kit's package this Kition ships (its `kit-ui.json`), once `wanted`: for the
 * notice of a document a newer kit edited.
 */
function useKitPackageVersion(dir: string, wanted: boolean) {
  const [version, setVersion] = useState<string | null>(null)
  useEffect(() => {
    if (!wanted) return undefined
    let cancelled = false
    void fetch(`/kits/${dir}/kit-ui.json`, { cache: 'no-store' })
      .then(async (response) => (response.ok ? ((await response.json()) as { version?: unknown }) : null))
      .then((marker) => {
        if (!cancelled && typeof marker?.version === 'string') setVersion(marker.version)
      })
      .catch(() => undefined)
    return () => {
      cancelled = true
    }
  }, [dir, wanted])
  return version
}

const OPEN_FAILURE_MESSAGE = {
  damaged: 'kitEditor.openFailedMessage',
  unreachable: 'kitEditor.openUnreachableMessage',
  engine: 'kitEditor.openEngineMessage',
  tooLarge: 'kitEditor.openTooLargeMessage',
} as const

/** The plain message for `failure`: a too-large file names the kit's limit when its reason gives one. */
function openFailureMessage(t: (key: string, values?: Record<string, string>) => string, failure: string, type: string) {
  const kind = openFailureKind(failure)
  const limit = kind === 'tooLarge' ? openFailureLimit(failure) : undefined
  if (kind === 'tooLarge' && !limit) return t('kitEditor.openTooLargeNoLimitMessage', { type })
  return t(OPEN_FAILURE_MESSAGE[kind], limit ? { type, limit } : { type })
}

/** Shown over the frame when the kit could not open the file: which file, that it is unchanged, why in plain words, and the kit's reason under Technical details. */
function KitOpenFailure({ path, kitName, failure, onRetry }: { path: string; kitName: string; failure: string; onRetry: () => void }) {
  const { t } = useTranslation('workspace')
  return (
    <FileNotice
      title={t('kitEditor.openFailedTitle', { name: fileName(path) })}
      message={openFailureMessage(t, failure, fileTypeName(path, kitName))}
      detail={failure}
      data-testid="kit-open-failed"
    >
      <Button size="md" variant="secondary" onClick={onRetry} data-testid="kit-open-retry">
        {t('kitEditor.tryAgain')}
      </Button>
    </FileNotice>
  )
}

/**
 * The open failure over the frame; trying again opens the kit again in a new page. When the kit cannot open the
 * file itself, `refused` shows the file instead, if there is a way to.
 */
function KitOpenFailureCover({ refused, ...props }: { path: string; kitName: string; failure: string; onRetry: () => void; refused?: ReactNode }) {
  if (refused && ['damaged', 'tooLarge'].includes(openFailureKind(props.failure))) return <div className="absolute inset-0 bg-background">{refused}</div>
  return (
    <div className="absolute inset-0 flex items-center justify-center bg-background p-8">
      <KitOpenFailure {...props} />
    </div>
  )
}

/** The file's name, the last part of its workspace path. */
function fileName(path: string) {
  return path.split('/').pop() || path
}

/** How the notice names the file's type: its extension in capitals (PSD), or the kit's name. */
function fileTypeName(path: string, kitName: string) {
  const match = /\.([^./]+)$/.exec(fileName(path))
  return match ? match[1].toUpperCase() : kitName
}

/** The native menu's Save As, enabled while `connection` is the open editor of the active tab (`null`: none is). */
function useSaveAsMenu(menu: { current: (() => Promise<unknown>) | null }, connection: KitConnection | null) {
  useEffect(() => {
    if (!connection) return
    const bridge = getDesktopBridge()
    void bridge?.SetSaveAsEnabled?.(true)
    const saveAs = () => {
      void menu.current?.().catch((error: unknown) => notify.error(error instanceof Error ? error.message : String(error)))
    }
    window.addEventListener(SAVE_AS_EVENT, saveAs)
    return () => {
      window.removeEventListener(SAVE_AS_EVENT, saveAs)
      void bridge?.SetSaveAsEnabled?.(false)
    }
  }, [connection, menu])
}

/** Covers the frame while the kit opens its document. */
function KitOpening({ label }: { label: string }) {
  return (
    <div className="pointer-events-none absolute inset-0 flex items-center justify-center gap-2 bg-background text-sm text-muted-foreground" data-testid="kit-opening">
      <Loader2 className="size-4 animate-spin" aria-hidden="true" />
      {label}
    </div>
  )
}

/**
 * Links (KitLinks 1.0 section 5): files open in Kition's tabs (`onOpenLink`, when the editor has
 * it), web addresses in the system's browser after the person confirmed them (OP8). Both work in
 * read-only documents (OP5).
 */
/** `host/stamp`: the version of the document's own file (none for a document not saved yet) or of a file beside it the kit may read. */
async function stampForKit(document: string, { path: wanted }: { path: string }, made: UntitledKitDocument | null) {
  const file = readableFile(wanted, document)
  if (file.own && made) return { version: await stampExternalDocument(made) }
  return { version: file.own ? await KITION_KIT_HOST.stamp(file.path) : await stampKitFile(file.path) }
}

/**
 * `host/describe`: whether a workspace file the kit may read (`readableFile`) exists, from its
 * stamp as `host/stamp` gives it, and which kit of this build opens it, so the kit can show a file
 * its document links as a card without reading it (capability `describe-file`). A document outside the
 * workspace has a name and no folder, and so has a file beside it: Kition does not look there, so a
 * name that is no file of the workspace is refused, as any path outside it is.
 */
async function describeForKit(document: string, { path: wanted }: { path: string }, made: UntitledKitDocument | null) {
  const file = readableFile(wanted, document)
  const { version } = await stampForKit(document, { path: file.path }, made)
  if (made?.external && version == null && !file.path.includes('/')) throw fileError('not-allowed', `${wanted} is not in the workspace, nor is the document`)
  const entry = kitForWorkspaceFormat(inferWorkspaceItemFormat(file.path))
  return { exists: version != null, ...(entry ? { kit: { name: entry.name, title: entry.title } } : {}) }
}

/** How the frame reads its own document: the file, in the workspace or outside it, or the bytes of a document a kit made. */
function ownReader(made: UntitledKitDocument | null): (path: string) => Promise<{ bytes: ArrayBuffer; stamp: string | null }> {
  if (made?.external) return () => readExternalDocument(made)
  return made ? async () => ({ bytes: made.bytes.slice(0), stamp: null }) : KITION_KIT_HOST.read
}

/**
 * Which saves keep versions: `saved` is told of each save (the kit writes the file first), and the
 * KDM state write that follows it (`write`) answers whether the version history recorded it as a
 * checkpoint of the document saved (`target`, a Save As destination included). A person's save
 * recorded so is told to the proactive surfaces; a file saved outside the workspace, a commenter's
 * write, the agent's save, or the browser preview (no history) is not.
 */
function checkpointedSaves(write: NonNullable<KitHostHandlers['kdmStateWrite']>, target: () => string, by: () => 'agent' | 'person') {
  let savedAt: string | null = null
  return {
    saved: (path: string) => {
      savedAt = path
    },
    kdmStateWrite: async (params: Parameters<typeof write>[0]) => {
      const saved = savedAt
      savedAt = null
      const document = target()
      const written = await write(params)
      if (saved === document && typeof written === 'object' && written.checkpoint && by() === 'person') noteProactiveMoment({ type: 'documentCheckpointSaved', path: saved })
      return written
    },
  }
}

/**
 * `host/read`, `host/stamp`, `host/describe`, and `host/write` for the frame of `path`: a document a kit made
 * (`made`) reads from memory, has no stamp, and asks where at its first save; a file from outside
 * the workspace reads, stamps and saves where it is.
 */
function fileHandlers({ path, kitId, made, readOnly, exports, saveAs, firstSave, pick, notSaved, saving, saved }: { firstSave: ReturnType<typeof untitledFirstSave>; saveAs: ReturnType<typeof kitSaveAs>; exports: Pick<KitExports, 'add'>; path: string; kitId: string; made: UntitledKitDocument | null; readOnly: boolean; pick: (request: WorkspacePickRequest) => Promise<string[]>; notSaved: () => string; saving: () => Parameters<typeof checklistItemOfSave>[0]; saved: (path: string) => void }): Pick<KitHostHandlers, 'read' | 'stamp' | 'write' | 'describe'> {
  return {
    read: (params) => readForKit(path, params, ownReader(made)),
    stamp: (params) => stampForKit(path, params, made),
    describe: (params) => describeForKit(path, params, made),
    write: async (params) => {
      const before = params.mode === 'save' ? saving() : null
      const written = await writeFile(params)
      // A successful save counts as a saved edit, and may check off a Getting Started item, in one
      // change (kept on this computer only; the window waits for it before it closes).
      if (before) {
        void recordSavedEdit(new Date(), checklistItemOfSave(before))
        saved(written.path)
      }
      return written
    },
  }

  async function writeFile(params: Parameters<KitHostHandlers['write']>[0]) {
    const destination = params.mode === 'save' ? saveAs.destination() : null
    if (destination && !readOnly) {
      documentPath(params.path, path)
      await destination.write(params.bytes)
      return { path: destination.path, version: (await KITION_KIT_HOST.stamp(destination.path)) ?? '' }
    }
    // A file opened from outside the workspace saves in its place, over the version its editor knows only.
    if (made?.external && params.mode === 'save' && !readOnly) {
      documentPath(params.path, path)
      try {
        return { path, version: await saveExternalDocument(made, new Uint8Array(params.bytes), params.expected, protectsFile(params)) }
      } catch (error) {
        throw saveFailure(error)
      }
    }
    if (!made || params.mode !== 'save') {
      const written = await writeForKit(path, readOnly, params)
      if (params.mode === 'export') exports.add(written.path)
      return written
    }
    documentPath(params.path, path)
    return saveUntitled(made, kitId, params.bytes, pick, notSaved(), firstSave.fileWritten)
  }
}

/**
 * The first save of a document a kit made (KitFiles 1.2 FA19): it asks where, as Save As does, in
 * Kition's picker (the workspace, or anywhere on this computer through the system's dialog). Saved
 * in the workspace, its tab becomes the file's tab (`untitledFirstSave`); saved outside it, the tab is that file's
 * (`saveOutside`). Nothing chosen: not saved, `notSaved` says why.
 */
async function saveUntitled(made: UntitledKitDocument, kitId: string, bytes: ArrayBuffer, pick: (request: WorkspacePickRequest) => Promise<string[]>, notSaved: string, fileWritten: ReturnType<typeof untitledFirstSave>['fileWritten']) {
  const { name } = made
  const extension = /\.([^./]+)$/.exec(name)?.[1]?.toLowerCase()
  let replacement: { path: string; version?: string } | undefined
  const [target] = await pick({
    purpose: i18next.t('kitHost.saveNewDocument', { ns: 'workspace' }), mode: 'save', accept: extension ? [extension] : [], suggestedName: name,
    confirmReplacement: (selected, version) => { replacement = { path: selected, version } },
  })
  if (!target) throw new Error(notSaved)
  const outside = chosenPlace(target)
  if (outside) return { path: name, version: await saveOutside(made, outside, bytes) }
  const checked = workspacePath(target)
  // The version of the file the person chose to replace, as the picker asked about it: a later one is asked about again.
  // Any other file that is there by then is not theirs to lose: a new file is written, and the runtime writes one over nothing.
  const replaced = replacement?.path === target ? replacement.version : null
  let held: HeldDocumentData | undefined
  let refused: 'saveAsDestinationUnsaved' | 'saveAsFileChanged' | null = null
  try {
    if (replaced != null) held = await holdReplacedData(checked, kitId)
    // Not under an editor that has edits of that file: its next save would find another document there.
    if (openWithUnsavedEdits(checked)) refused = 'saveAsDestinationUnsaved'
    else if (replaced != null && (await KITION_KIT_HOST.stamp(checked)) !== replaced) refused = 'saveAsFileChanged'
    else await writeKitFile(checked, new Uint8Array(bytes), replaced != null ? { document: checked } : {})
  } catch (error) {
    throw new Error(saveFailureText(error))
  }
  if (refused) throw new Error(i18next.t(`kitHost.${refused}`, { ns: 'workspace' }))
  notifyKitFileChanged(checked)
  window.dispatchEvent(new Event(WORKSPACE_RELOAD_EVENT))
  const version = (await KITION_KIT_HOST.stamp(checked)) ?? ''
  fileWritten(checked, held)
  return { path: checked, version }
}

/** Saves the new document `made` outside the workspace, where the person chose; its next save goes there too. Answers the file's version. */
async function saveOutside(made: UntitledKitDocument, { token, name }: { token: string; name: string }, bytes: ArrayBuffer) {
  try {
    await writeChosenPlace(token, new Uint8Array(bytes), true)
  } catch (error) {
    throw new Error(saveFailureText(error))
  }
  // The file is saved whatever happens now; without its token the next save asks where again.
  const file = await getDesktopBridge()?.KeepWrittenFile?.(token).catch(() => null)
  if (file) untitledDocumentPlaced(made, name, bytes, file)
  return file?.version ?? ''
}

/**
 * `links/pick` (Kit UI protocol, UI-N2): the person chooses existing workspace files in
 * Kition's own picker, which offers only `accept`'s visible files and not the document; nothing
 * is copied. Answers their workspace paths and stamps; `mountKit` names them from the document's
 * folder. `host/read` and `host/stamp` serve them like the other files a kit may read (UI-N3).
 */
async function pickLinkedFiles(pick: (request: WorkspacePickRequest) => Promise<string[]>, document: string, params: KitLinksPickParams) {
  const paths = await pick({ mode: 'link', ...params })
  const readable = paths.filter((wanted) => {
    try {
      return !readableFile(wanted, document).own
    } catch {
      return false
    }
  })
  return Promise.all(readable.map(async (path) => ({ path, version: await stampKitFile(path).catch(() => null) })))
}

/** `host/notify`: the kit's notice as one of Kition's toasts. */
function showKitNotice(notice: { level?: string; title: string; description?: string }) {
  const show = notice.level === 'error' ? notify.error : notice.level === 'success' ? notify.success : notice.level === 'warning' ? notify.warning : notify.info
  show(notice.title, notice.description ? { description: notice.description } : undefined)
}

/**
 * Kition's own requests a kit may make: what it generates with the person's models (Kit UI
 * protocol section 7j), Kition's features it offers controls for (7j: open Settings to set up AI),
 * and pictures pasted by their web address (7l). None of those for a preview or a read-only
 * document, which the kit cannot write an answer into. Kition Desktop's host actions
 * (`kitHostActions.ts`: printing and the rest of docs/kits.md's list) for every frame but a preview.
 */
function kitionRequests(writable: boolean, host: KitHostActionContext | null): Pick<KitHostHandlers, 'generate' | 'actions' | 'fetchImage'> {
  const actions = { ...(writable ? kitionActions() : {}), ...(host ? kitionHostActions(host) : {}) }
  return { ...(writable ? { generate: (params) => kitionGenerate(params), fetchImage: kitionFetchImage } : {}), ...(Object.keys(actions).length ? { actions } : {}) }
}

/**
 * `host/open` and `host/openUrl`. A file the frame just exported in its own kit's format opens in this tab in the
 * document's place (`kitExports`: Save as Kition Document and the like); any other file through `onOpenLink`.
 */
function linkHandlers(latest: { current: { onOpenLink?: (params: KitOpenParams) => Promise<KitOpenResult>; askUrl: (url: string) => Promise<boolean> } }, inPlace?: { path: string; exports: KitExports }): Pick<KitHostHandlers, 'open' | 'openUrl'> {
  const { onOpenLink } = latest.current
  const open = (params: KitOpenParams) => {
    const target = inPlace?.exports.replacement(params, inPlace.path)
    if (!target || !inPlace) return (latest.current.onOpenLink ?? onOpenLink)!(params)
    openInPlace(target, inPlace.path)
    return Promise.resolve({ opened: true })
  }
  return {
    open: onOpenLink ? open : undefined,
    openUrl: openConfirmedUrl((url) => latest.current.askUrl(url)),
  }
}

/**
 * `onOpenLink` opens a workspace file a link in the kit names (`host/open`, KitLinks 1.0 OP2 to
 * OP5); without it the kit offers no opening of files. Web addresses (`host/openUrl`) open in the
 * system's browser once the person confirmed them (OP8).
 */
/**
 * `untitled` opens a document a kit made (`files/openDocument`, KitFiles 1.2 FA19) instead of a
 * workspace file: `path` is then its name. It opens from memory, and its first save asks where
 * (`saveUntitled`); until then it is no editor of a file (no agent, history, or bridge). A file
 * Open With opened from outside the workspace opens the same way, and saves in its own place.
 *
 * `fileActions` are the workspace's flows for the document (New, Rename, Move, Show in Finder,
 * Delete), which the kit's File menu offers as host services; never for a preview or an untitled
 * document. `refused` shows a file the kit cannot open some other way.
 */
export function KitFrame({ kit, path, active, onOpenAgent, onOpenLink, fileActions, preview, untitled, refused }: { refused?: ReactNode; kit: EmbeddedKit; path: string; active: boolean; onOpenAgent?: () => void; onOpenLink?: (params: KitOpenParams) => Promise<KitOpenResult>; fileActions?: KitFileActions; preview?: KitPreview; untitled?: { id: string } }) {
  const { t, i18n } = useTranslation('workspace')
  const frame = useRef<HTMLIFrameElement>(null)
  const saveAsMenu = useRef<(() => Promise<unknown>) | null>(null)
  const [connection, setConnection] = useState<KitConnection | null>(null)
  const [failure, setFailure] = useState<string | null>(null)
  const openUrl = useOpenUrlConfirmation()
  const picker = useWorkspacePicker(path)
  const latest = useRef({ onOpenAgent, onOpenLink, fileActions, askUrl: openUrl.ask, t })
  latest.current = { onOpenAgent, onOpenLink, fileActions, askUrl: openUrl.ask, t }
  // A preview shows a past version: read-only.
  const readOnly = Boolean(preview)
  // Counts the kits opened again (after a failed open), each in a new page: a kit page answers one handshake.
  const [reopened, setReopened] = useState(0)
  const reopen = () => (setFailure(null), setReopened((count) => count + 1))
  // The frame whose page was asked for its handshake: opening again in it would wait forever.
  const asked = useRef<HTMLIFrameElement | null>(null)
  const [conflict] = useState(documentDataConflict)
  const src = `/kits/${kit.dir}/${kit.entry ?? 'index.html'}`
  // A document a newer kit edited (Kition platform rules M5a and M20): its notice names
  // the kit and the version this Kition ships.
  const [detached, untitledId] = [Boolean(preview || untitled), untitled?.id ?? null]
  const schemaNotice = useDocumentSchemaNotice(detached ? undefined : path)
  const kitVersion = useKitPackageVersion(kit.dir, Boolean(schemaNotice))
  const kitName = t(`documentSchema.kits.${kit.kitId.replace(/^kit\./, '')}`, { defaultValue: kit.kitId })

  useEffect(() => {
    const element = frame.current
    if (!element) return undefined
    if (asked.current === element) {
      setReopened((count) => count + 1)
      return undefined
    }
    let mounted: KitConnection | null = null
    let closed = false
    let state = { dirty: false, revision: 0 }
    // Who made the last edit: a save after an agent's edits is the agent's checkpoint in the history.
    let lastBy: 'agent' | 'person' = 'person'
    // The saves the agent asked for, each owning its one write (Getting Started counts only the person's).
    const agentSaves = agentSaveWrites()
    let withdraw: (() => void) | null = null
    // The workspace as the kit's file storage (KitFiles 1.0), for a kit whose manifest asks for files.
    let files: Awaited<ReturnType<typeof kitionFilesOption>> = null
    // Newer-kit notices (Kit UI protocol section 7f).
    const schema = detached ? null : kitSchemaNotices(path, kit.kitId)
    const made = untitledId ? untitledDocument(untitledId) : null
    // A run of this effect that is cleaned up (StrictMode's first run, a closed tab) must not take
    // the kit's one handshake from the run that replaces it.
    const abandon = new AbortController()
    const saveAs = kitSaveAs({ path, kitId: kit.kitId, untitledId, pick: picker.pick, revision: () => state.revision })
    const exports = kitExports({ kitId: kit.kitId, revision: () => state.revision })
    const revealExport = preview ? undefined : kitionExportReveal(exports.paths)
    // The document data this editor read: its writes go over nothing committed since.
    const held = conflict.opening()
    const firstSave = untitledFirstSave(untitledId, () => mounted?.capabilities.includes('kdm-state') ?? false)
    const history = kitHistoryHandlers({ held, refused: (destination) => conflict.refused(mounted?.capabilities, destination), replaced: () => (saveAs.destination() ? saveAs.destination()?.held : firstSave.held()), path, kitId: kit.kitId, preview: detached, outside: () => Boolean(made?.external), lastBy: () => lastBy, checkPath: documentPath, saveDestination: () => saveAs.destination()?.path ?? firstSave.destination() })
    const saves = checkpointedSaves((params) => firstSave.dataWrite(async () => history.kdmStateWrite!(params)), () => saveAs.destination()?.path ?? firstSave.destination() ?? path, () => lastBy)
    const start = async () => {
      try {
        if (untitledId && !made) throw new Error(latest.current.t('kitEditor.untitledGone'))
        // A copy someone sent (a Kition package) becomes its document, its assets the workspace's, before it opens.
        if (!detached) await unpackBeforeOpening(path, () => latest.current.t)
        if (closed) return
        const { bytes, stamp } = await ownReader(made)(path)
        if (closed) return
        // A preview opens its snapshot alone: the kit gets no file bytes, so that the snapshot is the
        // document, and reads it as the KDM state saved with the file as it is now.
        const fileStamp = preview ? (stamp ?? (await KITION_KIT_HOST.stamp(path))) : null
        const comments = await kitCommentIdentity(readOnly)
        files = preview ? null : await kitionFilesOption({ kit: kit.kitId, dir: kit.dir, document: made ? null : path, readOnly, pick: picker.pick, revealExport, principal: comments.me })
        if (closed) return
        const openingMode = readOnly ? null : await kitOpeningMode(kit.dir)
        if (closed) return
        let fromPreview = preview && fileStamp ? { snapshot: preview.snapshot, blobs: preview.blobs, fileStamp } : null
        const lend = KITION_KIT_HOST.lend?.(path) ?? undefined
        const [theme, personal] = [kitionTheme(), kitPersonalUi(kit.kitId, kitionKitUi(openingMode))]
        asked.current = element
        mounted = await mountKit(element, {
          signal: abandon.signal,
          origin: window.location.origin,
          host: { name: 'Kition', version: __APP_VERSION__ },
          ...(files ? { files: files.option } : {}),
          document: { path, name: path.split('/').pop() ?? path, bytes: fromPreview ? new ArrayBuffer(0) : bytes, version: stamp, lend: lend ?? undefined, ...(detached ? {} : openingView(path)), ...(readOnly ? { readOnly: true } : {}), comments },
          theme,
          // The language now; a later switch reaches the open kit through `setLocale`, not a new mount.
          locale: getCurrentLocale(),
          shortcuts: HOST_SHORTCUTS,
          resources: resolveKitResourcesURL(),
          ui: personal.ui,
          capabilitySets: KITION_CAPABILITY_SETS,
          handlers: {
            revealExport,
            services: preview
              ? kitAssetServices({ readOnly: true })
              : {
                  'file.saveAs': saveAs.service,
                  ...kitFileServices(detached ? undefined : latest.current.fileActions, () => latest.current.fileActions),
                  ...kitAssetServices({ readOnly, sendCopy: detached ? undefined : kitSendCopy({ path, kitId: kit.kitId, t: () => latest.current.t, links: () => kitLinkPaths(path), beforePacking: async () => { if (state.dirty && mounted) await mounted.save() } }) }),
                },
            ...fileHandlers({ path, kitId: kit.kitId, made, readOnly, exports, saveAs, firstSave, pick: picker.pick, notSaved: () => latest.current.t('kitEditor.untitledNotSaved'), saving: () => ({ dirty: state.dirty, lastBy, agentSaving: agentSaves.claimWrite() }), saved: saves.saved }),
            pick: async ({ accept }) => ({ path: await pickWorkspaceFile(path, accept) }),
            // Files the kit links where they are (`links/pick`): not for a preview or a read-only
            // document, whose kit cannot store the link (UI-N4).
            pickLinks: preview || readOnly ? undefined : (params) => pickLinkedFiles(picker.pick, path, params),
            // The KDM state the kit keeps next to its file (a PSD's), in the document store.
            kdmStateRead: async ({ path: wanted }) => {
              const checked = documentPath(wanted, path)
              if (made) return null
              const kdmState = fromPreview
              fromPreview = null
              return kdmState ?? readKitKdmState(checked, kit.kitId, held)
            },
            ...history,
            kdmStateWrite: saves.kdmStateWrite,
            openAgent: !detached && latest.current.onOpenAgent ? () => latest.current.onOpenAgent?.() : undefined,
            // What the person hides or arranges for themselves is kept once per kit; a past version offers none of it.
            ...(preview ? {} : { ...linkHandlers(latest, detached ? undefined : { path, exports }), customize: personal.customize }),
            changed: (next) => {
              // A host feature's change (`system`) is not the person's: it counts with the agent's here.
              const agentEdit = next.by !== 'person'
              state = { dirty: next.dirty, revision: next.revision }
              lastBy = agentEdit ? 'agent' : 'person'
              // Typing in the kit's frame reaches no key listener of this window.
              if (!agentEdit) noteProactiveInput()
              if (!next.dirty) firstSave.kitSaved()
              if (!detached) reportBridgeChange({ path, revision: next.revision, by: agentEdit ? 'agent' : 'person' })
            },
            notify: showKitNotice,
            fonts: COMPUTER_FONTS,
            draftChanged: (info) => setKitDraft(path, info),
            // The workspace files the document links (KitLinks LK4), packed with a copy it sends.
            linksChanged: preview || detached ? undefined : (links) => setKitLinks(path, links),
            ...kitionRequests(!preview && !readOnly, preview ? null : { kitId: kit.kitId, files: files?.option.manifest ?? null, path, saves: !readOnly && !made, pick: picker.pick }),
            ...schema?.handlers,
            shortcut: relayShortcut,
          },
        })
        if (closed) {
          mounted.close()
          return
        }
        if (!detached && mounted.capabilities.includes('model')) {
          await registerPackageSchema(kit.kitId, kit.dir)
          if (closed) return
        }
        if (preview && !fileStamp) console.warn('[kit] could not show the version: the file has no stamp')
        // Each later switch of Kition's theme (UI-H6), and what the person chose in the kit's other editors, reach the open kit until this run is cleaned up.
        for (const stop of [watchKitionTheme(theme, (next) => mounted?.setTheme(next)), personal.follow(mounted)]) abandon.signal.addEventListener('abort', stop, { once: true })
        const editor = mounted
        saveAsMenu.current = () => saveAs.menu(editor)
        if (detached) {
          const opened = mounted
          if (made) withdraw = registerUntitledSave(made.id, async () => (await opened.save()).saved, () => state.dirty)
          setConnection(mounted)
          return
        }
        // The agent reads the document without the editor state the kit's manifest declares, as
        // on the headless path (Kit UI protocol `ai/inspect`, platform K23).
        const editorState = kitEditorState(kit.dir)
        const withdrawEditor = registerBridgeEditor({
          path,
          kitId: kit.kitId,
          revision: () => state.revision,
          // Comments the store refused are edits not saved, though the file is.
          dirty: () => state.dirty || conflict.standing(),
          inspect: async (options) => agentInspect(await mounted!.ai.inspect(options), await editorState) as never,
          commands: async (query) => (await mounted!.ai.commands(query)) as never,
          // A run that saves is the agent's save, whenever the kit reports its edits.
          run: async (steps, save, options) => (await agentSaves.run(() => mounted!.ai.run(steps, save, options), save)) as never,
          preview: async (maxSize, options) => (await mounted!.ai.preview(maxSize, options)).png,
          // The agent's drafts (Kit UI protocol section 7d): it may ask for review or take one back.
          draft: mounted.capabilities.includes('draft') ? { ready: () => mounted!.draft.ready(), reopen: () => mounted!.draft.reopen() } : undefined,
          model: bridgeModel(mounted, kit.kitId),
          ...bridgeReads(mounted, kit.kitId),
          save: readOnly ? undefined : (by) => agentSaves.run(async () => (await mounted!.save()).saved && (by === 'agent' || !conflict.standing()), by === 'agent'),
          // The checkpoint's save is the agent's only once it saves (not while it looks up the newest checkpoint).
          beforeAgentWrite: readOnly ? undefined : () => checkpointBeforeAgentWrite(path, editor, () => agentSaves.run(() => editor.save())),
        })
        const withdrawTest = registerKitTestFrame(path, mounted)
        const withdrawConnection = registerKitConnection({ path, kitId: kit.kitId, connection: mounted, readOnly })
        const stopFileChanges = followKitFileChanges(path, mounted, KITION_KIT_HOST.stamp)
        withdraw = () => {
          stopFileChanges()
          forgetKitLinks(path)
          // A draft lives in its kit's page: it goes when the kit closes.
          setKitDraft(path, { state: 'none', revision: null })
          schema?.detach()
          withdrawEditor()
          withdrawTest()
          withdrawConnection()
        }
        setConnection(mounted)
      } catch (error) {
        if (!closed) setFailure(error instanceof Error ? error.message : String(error))
      }
    }
    // The kit announces itself when it loads (Kit UI protocol section 1), so this need not
    // wait for the frame's load event, which may already have fired.
    void start()
    return () => {
      closed = true
      abandon.abort()
      saveAsMenu.current = null
      withdraw?.()
      mounted?.close()
      void files?.end()
      setConnection(null)
    }
  }, [kit.kitId, kit.dir, path, readOnly, reopened, preview, detached, untitledId, picker.pick, conflict])

  useSaveAsMenu(saveAsMenu, active && !preview ? connection : null)

  useEffect(() => connection?.setLocale(i18n.language), [connection, i18n.language])
  useDesktopPaste(frame, reopened)
  useKitAppShortcuts(frame, reopened, kit.kitId, connection)

  // Kition asked the open editor to show somewhere else (`document/reveal`).
  useKitReveal(path, detached ? null : connection)

  useEffect(() => {
    if (!active || !connection || preview) return
    connection.focus()
    if (!untitledId) markKitDocumentShown(path)
    noteProactiveMoment({ type: 'editorOpened' })
  }, [active, connection, path, preview, untitledId])

  return (
    <div className="kit-frame relative flex h-full min-h-0 flex-col" data-path={path} data-active={active ? 'true' : undefined} data-ready={connection ? 'true' : undefined} data-testid={preview ? 'kit-frame-preview' : 'kit-frame'}>
      {detached ? null : <DocumentSchemaBanner path={path} kitName={kitName} kitVersion={kitVersion} />}
      <DocumentDataConflictBanner conflict={conflict} onReload={reopen} />
      <KitDraftControls connection={connection} kitId={kit.kitId} path={path} active={active} />
      <iframe key={reopened} ref={frame} src={src} title={path} className="min-h-0 w-full flex-1 border-0" allow="fullscreen; clipboard-read; clipboard-write; microphone" data-testid="kit-frame-window" />
      {failure ? (
        <KitOpenFailureCover path={path} kitName={kitName} failure={failure} onRetry={reopen} refused={refused} />
      ) : connection ? null : <KitOpening label={t('kitEditor.opening')} />}
      {openUrl.dialog}
      {picker.dialog}
    </div>
  )
}
