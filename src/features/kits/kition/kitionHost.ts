import { writeKitFile } from '@/api/kits'
import { bindDocumentId, recognizeDocumentId } from '@/lib/documentIndex'
import { isDocumentStoreDamaged, readDocumentComments, readDocumentIndex, readDocumentStore, uint8ArrayToBase64, writeDocumentStore, type DocumentCheckpointInput, type KitKdmStateMeta } from '@/services/desktop'
import { resolveKitFilesRootURL, resolveKitFileURL, resolveWorkspaceFileURL } from '@/services/workspaceFiles'
import { stampFromHeaders, type KitHost } from '../engine/kitHost'
import type { KdmStateAndComments, KitCheckpoint, KitionComments, WrittenKdmState } from '@kition/sdk/host'
import type { StoredCommentsOnly } from '@kition/sdk/protocol'
import { saveFailureText } from './kitFailures'
import { runtimeFetch } from '@/services/runtimeAuth'

/**
 * Whether the app's own page answered instead of the runtime's file service: the web preview runs
 * no runtime, and its server answers any path with the app.
 */
function answeredWithTheApp(response: Response, url: string, path: string) {
  const sameOrigin = typeof window !== 'undefined' && new URL(response.url || url, window.location.href).origin === window.location.origin
  return sameOrigin && /text\/html/i.test(response.headers.get('content-type') ?? '') && !/\.html?$/i.test(path)
}

async function readFile(url: string, path: string) {
  const response = await runtimeFetch(url, { cache: 'no-store' })
  if (!response.ok) throw new Error(`could not read ${path} (${response.status})`)
  if (answeredWithTheApp(response, url, path)) throw new Error("Kits read files through Kition's runtime, which the web preview does not run.")
  return { bytes: await response.arrayBuffer(), stamp: stampFromHeaders(response.headers) }
}

async function stampFile(url: string) {
  const response = await runtimeFetch(url, { method: 'HEAD', cache: 'no-store' })
  return response.ok ? stampFromHeaders(response.headers) : null
}

/**
 * Kition's workspace as a kit host: files over the loopback API, new files through
 * `PUT /v1/kits/files`. Kition reads its own files, and the documents it opens in kits, through
 * the workspace file service; kits' engines read the files their documents name (lent files)
 * through the kit file service, which never serves hidden paths or `.kition/` (rule LR2).
 */
export const KITION_KIT_HOST: KitHost = {
  read: (path) => readFile(resolveWorkspaceFileURL(path), path),
  stamp: (path) => stampFile(resolveWorkspaceFileURL(path)),
  // A failed write tells the kit why in plain words (the system's error goes to the console).
  write: async (path, bytes) => {
    try {
      await writeKitFile(path, bytes)
    } catch (error) {
      throw new Error(saveFailureText(error))
    }
  },
  // The kit file server answers ranged reads; workers need an absolute URL. The root is signed
  // for the kit file service only (a kit is never given the API token).
  lend: (path) => {
    const root = new URL(resolveKitFilesRootURL(), window.location.href).href
    return { root, folder: path.split('/').filter(Boolean).slice(0, -1).join('/') }
  },
}

/** A workspace file a kit reads (`host/read`), through the kit file service (rule LR2). */
export const readKitFile = (path: string) => readFile(resolveKitFileURL(path), path)

/** The stamp of a workspace file a kit asks after (`host/stamp`), through the kit file service (rule LR2). */
export const stampKitFile = (path: string) => stampFile(resolveKitFileURL(path))

/** A copy of `bytes` in an ArrayBuffer of its own, as the Kit UI protocol carries binary data. */
function buffer(bytes: Uint8Array): ArrayBuffer {
  return bytes.slice().buffer as ArrayBuffer
}

/**
 * What `host/kdmStateRead` answers: the stored KDM state with its comments part, or the comments part alone when
 * there is no KDM state the kit can take (another kit's, or none stored) but the document has comments; the editor
 * then opens from the file and reconciles them from the part.
 */
export type KitKdmStateRead = KdmStateAndComments | StoredCommentsOnly

