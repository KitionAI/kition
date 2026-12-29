import i18next from 'i18next'
import { endKitFileSession, grantKitFile, openKitFileSession, writeKitFileChunk } from '@/api/kits'
import { WORKSPACE_RELOAD_EVENT } from '@/api/invalidation'
import { getDesktopBridge } from '@/services/desktopClient/bridge'
import { listWorkspaceDocuments, type WorkspaceDocumentTreeItem } from '@/services/desktop'
import { hasSpaceAround } from '@/services/workspaceFiles'
import { FILE_ERROR_REASONS, KitRpcError, type KitFileErrorReason, type KitFilesPickParams } from '@kition/sdk/protocol'
import { fileError, type KitFileEntry, type KitFilesManifest, type KitFilesOptions, type KitFilesStorage } from '@kition/sdk/host'
import { openWithUnsavedEdits } from './kitBridge'
import { kitionPrint } from './kitionPrint'
import { readKitFile, stampKitFile } from './kitionHost'
import { chosenPlaceToken, writeChosenPlace } from './pickWorkspaceFile'
import { openUntitledDocument } from './untitledDocuments'

/** The largest chunk one `files/write` request carries to the runtime (it takes 64 MiB). */
const CHUNK_BYTES = 32 << 20

/** How long one listing of the workspace answers `stat` and `list`: the requests of one pick or create. */
const LISTING_MS = 1000

/** A workspace path a kit may reach (H3, LR2, FA8): relative, no `..`, no hidden segment such as `.kition/`. */
export function visiblePath(ref: string) {
  const parts = ref.split('/')
  return Boolean(ref) && !ref.includes('\\') && parts.every((part) => part !== '' && part !== '..' && !part.startsWith('.'))
}

async function revealWorkspaceFile(ref: string) {
  if (!visiblePath(ref)) return false
  const reveal = getDesktopBridge()?.RevealWorkspaceFolder
  return reveal ? (await reveal({ path: ref }).catch(() => null)) === '' : false
}

/** The path form of files/reveal is limited to successful host/write exports of this frame. */
export function kitionExportReveal(exports: ReadonlySet<string>) {
  if (!getDesktopBridge()?.RevealWorkspaceFolder) return undefined
  return (path: string) => {
    if (!exports.has(path)) throw fileError('file-not-granted', 'this session did not export that file')
    return revealWorkspaceFile(path)
  }
}

const parentOf = (path: string) => path.split('/').slice(0, -1).join('/')
const join = (folder: string, name: string) => (folder ? `${folder}/${name}` : name)

/** The runtime's reason for a refusal, as it names it. */
function refusalReason(error: unknown) {
  return (error as { response?: { data?: { data?: { reason?: unknown } } } })?.response?.data?.data?.reason
}

/** The runtime's refusal as the KitFiles reason the kit sees; `io-error` for anything else (no path in the message). */
function refusal(error: unknown) {
  const reason = refusalReason(error)
  const known = typeof reason === 'string' && (FILE_ERROR_REASONS as readonly string[]).includes(reason)
  return fileError(known ? (reason as KitFileErrorReason) : 'io-error', known ? `the host refused the file (${reason})` : 'the host could not reach the file')
}

type Listing = { files: Map<string, WorkspaceDocumentTreeItem>; folders: Set<string> }

function indexTree(items: WorkspaceDocumentTreeItem[], listing: Listing = { files: new Map(), folders: new Set() }) {
  for (const item of items) {
    if (!visiblePath(item.path)) continue
    if (item.type === 'folder') {
      listing.folders.add(item.path)
      indexTree(item.children ?? [], listing)
    } else {
      listing.files.set(item.path, item)
    }
  }
  return listing
}

/**
 * What `files/openDocument` opens (KitFiles 1.2 FA19): the kit's bytes, or a file of the storage.
 * The same shape as `@kition/sdk/host`'s `KitOpenedDocument`, which `KitFilesOptions.openDocument`
 * takes from the SDK release that serves the request.
 */
export type KitionOpenedDocument = ({ bytes: Uint8Array; name: string; mime?: string } | { ref: string; name: string }) & { placement: 'tab' | 'window'; gesture: boolean }

/**
 * `files/openDocument` in Kition (FA19): bytes open as a new, unsaved document in a new tab, in the
 * kit that opens their extension (`untitledDocuments.ts`), and a workspace file a handle names in
 * its tab. Kition opens documents in tabs, whatever `placement` says: a window of Kition is a whole
 * workspace. Its tabs need no browser gesture, so a lapsed one changes nothing. A place outside the
 * workspace the person saved to is not Kition's to open.
 */
