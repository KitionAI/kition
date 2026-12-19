/**
 * The version history as an agent's turn reads it from AI Chat: the checkpoints of a document open here, its version
 * now, and putting back the version a turn started from. Restoring is the kit's (`kdmState/restore`), one new change
 * of the person's, which Undo in the document takes back.
 */
import { mountedKitDocument } from '@/features/kits/public'
import { readDocumentHistory, readDocumentIndex, uint8ArrayToBase64 } from '@/services/desktop'
import { historyDocumentFor } from './historyDocuments'
import { previewOf, type HistoryEntry } from './historyModel'

/** This device's checkpoints of the workspace file `path`, newest first; none when the store has none of it. */
export async function documentCheckpoints(path: string): Promise<HistoryEntry[]> {
  const storeId = (await readDocumentIndex()).entries[path]
  return storeId ? readDocumentHistory(storeId) : []
}

/** The version of the document open at `path` now (its KDM state's, as checkpoints name it); `null` when none. */
export async function currentDocumentVersion(path: string): Promise<string | null> {
  const open = mountedKitDocument(path)
  if (!open || !open.connection.capabilities.includes('kdm-state')) return null
  return uint8ArrayToBase64(new Uint8Array(await open.connection.kdmState.version()))
}

/** Writes the checkpoint `entry` over the document open at `path` as one change labelled `label`. */
export async function restoreDocumentCheckpoint(path: string, entry: HistoryEntry, label: string): Promise<void> {
  const document = historyDocumentFor(path)
  if (!document) throw new Error(`${path} is not open in an editor that keeps versions`)
  const { snapshot, blobs } = await previewOf(document, entry)
  await document.restore(snapshot, blobs, label)
}
