/**
 * The document data kit editors keep for their files (`.kition/data/` in the workspace), under the file id the index
 * gives each file: each document's last written snapshot (opaque bytes), the version it holds and its blobs, its
 * checkpoints on this device, and the index from workspace paths to file ids. The desktop shell keeps it on disk,
 * written by one Kition at a time (the store lock). The browser preview (no desktop bridge) keeps no document data: the
 * snapshots and the index live in the page's memory until it closes, and kits are told so (`keepsDocumentData`,
 * document-data standard D18). The comments part (`comments.json`, Kit UI protocol UI-R8) is stored with the snapshot,
 * in one commit.
 */
import {
  type CarriedBytes,
  type DocumentCheckpointInput,
  type DocumentIndexPayload,
  type DocumentStateDiff,
  type DocumentStorePayload,
  type DocumentStoreStatus,
  type DocumentStoreWriteRequest,
  type DocumentStoreWritten,
  type KitCheckpointQuery,
  type KitKdmStateMeta,
  getDesktopBridge,
} from './bridge'
import { parseKitionComments, type KitCheckpoint, type KitionComments } from '@kition/sdk/protocol'
import { normalizeWorkspaceDocumentPath } from './workspaceDocuments'
import { uint8ArrayToBase64 } from './base64'
import { takeDownload, withCarriedBytes } from './transfers'

export type { DocumentCheckpointInput, DocumentObjectChange, DocumentStateDiff, DocumentStoreStatus, DocumentStoreWritten, KitKdmStateMeta } from './bridge'

/** The error a guarded index write fails with when another writer changed the index since it was read. */
export const DOCUMENT_INDEX_CONFLICT = 'DOCUMENT_INDEX_CONFLICT'
/** The error every store write fails with in a Kition that does not hold the store lock. */
export const DOCUMENT_STORE_READ_ONLY = 'DOCUMENT_STORE_READ_ONLY'
/** The error a read fails with when what the store holds does not read (the desktop shell's `ENTRY_DAMAGED`). */
const DOCUMENT_STORE_DAMAGED = 'DOCUMENT_STORE_DAMAGED'
/** The error a write fails with over data committed since the generation it names. */
const DOCUMENT_DATA_CONFLICT = 'DOCUMENT_DATA_CONFLICT'
/** The generation of a document the store holds nothing of. */
export const NOTHING_STORED = 0
const WORKSPACE_CHANGED = 'DESIGN_WORKSPACE_CHANGED'
const BROWSER_WORKSPACE_ROOT = 'browser-local-workspace'
/** What a kit's KDM state write fails with in the browser preview, which keeps document data for the session only. */
export const DOCUMENT_DATA_NOT_KEPT = 'DOCUMENT_DATA_NOT_KEPT'
const DOCUMENT_ID_PATTERN = /^[A-Za-z0-9][A-Za-z0-9:_-]{0,127}$/

/**
 * A stored KDM state: the snapshot as the kit wrote it, the version it holds (base64), its blob bundle, and the
 * comments part written with it (absent: the document has none).
 */
export type DocumentStoreEntry = {
  meta: KitKdmStateMeta
  snapshot: Uint8Array
  version: string
  blobs?: Uint8Array
  comments?: KitionComments | null
  /** The generation of the data read: what a write over it names (`expectedGeneration`). */
  generation?: number
}

/** `expectedRoot` refuses the call when the workspace has switched to another folder meanwhile. */
export type DocumentStoreOptions = {
  expectedRoot?: string
}

/** What to record in the history with a write. */
export type DocumentStoreWriteOptions = DocumentStoreOptions & {
  checkpoint?: DocumentCheckpointInput
  /**
   * The generation of the data the writer read (`NOTHING_STORED`: there was none). The write is refused
   * (`isDocumentDataConflict`) when other data was committed since, and its answer names the next one.
   */
  expectedGeneration?: number
}

export type DocumentIndex = DocumentIndexPayload

export function isValidDocumentId(fileId: string) {
  return typeof fileId === 'string' && DOCUMENT_ID_PATTERN.test(fileId)
}