export async function openKitDocument(document: KitionOpenedDocument) {
  if ('bytes' in document) return openUntitledDocument(document)
  if (!visiblePath(document.ref)) return false
  window.dispatchEvent(new CustomEvent('kition:workspace:open-path', { detail: { path: document.ref } }))
  return true
}

/**
 * Kition's workspace as a kit's file storage (KitFiles 1.2, `files/*`), for the kit editing
 * `document` (`null` for a document not saved yet: new files go to the workspace's root):
 * workspace paths are its references, which never reach the kit. A place outside the workspace the
 * person chose in the system's save dialog is a chosen-place reference (`chosenPlaceRef`), written
 * once through the desktop shell. Reads go through the
 * kit file service, which serves no hidden path (LR2); writes go through a runtime grant session
 * bound to this kit and document, so a new file never replaces one (H5) and a replacement commits
 * only over the version the kit read (FA9). The session opens with the first write; `end` closes it.
 */
function kitionFilesStorage({ kit, document, manifest, readOnly }: { kit: string; document: string | null; manifest: KitFilesManifest; readOnly: boolean }) {
  let session: Promise<string> | null = null
  // Chosen places written, and the version each answered.
  const forget = getDesktopBridge()?.ForgetChosenFiles
  let ended = false
  const chosenWritten = new Map<string, string>()
  let listing: { at: number; value: Promise<Listing> } | null = null

  const workspace = () => {
    if (!listing || Date.now() - listing.at > LISTING_MS) {
      listing = { at: Date.now(), value: listWorkspaceDocuments().then((answer) => indexTree(answer.items ?? [])) }
    }
    return listing.value
  }
  const grants = () => {
    session ??= openKitFileSession({ kit, ...(document ? { document } : {}), files: manifest, readOnly })
    return session
  }
  /** A handle on the file `path`, in this editor's session. */
  const grant = async (path: string, right: 'create' | 'write') => {
    const opened = session
    const ask = async () => {
      const id = await grants()
      return { id, ...(await grantKitFile({ session: id, path, kind: 'file', rights: [right], flow: 'pick' })) }
    }
    try {
      return await ask()
    } catch (error) {
      // The window's runtime started anew since the session was opened, and knows none of before.
      if (!opened || refusalReason(error) !== 'file-not-granted') throw error
      if (session === opened) session = null
      return ask()
    }
  }

  const storage: KitFilesStorage = {
    stat: async (ref) => {
      if (chosenPlaceToken(ref)) {
        const written = chosenWritten.get(ref)
        return written === undefined ? null : { kind: 'file', version: written }
      }
      if (!visiblePath(ref)) return null
      const { files, folders } = await workspace()
      if (folders.has(ref)) return { kind: 'folder', version: null }
      const version = await stampKitFile(ref)
      if (version === null) return null
      const entry: KitFileEntry = { kind: 'file', version }
      const size = files.get(ref)?.size
      return size === undefined ? entry : { ...entry, size }
    },
    read: async (ref, offset, length) => {
      if (!visiblePath(ref)) throw fileError('file-not-granted', 'this file is not available to the kit')
      const { bytes, stamp } = await readKitFile(ref)
      const end = length === undefined ? bytes.byteLength : Math.min(bytes.byteLength, offset + length)
      return { bytes: bytes.slice(Math.min(offset, bytes.byteLength), end), version: stamp ?? '', size: bytes.byteLength }
    },
    list: async (folder) => {
      const { files, folders } = await workspace()
      return [...folders, ...files.keys()].filter((path) => parentOf(path) === folder).sort()
    },
    child: (folder, name) => join(folder ?? (document ? parentOf(document) : ''), name),
    unsaved: (ref) => openWithUnsavedEdits(ref),
    commit: async (ref, bytes, mode) => {
      const token = chosenPlaceToken(ref)
      if (token) {
        if (mode.mode !== 'create' || chosenWritten.has(ref)) throw fileError('already-committed', 'this place was written already')
        try {
          await writeChosenPlace(token, bytes, Boolean(forget))
          if (ended) await forget?.([token])
        } catch {
          throw fileError('io-error', 'the host could not write the file')
        }
        const version = `chosen-${Date.now()}`
        chosenWritten.set(ref, version)
        return { version }
      }
      if (!visiblePath(ref)) throw fileError('not-allowed', 'this file is not available to the kit')
      // The grant would be on the neighbour. The name alone: a kit is told no path.
      if (hasSpaceAround(ref)) throw fileError('not-allowed', i18next.t('kitHost.spaceAroundName', { ns: 'workspace', name: ref.split('/').find(hasSpaceAround) }))
      let id: string
      let handle: string
      let expected: string | null = null
      try {
        const granted = await grant(ref, mode.mode === 'create' ? 'create' : 'write')
        id = granted.id
        handle = granted.handle
        // The kit replaces the version it read from the kit file service (or the one its last
        // write answered); the runtime commits over its own stamp of the same file, taken with the
        // grant. Checked after the grant, so a change in between is a conflict too.
        if (mode.mode === 'replace') {
          expected = granted.version ?? ''
          if (mode.expected !== expected && mode.expected !== (await stampKitFile(ref))) throw fileError('conflict', 'the file changed since the version the kit read')
        }
      } catch (error) {
        throw error instanceof KitRpcError ? error : refusal(error)
      }
      let version = ''
      try {
        // Staged in chunks; the last one (the only one for a small file) commits.
        let offset = 0
        for (;;) {
          const end = Math.min(bytes.byteLength, offset + CHUNK_BYTES)
          const final = end === bytes.byteLength
          const answer = await writeKitFileChunk(id, handle, bytes.subarray(offset, end), {
            offset,
            final,
            ...(final && expected !== null ? { expected } : {}),
          })
          if (final) {
            version = answer.version ?? ''
            break
          }
          offset = end
        }
      } catch (error) {
        throw refusal(error)
      }
      listing = null
      // A new file is one the tree does not list yet, and the watcher reports no write of Kition's own.
      if (mode.mode === 'create') window.dispatchEvent(new CustomEvent(WORKSPACE_RELOAD_EVENT, { detail: { treeOnly: true } }))
      return { version }
    },
  }

  return {
    storage,
    /** Ends the runtime grant session, if one was opened: its handles expire. */
    end: async () => {
      ended = true
      const tokens = [...chosenWritten.keys()].map(chosenPlaceToken).filter((token): token is string => token !== null)
      if (tokens.length) await forget?.(tokens)
      chosenWritten.clear()
      const opened = session
      session = null
      if (opened) await opened.then(endKitFileSession).catch(() => undefined)
    },
  }
}

