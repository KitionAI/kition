import { inferWorkspaceItemFormat, kitForWorkspaceFormat } from '@/services/workspaceFormats'
import type { WorkspaceDocumentFormat } from '@/services/desktop'

/**
 * A document a kit made and asked Kition to open (KitFiles 1.2 FA19, `files/openDocument` with
 * bytes): it lives only in this window's memory, in a tab of its own, until the person saves it.
 * Its first save asks where, as Save As does; then the tab becomes the saved file's tab.
 */
export type UntitledKitDocument = { id: string; name: string; format: WorkspaceDocumentFormat; bytes: ArrayBuffer }

/** Asks the workspace to show an untitled document in a new tab: `detail` is the document's `{ id, name, format }`. */
export const UNTITLED_OPEN_EVENT = 'kition:workspace:open-untitled'
/** The untitled document `detail.id` was saved as the workspace file `detail.path`: its tab becomes that file's. */
export const UNTITLED_SAVED_EVENT = 'kition:workspace:untitled-saved'

const documents = new Map<string, UntitledKitDocument>()
/** How each open untitled document's editor saves it, as the person asked before closing its tab. */
const savers = new Map<string, () => Promise<boolean>>()

/** The editor of untitled document `id` saves it with `save`; answers its withdrawal. */
export function registerUntitledSave(id: string, save: () => Promise<boolean>) {
  savers.set(id, save)
  return () => {
    if (savers.get(id) === save) savers.delete(id)
  }
}

/**
 * Saves the untitled document `id` before its tab closes, as the person asked: whether it saved.
 * Its first save asks where; `false` when the person chose no place or no editor of it is open.
 */
export async function saveUntitledDocument(id: string) {
  return (await savers.get(id)?.().catch(() => false)) === true
}

/** The kit-made document `id` while its tab is open, else `null`. */
export function untitledDocument(id: string) {
  return documents.get(id) ?? null
}

/**
 * Opens `bytes` as a new, unsaved document named `name` in a new tab, in the kit of this build that
 * opens its extension (another kit than the one that made it, when that is the one: a page exported
 * as a PNG opens in the image editor). Answers whether a kit opens it. Nothing is written until the
 * person saves it.
 */
export function openUntitledDocument({ bytes, name }: { bytes: Uint8Array; name: string }) {
  const format = inferWorkspaceItemFormat(name)
  if (!kitForWorkspaceFormat(format, { views: true })) return false
  const id = crypto.randomUUID()
  const copy = bytes.slice().buffer as ArrayBuffer
  documents.set(id, { id, name, format, bytes: copy })
  window.dispatchEvent(new CustomEvent(UNTITLED_OPEN_EVENT, { detail: { id, name, format } }))
  return true
}

/** Its tab closed: the document is gone. */
export function forgetUntitledDocument(id: string) {
  documents.delete(id)
  savers.delete(id)
}

/** The person saved the untitled document `id` as the workspace file `path`: it now opens from there. */
export function untitledDocumentSaved(id: string, path: string) {
  documents.delete(id)
  window.dispatchEvent(new CustomEvent(UNTITLED_SAVED_EVENT, { detail: { id, path } }))
}