function errorText(error: unknown) {
  return String((error as { message?: unknown } | null)?.message ?? error ?? '')
}

export function isDocumentIndexConflict(error: unknown) {
  return errorText(error).includes(DOCUMENT_INDEX_CONFLICT)
}

/** The document's data was committed by another writer since the generation a write named. */
export function isDocumentDataConflict(error: unknown) {
  return errorText(error).includes(DOCUMENT_DATA_CONFLICT)
}

/** Another Kition writes this workspace's store (see `documentStoreStatus`). */
export function isDocumentStoreReadOnly(error: unknown) {
  return errorText(error).includes(DOCUMENT_STORE_READ_ONLY)
}

function checkDocumentId(fileId: string) {
  if (!isValidDocumentId(fileId)) throw new Error('invalid document id')
}

function checkMeta(fileId: string, meta: KitKdmStateMeta) {
  if (!meta || typeof meta !== 'object' || meta.fileId !== fileId) throw new Error('document store meta names another document')
}

function isIndexPath(path: string) {
  return typeof path === 'string'
    && path !== ''
    && normalizeWorkspaceDocumentPath(path) === path
    && !path.split('/').some((part) => part === '.' || part === '..')
}

function checkIndexEntries(entries: Record<string, string>) {
  for (const [path, fileId] of Object.entries(entries)) {
    if (!isIndexPath(path)) throw new Error('invalid document path in the document index')
    checkDocumentId(fileId)
  }
}

function rootRequest(options?: DocumentStoreOptions) {
  return options?.expectedRoot ? { expected_root: options.expectedRoot } : {}
}

/** Decodes strict base64; throws when `text` is not base64. */
function base64ToBytes(text: string, what = 'snapshot'): Uint8Array {
  if (typeof text !== 'string' || !/^[A-Za-z0-9+/]*={0,2}$/.test(text) || text.length % 4 !== 0) {
    throw new Error(`document store ${what} is not base64`)
  }
  const binary = atob(text)
  const bytes = new Uint8Array(binary.length)
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index)
  return bytes
}

/** The bytes an answer carries as `name`: in it, or taken beside it; `undefined` for none. */
async function bytesOf<Name extends string>(answer: CarriedBytes<Name>, name: Name): Promise<Uint8Array | undefined> {
  const { [`${name}_base64`]: text, [`${name}_download`]: token } = answer as Record<string, string | undefined>
  if (typeof token === 'string') return new Uint8Array(await takeDownload(token))
  return typeof text === 'string' ? base64ToBytes(text, name) : undefined
}

async function toEntry(payload: DocumentStorePayload | null | undefined): Promise<DocumentStoreEntry | null> {
  if (!payload) return null
  const [snapshot, blobs] = await Promise.all([bytesOf(payload, 'snapshot'), bytesOf(payload, 'blobs')])
  if (!snapshot) throw new Error('document store snapshot is missing')
  const entry: DocumentStoreEntry = { meta: payload.meta, snapshot, version: typeof payload.version === 'string' ? payload.version : '' }
  if (blobs) entry.blobs = blobs
  if (typeof payload.comments_json === 'string') entry.comments = commentsPart(payload.comments_json)
  if (typeof payload.generation === 'number') entry.generation = payload.generation
  return entry
}

/**
 * The stored comments part, checked as the kit's host checks a written one (`parseKitionComments`). One that does not
 * check is an error, never "no comments": it may be the only copy of the document's comments, and a kit that opened
 * without it would save over it.
 */
function commentsPart(text: string): KitionComments {
  let value: unknown
  try {
    value = JSON.parse(text)
  } catch {
    value = null
  }
  const comments = parseKitionComments(value)
  if (!comments) throw new Error(`${DOCUMENT_STORE_DAMAGED}: the stored comments part does not read`)
  return comments
}

// --- Browser preview ------------------------------------------------------

/**
 * Without a desktop bridge (the browser preview) document data is kept for the session only, in this page's memory: a
 * document reopened before the page closes opens with its KDM state, and nothing is left after it. Kits are told
 * (`keepsDocumentData`).
 */
