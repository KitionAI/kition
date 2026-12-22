import type { HeldDocumentData } from './kitionHost'
import { untitledDocumentSaved } from './untitledDocuments'

/** How long the tab waits for the kit's document data after the file: a kit that writes none, or whose write is lost. */
const DATA_WAIT_MS = 5_000

/**
 * The first save of the document a kit made (`untitledId`) as a workspace file. The kit writes the
 * file first, then the document's data (its KDM state with the comments part), then says it is
 * saved; the tab becomes the file's tab after that data is stored with the file, so the editor that
 * opens there reads it. `writesData` says whether the open kit has any (capability `kdm-state`).
 */
export function untitledFirstSave(untitledId: string | null, writesData: () => boolean) {
  let target: string | null = null
  let replaced: HeldDocumentData | undefined
  let writing = 0
  let timer: number | undefined

  function finish() {
    if (!untitledId || target === null || writing > 0) return
    const saved = target
    target = null
    replaced = undefined
    window.clearTimeout(timer)
    // After the kit has its answer: the tab then opens the saved file in its place.
    window.setTimeout(() => untitledDocumentSaved(untitledId, saved), 0)
  }

  return {
    /** The file `path` was written, over a file whose stored data was `held` when it replaced one. */
    fileWritten: (path: string, held?: HeldDocumentData) => {
      target = path
      replaced = held
      window.clearTimeout(timer)
      if (!writesData()) finish()
      else timer = window.setTimeout(finish, DATA_WAIT_MS)
    },
    /** The saved file while the kit's data write for it is awaited: that write goes there. */
    destination: () => target ?? undefined,
    /** The stored data of the file it replaced: that write goes over it only. */
    held: () => replaced,
    /** Runs the kit's data write; the first save is over once it ended, stored or refused. */
    dataWrite: async <T>(write: () => Promise<T>): Promise<T> => {
      writing += 1
      try {
        return await write()
      } finally {
        writing -= 1
        finish()
      }
    },
    /** The kit says the document is saved: it writes nothing more for this save. */
    kitSaved: finish,
  }
}