/**
 * The KDM state `kitId`'s editor keeps for the workspace file at `path` (Kit UI protocol capability `kdm-state`), from
 * the document store (`.kition/data/`), or `null`. The document store's index names it, so it follows the file's
 * renames and moves; a file renamed or moved outside Kition is recognised by its content (`recognizeDocumentId`). It is
 * handed over whatever the file's stamp (UI-R1): the kit opens the file with it and records a file that differs as one
 * change. The host never reads the snapshot's bytes. The comments part stored with it comes
 * along as `comments` (UI-R8); a stored part that does not read fails the read instead of being dropped. A stored
 * state this kit cannot take (another kit's, or one without blobs) still hands over the comments part alone, so the
 * document's comments are never lost to a kit that opens it next. So does a stored state that does not read
 * (document-data standard D5: the kit opens from the file and the part); its save then says the data is damaged.
 */
export async function readKitKdmState(path: string, kitId: string): Promise<KitKdmStateRead | null> {
  const fileId = (await readDocumentIndex()).entries[path] ?? (await recognizeDocumentId(path))
  if (!fileId) return null
  let entry: Awaited<ReturnType<typeof readDocumentStore>>
  try {
    entry = await readDocumentStore(fileId)
  } catch (error) {
    if (!isDocumentStoreDamaged(error)) throw error
    const comments = await readDocumentComments(fileId)
    if (!comments) throw error
    console.warn(`[kition] the stored KDM state of ${path} does not read; it opens from the file with its comments`, error)
    return { comments }
  }
  // No KDM state stored, but maybe a comments part stored alone (standard D5: a document made from a template whose
  // comments were kept).
  if (!entry) {
    const comments = await readDocumentComments(fileId)
    return comments ? { comments } : null
  }
  const meta = entry.meta
  if (!entry.blobs || meta?.kit !== kitId || meta.fileId !== fileId || typeof meta.fileStamp !== 'string') return entry.comments ? { comments: entry.comments } : null
  const kdmState: KdmStateAndComments = { snapshot: buffer(entry.snapshot), blobs: buffer(entry.blobs), fileStamp: meta.fileStamp }
  if (entry.comments) kdmState.comments = entry.comments
  return kdmState
}

/** The comments part stored for `fileId`: with its KDM state, or alone when no state is stored; `null` for none. */
async function storedComments(fileId: string): Promise<KitionComments | null> {
  const entry = await readDocumentStore(fileId)
  return entry ? (entry.comments ?? null) : readDocumentComments(fileId)
}

/**
 * Stores the KDM state `kitId`'s editor saved with the workspace file at `path`, under the file's identity: the snapshot
 * whole, as opaque bytes, with `kdmState.version`, the version it holds (UI-R6), which the store compares as bytes (a
 * write at the newest checkpoint's version answers that checkpoint). `checkpoint` records the save in the history,
 * keeping this snapshot, and the answer names it as a kit sees it (`host/kdmStateWrite`). `kdmState.comments` is the
 * comments part, committed with the state (a save's and a commenter's write alike, UI-R7, UI-R8); `null` deletes the
 * stored part, and a write that leaves it out (a kit that did not read the part) keeps the stored one.
 */
export async function writeKitKdmState(path: string, kitId: string, kdmState: WrittenKdmState & { comments?: KitionComments | null }, options: { checkpoint?: DocumentCheckpointInput } = {}): Promise<{ checkpoint?: KitCheckpoint }> {
  const fileId = await bindDocumentId(path, () => crypto.randomUUID())
  const meta: KitKdmStateMeta = { fileId, kit: kitId, path, fileStamp: kdmState.fileStamp }
  const comments = kdmState.comments !== undefined ? kdmState.comments : await storedComments(fileId)
  const written = await writeDocumentStore(
    fileId,
    {
      meta,
      snapshot: new Uint8Array(kdmState.snapshot),
      version: uint8ArrayToBase64(new Uint8Array(kdmState.version)),
      blobs: new Uint8Array(kdmState.blobs),
      comments,
    },
    options.checkpoint ? { checkpoint: options.checkpoint } : {},
  )
  return written.checkpoint ? { checkpoint: written.checkpoint } : {}
}