const session: { entries: Map<string, DocumentStorePayload>; index: DocumentIndex } = { entries: new Map(), index: { entries: {}, version: null } }

/** Whether the document data written here outlives the page: only the desktop shell keeps it. */
export function keepsDocumentData(): boolean {
  return Boolean(getDesktopBridge()?.WriteDocumentStore)
}

/** Forgets the session's document data (the browser preview's; for tests). */
export function forgetSessionDocumentData() {
  session.entries.clear()
  session.index = { entries: {}, version: null }
}

function checkBrowserRoot(options?: DocumentStoreOptions) {
  if (options?.expectedRoot && options.expectedRoot !== BROWSER_WORKSPACE_ROOT) throw new Error(WORKSPACE_CHANGED)
}

let sessionIndexWrites = 0

function nextSessionIndexVersion() {
  sessionIndexWrites += 1
  return `session-${sessionIndexWrites.toString(36)}`
}

// --- API ----------------------------------------------------------------

/** The stored KDM state of `fileId`, or `null` when there is none (or it is damaged, or of an older layout). */
export async function readDocumentStore(fileId: string, options?: DocumentStoreOptions): Promise<DocumentStoreEntry | null> {
  checkDocumentId(fileId)
  const bridge = getDesktopBridge()
  if (bridge?.ReadDocumentStore) {
    return toEntry(await bridge.ReadDocumentStore({ file_id: fileId, ...rootRequest(options) }))
  }
  checkBrowserRoot(options)
  return toEntry(session.entries.get(fileId))
}

/**
 * The comments part stored for `fileId`, read without its KDM state (document-data standard D5): for a document whose
 * stored state does not read (`DOCUMENT_STORE_DAMAGED`), so a kit opens it from the file and these comments, or one
 * that has a comments part stored alone and no state (`readDocumentStore` answers `null`). `null` for
 * none; a part that does not read fails. The browser preview's session data has no such damage: `null`.
 */
export async function readDocumentComments(fileId: string, options?: DocumentStoreOptions): Promise<KitionComments | null> {
  return (await readDocumentCommentsAt(fileId, options))?.comments ?? null
}

/** `readDocumentComments` with the generation of the data the part is of. */
export async function readDocumentCommentsAt(fileId: string, options?: DocumentStoreOptions): Promise<{ comments: KitionComments; generation?: number } | null> {
  checkDocumentId(fileId)
  const bridge = getDesktopBridge()
  if (!bridge?.ReadDocumentComments) return null
  const answer = await bridge.ReadDocumentComments({ file_id: fileId, ...rootRequest(options) })
  if (typeof answer?.comments_json !== 'string') return null
  return { comments: commentsPart(answer.comments_json), ...(typeof answer.generation === 'number' ? { generation: answer.generation } : {}) }
}

/** Whether `error` says the document store holds something that does not read (`DOCUMENT_STORE_DAMAGED`). */
export function isDocumentStoreDamaged(error: unknown): boolean {
  return String(error instanceof Error ? error.message : error).includes(DOCUMENT_STORE_DAMAGED)
}

/**
 * Replaces the KDM state of `fileId` whole: meta, snapshot, version, blobs, and the comments part land together or not
 * at all (an entry without `comments` deletes the stored part; one that does not check is refused, storing nothing);
 * with `checkpoint`, records a checkpoint keeping this snapshot in the same step (the threads are in the snapshot: a
 * restored checkpoint's comments are written back with the next save's part). Answers the stored version and the
 * checkpoint as a kit sees it. The browser preview keeps it for the session only, and no checkpoints.
 */
