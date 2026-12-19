/**
 * A document's version history: the checkpoints this device recorded in the document store, each keeping the
 * document's state when it was recorded. A past version is shown from its own snapshot and restored by the document's
 * kit as one new change (`kdmState/restore`), never by replacing the document.
 */
import type { KitCheckpoint } from '@kition/sdk/protocol'
import { compareDocumentStates, CURRENT_DOCUMENT_STATE, readDocumentHistory, readDocumentIndex, readKitCheckpoint, type DocumentStateDiff } from '@/services/desktop'
import type { HistoryDocument } from './historyDocuments'

export type HistoryEntry = KitCheckpoint

/** The document as of a checkpoint: the bytes its kit opens. */
export type HistoryPreview = { snapshot: Uint8Array; blobs: Uint8Array }

/** The document's id in the store (its history's), or `null` when the store has none for its path. */
async function storeIdFor(path: string): Promise<string | null> {
  return (await readDocumentIndex()).entries[path] ?? null
}

/** This device's checkpoints of `document`, newest first. */
export async function loadHistory(document: HistoryDocument): Promise<HistoryEntry[]> {
  const storeId = await storeIdFor(document.path)
  return storeId ? readDocumentHistory(storeId) : []
}

/** The document as of `entry`: the snapshot and blobs the checkpoint keeps. */
export async function previewOf(document: HistoryDocument, entry: HistoryEntry): Promise<HistoryPreview> {
  const storeId = await storeIdFor(document.path)
  if (!storeId) throw new Error(`no history of ${document.path}`)
  const { snapshot, blobs } = await readKitCheckpoint(storeId, entry.id)
  return { snapshot, blobs }
}

/** Restores `entry` as one new change of the person's, which Undo takes back. */
export async function restoreEntry(document: HistoryDocument, entry: HistoryEntry, label: string): Promise<void> {
  const { snapshot, blobs } = await previewOf(document, entry)
  await document.restore(snapshot, blobs, label)
}

/** What a comparison of a version shows: what that version changed, or what changed from it to now. */
export type CompareMode = 'version' | 'current'

/** Two checkpoints compared as one span (an agent's turn): from `before` (none: an empty document) to `after`. */
export type HistoryRange = { before: string | null; after: string }

/** What changed over `range`, two checkpoints of `document`. */
export async function compareRange(document: HistoryDocument, range: HistoryRange): Promise<HistoryComparison> {
  const storeId = await storeIdFor(document.path)
  if (!storeId) throw new Error(`no history of ${document.path}`)
  return compareDocumentStates(storeId, range.before, range.after)
}

export type HistoryComparison = DocumentStateDiff

/**
 * The comparison `mode` asks for `entry`, one of `entries` (newest first): `version` is from the checkpoint before it
 * (none: from an empty document) to it; `current` is from it to the document's last saved state.
 */
export async function compareEntry(document: HistoryDocument, entries: readonly HistoryEntry[], entry: HistoryEntry, mode: CompareMode): Promise<HistoryComparison> {
  const storeId = await storeIdFor(document.path)
  if (!storeId) throw new Error(`no history of ${document.path}`)
  if (mode === 'current') return compareDocumentStates(storeId, entry.id, CURRENT_DOCUMENT_STATE)
  const index = entries.findIndex((each) => each.id === entry.id)
  const previous = index >= 0 ? entries[index + 1] : undefined
  return compareDocumentStates(storeId, previous?.id ?? null, entry.id)
}