/** The `files` lists of the kit's manifest (K15), from its package's `kit.json`; none when it declares none. */
async function kitFilesManifest(dir: string): Promise<KitFilesManifest | null> {
  const response = await fetch(`/kits/${dir}/kit.json`, { cache: 'no-store' }).catch(() => null)
  if (!response?.ok) return null
  const manifest = (await response.json().catch(() => null)) as { files?: KitFilesManifest } | null
  return manifest?.files && typeof manifest.files === 'object' ? manifest.files : null
}

/**
 * `mountKit`'s `files` option for the kit in package `dir` editing `document` (`null` before its
 * first save), when its manifest asks for files (none otherwise): the workspace as its storage,
 * `pick` as its picker, Kition's printing for a kit that may print, and new documents opened in
 * tabs (`files/openDocument`, capability `files-open`). `end` closes the grant session.
 */
export async function kitionFilesOption({ kit, dir, document, readOnly, pick, revealExport, principal }: { revealExport?: (path: string) => Promise<boolean>; principal: string; kit: string; dir: string; document: string | null; readOnly: boolean; pick: (params: KitFilesPickParams) => Promise<string[]> }) {
  const manifest = await kitFilesManifest(dir)
  if (!manifest) return null
  const { storage, end } = kitionFilesStorage({ kit, document, manifest, readOnly })
  const print = manifest.print ? kitionPrint() : undefined
  const reveal: KitFilesOptions['reveal'] = revealExport && (async (target) => {
    if ('path' in target) return revealExport(target.path)
    const token = chosenPlaceToken(target.ref)
    if (token) return (await getDesktopBridge()?.RevealChosenFile?.(token)) ?? false
    return revealWorkspaceFile(target.ref)
  })
  const option: KitFilesOptions = { storage, kit, principal, manifest, reveal, pick, openDocument: openKitDocument, ...(print ? { print } : {}) }
  return { option, end }
}