export async function writeDocumentStore(fileId: string, entry: DocumentStoreEntry, options?: DocumentStoreWriteOptions): Promise<DocumentStoreWritten> {
  checkDocumentId(fileId)
  checkMeta(fileId, entry.meta)
  const request: DocumentStoreWriteRequest = { file_id: fileId, meta: entry.meta, version: entry.version }
  if (entry.comments != null) {
    const comments = parseKitionComments(entry.comments)
    if (!comments) throw new Error('the comments part is not a kition-comments/1 part')
    request.comments_json = JSON.stringify(comments)
  }
  if (options?.checkpoint) request.checkpoint = { ...options.checkpoint }
  if (options?.expectedGeneration !== undefined) request.expected_generation = options.expectedGeneration
  const bridge = getDesktopBridge()
  const write = bridge?.WriteDocumentStore
  if (write) {
    const written = await withCarriedBytes(async (carry) => write({
      ...request,
      ...(await carry(entry.snapshot, 'snapshot_base64', 'snapshot_upload')),
      ...(entry.blobs ? await carry(entry.blobs, 'blobs_base64', 'blobs_upload') : {}),
      ...rootRequest(options),
    }))
    // Committed, and a step after it failed (the checkpoint, a cleanup): the write stands.
    if (written?.warning) console.warn(`[document store] ${written.warning}`)
    return written
  }
  checkBrowserRoot(options)
  const stored: DocumentStorePayload = {
    meta: request.meta,
    snapshot_base64: uint8ArrayToBase64(entry.snapshot),
    version: request.version,
    ...(entry.blobs ? { blobs_base64: uint8ArrayToBase64(entry.blobs) } : {}),
    ...(typeof request.comments_json === 'string' ? { comments_json: request.comments_json } : {}),
  }
  session.entries.set(fileId, stored)
  return { version: request.version }
}

/** The document's checkpoints on this device, newest first, as a kit sees them (none in the browser preview). */
export async function readDocumentHistory(fileId: string, options?: DocumentStoreOptions): Promise<KitCheckpoint[]> {
  checkDocumentId(fileId)
  const bridge = getDesktopBridge()
  if (bridge?.ReadDocumentHistory) return (await bridge.ReadDocumentHistory({ file_id: fileId, ...rootRequest(options) }))?.checkpoints ?? []
  return []
}

// --- Checkpoints and view state for kits (Kit UI protocol sections 7m, 7n) ----
// The desktop shell serves them; without it (the browser preview) a kit is not offered them.

/** Whether the desktop shell serves kits' checkpoints. */
export function servesKitCheckpoints(): boolean {
  const bridge = getDesktopBridge()
  return Boolean(bridge?.ListKitCheckpoints && bridge.FindKitCheckpoint && bridge.UpdateKitCheckpoint && bridge.DeleteKitCheckpoint && bridge.ReadKitCheckpoint)
}

/** Whether the desktop shell keeps kits' view state. */
export function servesViewState(): boolean {
  const bridge = getDesktopBridge()
  return Boolean(bridge?.ReadViewState && bridge.WriteViewState)
}

function kitBridge() {
  const bridge = getDesktopBridge()
  if (!bridge || !servesKitCheckpoints() || !servesViewState()) throw new Error('kit checkpoints and view state need the desktop shell')
  return bridge as Required<Pick<NonNullable<typeof bridge>, 'ListKitCheckpoints' | 'FindKitCheckpoint' | 'UpdateKitCheckpoint' | 'DeleteKitCheckpoint' | 'ReadKitCheckpoint' | 'ReadViewState' | 'WriteViewState'>>
}

/** One page of `fileId`'s checkpoints as a kit sees them, newest first; an unknown `before` fails with `DOCUMENT_CHECKPOINT_NOT_FOUND`. */
export async function listKitCheckpoints(fileId: string, query: KitCheckpointQuery, options?: DocumentStoreOptions): Promise<{ checkpoints: KitCheckpoint[]; more: boolean }> {
  checkDocumentId(fileId)
  const answer = await kitBridge().ListKitCheckpoints({ file_id: fileId, ...query, ...rootRequest(options) })
  return { checkpoints: answer?.checkpoints ?? [], more: answer?.more === true }
}

