/**
 * Checkpoints and view state for kits (Kit UI protocol sections 7m and 7n, capabilities `checkpoints` and
 * `view-state`), over Kition's document store: the handlers `mountKit` takes as `checkpoints` and `viewState`, keyed by
 * the document's path. The store names a document by its id in the document index, so both follow the file's renames
 * and moves. Checkpoints live in the workspace's `.kition/data/<fileId>/history.json`; view state in the app's own data,
 * per person and device, never in the workspace. Each checkpoint keeps its own snapshot. The store's refusals reach the
 * kit as the protocol's reasons.
 */
import type { KitConnection, KitHostHandlers } from '@kition/sdk/host'
import { KitRpcError, type KitCheckpoint } from '@kition/sdk/protocol'
import { bindDocumentId } from '@/lib/documentIndex'
import {
  DOCUMENT_DATA_NOT_KEPT,
  deleteKitCheckpoint,
  findKitCheckpoint,
  keepsDocumentData,
  listKitCheckpoints,
  readDocumentIndex,
  readKitCheckpoint,
  readViewState,
  servesKitCheckpoints,
  servesViewState,
  updateKitCheckpoint,
  writeViewState,
  uint8ArrayToBase64,
  isDocumentDataConflict,
  type DocumentCheckpointInput,
} from '@/services/desktop'
import { writeKitKdmState, type HeldDocumentData } from './kitionHost'

/** The store's errors and the protocol reasons they are (`error.data.reason` of a `-32000` refusal). */
const REASONS: ReadonlyArray<readonly [string, string]> = [
  ['DOCUMENT_CHECKPOINT_NOT_FOUND', 'not-found'],
  ['DOCUMENT_CHECKPOINT_TOO_LONG', 'too-long'],
  ['DOCUMENT_CHECKPOINT_READ_ONLY', 'read-only'],
  // Another Kition writes this workspace's store.
  ['DOCUMENT_STORE_READ_ONLY', 'read-only'],
  ['VIEW_STATE_TOO_LARGE', 'too-large'],
]

function refusal(reason: string, message: string) {
  return new KitRpcError(-32000, message, { reason })
}

/** A store error as the kit should see it: a protocol refusal when the store named one, the error itself otherwise. */
export function kitStoreError(error: unknown): unknown {
  const message = error instanceof Error ? error.message : String(error)
  const known = REASONS.find(([code]) => message.includes(code))
  return known ? refusal(known[1], message) : error
}

async function refused<T>(work: () => Promise<T>): Promise<T> {
  try {
    return await work()
  } catch (error) {
    throw kitStoreError(error)
  }
}

/** The file id of the file at `path`, or `null` when the store holds nothing of it. */
async function fileIdOf(path: string): Promise<string | null> {
  return (await readDocumentIndex()).entries[path] ?? null
}

async function knownFileId(path: string, id: string): Promise<string> {
  const fileId = await fileIdOf(path)
  if (!fileId) throw refusal('not-found', `no checkpoint ${id}`)
  return fileId
}

function buffer(bytes: Uint8Array): ArrayBuffer {
  return bytes.slice().buffer as ArrayBuffer
}

/**
 * What a KDM state write records: the kit's own checkpoint (origin `kit`, with its label and description) when it asked
 * for one, the host's save otherwise.
 */
export function kdmStateWriteCheckpoint(asked: { label?: string; description?: string; author?: string } | undefined, by: 'agent' | 'person'): DocumentCheckpointInput {
  if (asked) {
    return {
      origin: 'kit',
      author: asked.author ?? (by === 'agent' ? 'agent:kition' : 'user:local'),
      ...(asked.label !== undefined ? { label: asked.label } : {}),
      ...(asked.description !== undefined ? { description: asked.description } : {}),
    }
  }
  return { origin: by === 'agent' ? 'agent' : 'save', author: by === 'agent' ? 'agent:kition' : 'user:local' }
}

/** `checkpoints` of `mountKit`'s handlers. */
export const KITION_CHECKPOINTS = {
  find: ({ path, id }: { path: string; id: string }): Promise<KitCheckpoint | null> =>
    refused(async () => {
      const fileId = await fileIdOf(path)
      return fileId ? findKitCheckpoint(fileId, id) : null
    }),
  list: ({ path, labelled, before, limit }: { path: string; labelled?: boolean; before?: string; limit?: number }) =>
    refused(async () => {
      const fileId = await fileIdOf(path)
      if (!fileId) {
        if (before) throw refusal('not-found', `no checkpoint ${before}`)
        return { checkpoints: [] as KitCheckpoint[], more: false }
      }
      return listKitCheckpoints(fileId, { ...(labelled ? { labelled } : {}), ...(before ? { before } : {}), ...(limit ? { limit } : {}) })
    }),
  update: ({ path, id, label, description }: { path: string; id: string; label?: string; description?: string }) =>
    refused(async () => {
      const fileId = await knownFileId(path, id)
      const edit = { ...(label !== undefined ? { label } : {}), ...(description !== undefined ? { description } : {}) }
      return { checkpoint: await updateKitCheckpoint(fileId, id, edit) }
    }),
  delete: ({ path, id }: { path: string; id: string }) =>
    refused(async () => {
      await deleteKitCheckpoint(await knownFileId(path, id), id)
    }),
  /** The snapshot the checkpoint keeps and the blobs it needs (UI-C4), whatever was written since. */
  read: ({ path, id }: { path: string; id: string }) =>
    refused(async () => {
      const { checkpoint, snapshot, blobs } = await readKitCheckpoint(await knownFileId(path, id), id)
      return { checkpoint, snapshot: buffer(snapshot), blobs: buffer(blobs) }
    }),
}

