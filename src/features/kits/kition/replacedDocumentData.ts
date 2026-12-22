import { readKitKdmState, type HeldDocumentData } from './kitionHost'

/**
 * The document data stored for a file the person chose to replace (Save As, or a new document's first save, over an
 * existing file), as it is when they choose it: the data written with the new file goes over that generation only, so
 * comments another editor, an agent or another process commits meanwhile are not lost.
 */
export async function holdReplacedData(path: string, kitId: string): Promise<HeldDocumentData> {
  const held: HeldDocumentData = {}
  await readKitKdmState(path, kitId, held)
  return held
}

/** Whether the data stored for the file at `path` is still what `held` read; a file given an id meanwhile, with nothing stored under it, is. */
export async function replacedDataUnchanged(path: string, kitId: string, held: HeldDocumentData): Promise<boolean> {
  const before = held.current
  const now = (await holdReplacedData(path, kitId)).current
  return now?.generation === before?.generation && (before?.fileId == null || now?.fileId === before.fileId)
}