/** The checkpoint `id` of `fileId`, or `null`. */
export async function findKitCheckpoint(fileId: string, id: string, options?: DocumentStoreOptions): Promise<KitCheckpoint | null> {
  checkDocumentId(fileId)
  return (await kitBridge().FindKitCheckpoint({ file_id: fileId, id, ...rootRequest(options) })) ?? null
}

/** Renames the kit's checkpoint `id` (an absent field is kept, an empty one removed). */
export async function updateKitCheckpoint(fileId: string, id: string, edit: { label?: string; description?: string }, options?: DocumentStoreOptions): Promise<KitCheckpoint> {
  checkDocumentId(fileId)
  return (await kitBridge().UpdateKitCheckpoint({ file_id: fileId, id, ...edit, ...rootRequest(options) })).checkpoint
}

/** Deletes the kit's checkpoint `id`. */
export async function deleteKitCheckpoint(fileId: string, id: string, options?: DocumentStoreOptions): Promise<void> {
  checkDocumentId(fileId)
  await kitBridge().DeleteKitCheckpoint({ file_id: fileId, id, ...rootRequest(options) })
}

/** The checkpoint `id`, the snapshot it keeps, and the blobs the KDM state named then. */
export async function readKitCheckpoint(fileId: string, id: string, options?: DocumentStoreOptions): Promise<{ checkpoint: KitCheckpoint; snapshot: Uint8Array; blobs: Uint8Array }> {
  checkDocumentId(fileId)
  const answer = await kitBridge().ReadKitCheckpoint({ file_id: fileId, id, ...rootRequest(options) })
  const [snapshot, blobs] = await Promise.all([bytesOf(answer, 'snapshot'), bytesOf(answer, 'blobs')])
  return { checkpoint: answer.checkpoint, snapshot: snapshot ?? new Uint8Array(), blobs: blobs ?? new Uint8Array() }
}

/** A side of a comparison: a checkpoint id, or the document's last saved state. */
export const CURRENT_DOCUMENT_STATE = 'current'

/**
 * What changed from `before` to `after`, two states of `fileId` (each a checkpoint id or `CURRENT_DOCUMENT_STATE`;
 * `before` null: from an empty document). Only the desktop shell compares; the browser preview keeps no checkpoints.
 */
export async function compareDocumentStates(fileId: string, before: string | null, after: string, options?: DocumentStoreOptions): Promise<DocumentStateDiff> {
  checkDocumentId(fileId)
  const bridge = getDesktopBridge()
  if (!bridge?.CompareDocumentStates) throw new Error('comparing versions needs the desktop app')
  const diff = await bridge.CompareDocumentStates({ file_id: fileId, before, after, ...rootRequest(options) })
  return { created: diff?.created ?? [], changed: diff?.changed ?? [], moved: diff?.moved ?? [], deleted: diff?.deleted ?? [], texts: diff?.texts ?? [] }
}

/** `fileId`'s view state on this device (`state: null` for none or a damaged one). */
export async function readViewState(fileId: string, options?: DocumentStoreOptions): Promise<{ state: Record<string, unknown> | null; bytes?: Uint8Array }> {
  checkDocumentId(fileId)
  const answer = await kitBridge().ReadViewState({ file_id: fileId, ...rootRequest(options) })
  const state = answer?.state && typeof answer.state === 'object' && !Array.isArray(answer.state) ? answer.state : null
  if (!state) return { state: null }
  return typeof answer.bytes_base64 === 'string' ? { state, bytes: base64ToBytes(answer.bytes_base64, 'view state bytes') } : { state }
}

/** Replaces `fileId`'s view state whole; `state: null` deletes it. A larger one than the limits fails with `VIEW_STATE_TOO_LARGE`. */
export async function writeViewState(fileId: string, state: Record<string, unknown> | null, bytes?: Uint8Array, options?: DocumentStoreOptions): Promise<void> {
  checkDocumentId(fileId)
  await kitBridge().WriteViewState({ file_id: fileId, state, ...(state && bytes ? { bytes_base64: uint8ArrayToBase64(bytes) } : {}), ...rootRequest(options) })
}

