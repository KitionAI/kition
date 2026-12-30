import { notify } from '@/lib/notify'
import { inferWorkspaceItemFormat, kitForWorkspaceFormat } from '@/services/workspaceFormats'
import { getDesktopBridge, type WorkspaceDocumentFormat } from '@/services/desktop'

/**
 * A document a kit made and asked Kition to open (KitFiles 1.2 FA19, `files/openDocument` with
 * bytes): it lives only in this window's memory, in a tab of its own, until the person saves it.
 * Its first save asks where, as Save As does; then the tab becomes the saved file's tab: another one for a file
 * of the workspace, the same one for a file outside it, which it saves to from then on (`external`). `title` is
 * that file's name, `name` stays the one its editor opened; `whenSaved` is told once the person knows the place.
 */
export type UntitledKitDocument = { id: string; name: string; title?: string; format: WorkspaceDocumentFormat; bytes: ArrayBuffer; external?: string; version?: string | null; whenSaved?: string }

/** Asks the workspace to show an untitled document in its tab, a new one unless it has one: `detail` is the document's `{ id, name, title, format }`. */
export const UNTITLED_OPEN_EVENT = 'kition:workspace:open-untitled'
/** The untitled document `detail.id` was saved as the workspace file `detail.path`: its tab becomes that file's. */
export const UNTITLED_SAVED_EVENT = 'kition:workspace:untitled-saved'

const documents = new Map<string, UntitledKitDocument>()
type UntitledEditor = { save: () => Promise<boolean>; dirty: () => boolean }
/** How each open untitled document's editor saves it, as the person asked before closing its tab. */
const savers = new Map<string, UntitledEditor>()

/** Who waits for the editor of an untitled document to open (`whenUntitledDocumentOpens`), by its id. */
const openWaiters = new Map<string, Set<(opened: boolean) => void>>()

/** Ends every wait for the editor of untitled document `id`: it opened, or its tab closed first. */
function settleOpenWaits(id: string, opened: boolean) {
  const waiting = openWaiters.get(id)
  openWaiters.delete(id)
  waiting?.forEach((settle) => settle(opened))
}

/**
 * The editor of untitled document `id` opened it, and saves it with `save` and has edits not saved
 * when `dirty`; answers its withdrawal.
 */
export function registerUntitledSave(id: string, save: () => Promise<boolean>, dirty: () => boolean = () => true) {
  const editor = { save, dirty }
  savers.set(id, editor)
  settleOpenWaits(id, true)
  return () => {
    if (savers.get(id) === editor) savers.delete(id)
  }
}

/**
 * Saves the untitled document `id` before its tab closes, as the person asked: whether it saved.
 * Its first save asks where; `false` when the person chose no place or no editor of it is open.
 */
export async function saveUntitledDocument(id: string) {
  return (await savers.get(id)?.save().catch(() => false)) === true
}

/**
 * Whether closing the tab of `id` would lose something: a document a kit made always (it was never
 * saved), a file opened from outside the workspace only with edits its editor has not saved.
 */
export function untitledHasEdits(id: string) {
  if (!documents.get(id)?.external) return true
  return savers.get(id)?.dirty() ?? false
}

/** The documents open in a tab of their own whose closing would lose something (`untitledHasEdits`). */
export function untitledDocumentsWithEdits() {
  return [...documents.values()].filter((document) => untitledHasEdits(document.id))
}

/** The kit-made document `id` while its tab is open, else `null`. */
export function untitledDocument(id: string) {
  return documents.get(id) ?? null
}

/**
 * Opens `bytes` as a new, unsaved document named `name` in a new tab, in the kit of this build that
 * opens its extension (another kit than the one that made it, when that is the one: a page exported
 * as a PNG opens in the image editor). Answers whether a kit opens it: with `false` nothing opened. Nothing is
 * written until the person saves it, and `whenSaved` is what they are told then. The caller gives an `id` to wait for its
 * editor by (`whenUntitledDocumentOpens`).
 */
export function openUntitledDocument({ id = crypto.randomUUID(), bytes, name, whenSaved }: { id?: string; bytes: Uint8Array; name: string; whenSaved?: string }) {
  const format = inferWorkspaceItemFormat(name)
  if (!kitForWorkspaceFormat(format, { views: true })) return false
  const copy = bytes.slice().buffer as ArrayBuffer
  documents.set(id, { id, name, format, bytes: copy, ...(whenSaved ? { whenSaved } : {}) })
  window.dispatchEvent(new CustomEvent(UNTITLED_OPEN_EVENT, { detail: { id, name, format } }))
  return true
}

/** Says what was to be said once the untitled document has a place, once. */
function tellSaved(document: UntitledKitDocument | undefined) {
  if (!document?.whenSaved) return
  notify.info(document.whenSaved, { duration: 10_000 })
  delete document.whenSaved
}