/**
 * Before an agent's write that saves the document open in `connection`: when no checkpoint holds the document as it
 * is now (the person's unsaved edits, or a file opened and not saved since), saves it first, so the version history
 * has the state the agent started from, apart from the agent's own save after it. A document already at its newest
 * checkpoint's version is left alone; without the desktop's store or a KDM state there is nothing to record.
 */
export async function checkpointBeforeAgentWrite(path: string, connection: Pick<KitConnection, 'capabilities' | 'kdmState'>, save: () => Promise<unknown>): Promise<void> {
  if (!servesKitCheckpoints() || !connection.capabilities.includes('kdm-state')) return
  const fileId = await fileIdOf(path)
  const newest = fileId ? (await listKitCheckpoints(fileId, { limit: 1 })).checkpoints[0] : undefined
  const version = uint8ArrayToBase64(new Uint8Array(await connection.kdmState.version()))
  if (newest?.version === version) return
  await save()
}

/** `viewState` of `mountKit`'s handlers. */
export const KITION_VIEW_STATE = {
  read: ({ path }: { path: string }): Promise<{ state: Record<string, unknown> | null; bytes?: ArrayBuffer }> =>
    refused(async () => {
      const fileId = await fileIdOf(path)
      if (!fileId) return { state: null }
      const kept = await readViewState(fileId)
      return kept.state && kept.bytes ? { state: kept.state, bytes: buffer(kept.bytes) } : { state: kept.state }
    }),
  /** Replaces it whole; `state: null` deletes it. A document the store does not know yet gets its id here. */
  write: ({ path, state, bytes }: { path: string; state: Record<string, unknown> | null; bytes?: ArrayBuffer }) =>
    refused(async () => {
      const fileId = state === null ? await fileIdOf(path) : await bindDocumentId(path, () => crypto.randomUUID())
      if (!fileId) return
      await writeViewState(fileId, state, bytes ? new Uint8Array(bytes) : undefined)
    }),
}

/**
 * The KDM state write, checkpoints and view state of the kit editing `path` (`mountKit`'s `kdmStateWrite`, `checkpoints`
 * and `viewState`). Every call names this document only (`checkPath` refuses others, UI-H2). A preview keeps nothing:
 * its writes are dropped and it is offered neither checkpoints nor view state; without the desktop shell neither is
 * offered, and a KDM state write, kept for the session only, fails with `DOCUMENT_DATA_NOT_KEPT`, so the kit tells the
 * person that the document's data is not kept (document-data standard D18). So does a file from outside the workspace
 * (`outside`), which no document data belongs to, once it has comments its format has no place for. `held` is the data the editor read: a write
 * over data committed since is refused as the protocol's `conflict`, which the kit tells the person. A Save As, or a
 * new document's first save, writes another document's data: over a file it replaced, only over the data `replaced`
 * holds, read when the person chose that file. `refused` hears of each `conflict`, with the other file a Save As or a
 * first save wrote, if any.
 */
export function kitHistoryHandlers({ path, kitId, preview, outside, lastBy, checkPath, saveDestination, held, replaced, refused: onConflict }: { refused?: (destination?: string) => void; held?: HeldDocumentData; replaced?: () => HeldDocumentData | undefined; saveDestination?: () => string | undefined; path: string; kitId: string; preview: boolean; outside?: boolean | (() => boolean); lastBy: () => 'agent' | 'person'; checkPath: (wanted: string, path: string) => string }): Pick<KitHostHandlers, 'kdmStateWrite' | 'checkpoints' | 'viewState'> {
  const confined = <P extends { path: string }, R>(run: (params: P) => R) => (params: P) => run({ ...params, path: checkPath(params.path, path) })
  return {
    kdmStateWrite: async ({ path: wanted, checkpoint: asked, ...kdmState }) => {
      const document = checkPath(wanted, path)
      const target = saveDestination?.()
      if (preview && !target) {
        const { comments } = kdmState
        if ((typeof outside === 'function' ? outside() : outside) && comments?.role === 'home' && comments.threads.length) throw new Error(`${DOCUMENT_DATA_NOT_KEPT}: ${document} is outside the workspace, and its format has no place for comments`)
        return {}
      }
      const over = (target === undefined ? undefined : replaced?.()) ?? (target === undefined || target === document ? held : undefined)
      const written = await writeKitKdmState(target ?? document, kitId, kdmState, { checkpoint: kdmStateWriteCheckpoint(asked, lastBy()), ...(over ? { held: over } : {}) }).catch((error: unknown) => {
        if (!isDocumentDataConflict(error)) throw error
        onConflict?.(target === document && !preview ? undefined : target)
        throw refusal('conflict', `the document data of ${target ?? document} changed elsewhere since it was read`)
      })
      if (!keepsDocumentData()) throw new Error(`${DOCUMENT_DATA_NOT_KEPT}: the browser preview keeps comments and other document data only until the page closes`)
      return written
    },
    checkpoints: preview || !servesKitCheckpoints() ? undefined : {
      find: confined(KITION_CHECKPOINTS.find),
      list: confined(KITION_CHECKPOINTS.list),
      update: confined(KITION_CHECKPOINTS.update),
      delete: confined(KITION_CHECKPOINTS.delete),
      read: confined(KITION_CHECKPOINTS.read),
    },
    viewState: preview || !servesViewState() ? undefined : { read: confined(KITION_VIEW_STATE.read), write: confined(KITION_VIEW_STATE.write) },
  }
}