/** Whether this window writes the workspace's store, or which Kition does. Without a desktop shell: writable. */
export async function documentStoreStatus(): Promise<DocumentStoreStatus> {
  const bridge = getDesktopBridge()
  if (bridge?.DocumentStoreStatus) return bridge.DocumentStoreStatus()
  return { writable: true, holder: null }
}

/** Calls `listener` when this window takes the store lock over or loses it; answers an unsubscribe. */
export function onDocumentStoreAccess(listener: (status: DocumentStoreStatus) => void): () => void {
  const bridge = getDesktopBridge()
  if (!bridge?.documentStoreAccessEvent || !bridge.EventsOn) return () => undefined
  const stop = bridge.EventsOn(bridge.documentStoreAccessEvent, (payload: DocumentStoreStatus) => listener(payload))
  return typeof stop === 'function' ? stop : () => undefined
}

export async function deleteDocumentStore(fileId: string, options?: DocumentStoreOptions): Promise<void> {
  checkDocumentId(fileId)
  const bridge = getDesktopBridge()
  if (bridge?.DeleteDocumentStore) {
    await bridge.DeleteDocumentStore({ file_id: fileId, ...rootRequest(options) })
    return
  }
  checkBrowserRoot(options)
  session.entries.delete(fileId)
}

/** The path-to-file-id index with the version a later `writeDocumentIndex` must name. */
export async function readDocumentIndex(options?: DocumentStoreOptions): Promise<DocumentIndex> {
  const bridge = getDesktopBridge()
  if (bridge?.ReadDocumentIndex) {
    const index = await bridge.ReadDocumentIndex(rootRequest(options))
    return { entries: { ...(index?.entries || {}) }, version: index?.version ?? null }
  }
  checkBrowserRoot(options)
  return { entries: { ...session.index.entries }, version: session.index.version }
}

/**
 * Replaces the index when it is still at `expectedVersion` (`null`: no index yet); otherwise fails with
 * `DOCUMENT_INDEX_CONFLICT` (see `isDocumentIndexConflict`), and the caller re-reads and retries.
 */
export async function writeDocumentIndex(
  entries: Record<string, string>,
  expectedVersion: string | null,
  options?: DocumentStoreOptions,
): Promise<{ version: string }> {
  checkIndexEntries(entries)
  const bridge = getDesktopBridge()
  if (bridge?.WriteDocumentIndex) {
    return bridge.WriteDocumentIndex({ entries, expected_version: expectedVersion, ...rootRequest(options) })
  }
  checkBrowserRoot(options)
  if (session.index.version !== expectedVersion) throw new Error(DOCUMENT_INDEX_CONFLICT)
  const version = nextSessionIndexVersion()
  session.index = { entries: { ...entries }, version }
  return { version }
}

/**
 * Which of `paths` name something in the workspace, as the desktop shell sees it: also what the workspace's file tree
 * does not list (hidden names, links, formats no kit opens). `null`: no desktop shell to ask.
 */
export async function existingDocumentPaths(paths: string[], options?: DocumentStoreOptions): Promise<Set<string> | null> {
  const bridge = getDesktopBridge()
  if (!bridge?.DocumentPathsExist) return null
  if (paths.length === 0) return new Set()
  const answer = await bridge.DocumentPathsExist({ paths, ...rootRequest(options) })
  return new Set((Array.isArray(answer?.existing) ? answer.existing : []).filter((path): path is string => typeof path === 'string'))
}

/**
 * The file id of the workspace file at `path`: the index's, or, for a path the index does not name, the id of the
 * document whose file went away with this same content (renamed or moved outside Kition), which the desktop shell then
 * binds to `path` (document-data standard section 6). `null`: a new document, or no desktop shell.
 */
export async function recognizeDocument(path: string, options?: DocumentStoreOptions): Promise<string | null> {
  const bridge = getDesktopBridge()
  if (!bridge?.RecognizeDocument) return null
  const fileId = (await bridge.RecognizeDocument({ path, ...rootRequest(options) }))?.file_id
  return typeof fileId === 'string' && isValidDocumentId(fileId) ? fileId : null
}