/**
 * The first save of `document` went to the file `title` outside the workspace: it is that file from now on, by the token
 * and version `file` names, as if the person had opened it from there.
 */
export function untitledDocumentPlaced(document: UntitledKitDocument, title: string, bytes: ArrayBuffer, file: { external: string; version: string | null }) {
  Object.assign(document, { external: file.external, version: file.version, title, bytes })
  const { id, name, format } = document
  window.dispatchEvent(new CustomEvent(UNTITLED_OPEN_EVENT, { detail: { id, name, title, format } }))
  tellSaved(document)
}

/**
 * Opens a file from outside the workspace where it is (Open With in Finder or Explorer), in a tab
 * of its own: `token` reads and saves it, `bytes` are the file as it was read, and `version` is the
 * one it had before that. Nothing is copied into the workspace, and the tab has no history, document
 * store or agent. A file no kit of this build opens shows in the read-only Viewer. A file whose tab
 * is open already shows that tab.
 * Answers the tab's untitled document id and the file's format.
 */
export function openExternalDocument({ token, name, bytes, version }: { token: string; name: string; bytes: ArrayBuffer; version?: string | null }) {
  const known = [...documents.values()].find((document) => document.external === token)
  const document = known ?? { id: `external-${token}`, name, format: inferWorkspaceItemFormat(name), bytes, external: token, version }
  documents.set(document.id, document)
  const { id, format, title } = document
  window.dispatchEvent(new CustomEvent(UNTITLED_OPEN_EVENT, { detail: { id, name: document.name, format, ...(title ? { title } : {}) } }))
  return { id, format }
}

/**
 * Whether the editor of untitled document `id` opens it within `timeoutMs`: at once when it is open,
 * `false` when it did not open in time (its kit could not open the file) or its tab closed first.
 */
export function whenUntitledDocumentOpens(id: string, timeoutMs = 10_000): Promise<boolean> {
  if (savers.has(id)) return Promise.resolve(true)
  return new Promise((resolve) => {
    const settle = (opened: boolean) => {
      window.clearTimeout(timer)
      resolve(opened)
    }
    const timer = window.setTimeout(() => {
      const waiting = openWaiters.get(id)
      waiting?.delete(settle)
      if (waiting?.size === 0) openWaiters.delete(id)
      resolve(false)
    }, timeoutMs)
    const waiting = openWaiters.get(id) ?? new Set()
    waiting.add(settle)
    openWaiters.set(id, waiting)
  })
}

/** The version on disk now of the file from outside the workspace that `document` opened; `null` when it is not there. */
export async function stampExternalDocument(document: UntitledKitDocument): Promise<string | null> {
  if (!document.external) return null
  return (await getDesktopBridge()?.StampExternalFile?.(document.external)) ?? null
}

/**
 * That file as it is on disk now: the bytes it opened with while it has the version it had then, so a
 * large file is not read twice. Its version is taken first, so a change during the read shows as one.
 */
export async function readExternalDocument(document: UntitledKitDocument): Promise<{ bytes: ArrayBuffer; stamp: string | null }> {
  const read = getDesktopBridge()?.ReadExternalFile
  if (!document.external || !read) return { bytes: document.bytes.slice(0), stamp: null }
  const stamp = await stampExternalDocument(document)
  if (stamp && stamp === document.version) return { bytes: document.bytes.slice(0), stamp }
  return { bytes: await read(document.external), stamp }
}

/**
 * Saves that file in its place and answers its new version. With `expected`, the version its editor
 * read or last wrote, a file another app changed since is not replaced. With `protects`, the bytes give the file its
 * password: no copy of it as it was is kept.
 */
export async function saveExternalDocument(document: UntitledKitDocument, bytes: Uint8Array, expected?: string | null, protects?: boolean) {
  const write = getDesktopBridge()?.WriteExternalFile
  if (!document.external || !write) throw new Error(`${document.name} could not be saved`)
  return write(document.external, bytes, expected, protects)
}

/** Its tab closed: the document is gone (a file from outside the workspace is no longer reachable). */
export function forgetUntitledDocument(id: string) {
  const external = documents.get(id)?.external
  documents.delete(id)
  savers.delete(id)
  settleOpenWaits(id, false)
  if (external) void getDesktopBridge()?.ForgetExternalFile?.(external).catch(() => {})
}

/** The person saved the untitled document `id` as the workspace file `path`: it now opens from there. */
export function untitledDocumentSaved(id: string, path: string) {
  tellSaved(documents.get(id))
  documents.delete(id)
  window.dispatchEvent(new CustomEvent(UNTITLED_SAVED_EVENT, { detail: { id, path } }))
}
