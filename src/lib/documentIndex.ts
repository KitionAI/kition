/**
 * The identity index of the workspace's document store (`.kition/data/`): which file id (a random id Kition gives the
 * file, the store's key for its document data) each workspace file has, kept on the file's path as files are renamed,
 * moved, deleted, restored, and copied, for every editor that keeps a KDM state beside a file (kits, through
 * `host/kdmStateRead` and `host/kdmStateWrite`). A file renamed, moved or restored outside Kition, whose path the index
 * does not name, gets its document back when its content is the one the document's `meta.json` recorded and no
 * existing file holds that document (`recognizeDocumentId`); a copy is a new document. Index failures never block
 * reading or writing a file.
 */
import {
  deleteDocumentStore,
  existingDocumentPaths,
  isDocumentIndexConflict,
  listWorkspaceDocuments,
  readDocumentIndex,
  recognizeDocument,
  writeDocumentIndex,
  type DocumentStoreOptions,
  type WorkspaceDocumentTreeItem,
} from '@/services/desktop'
import { inferWorkspaceItemFormat } from '@/services/workspaceFormats'

/** How often an index update re-reads and retries after another writer changed the index. */
const INDEX_RETRIES = 3
const WORKSPACE_CHANGED = 'DESIGN_WORKSPACE_CHANGED'

/** `expectedRoot`: the workspace the caller works in; a write to another one is refused. */
export type DocumentIndexOptions = { expectedRoot?: string }
type Options = DocumentIndexOptions

export function storeOptions(options?: Options): DocumentStoreOptions | undefined {
  return options?.expectedRoot ? { expectedRoot: options.expectedRoot } : undefined
}

export function isWorkspaceChanged(error: unknown) {
  return String((error as { message?: unknown } | null)?.message ?? error ?? '').includes(WORKSPACE_CHANGED)
}

function warn(message: string, error: unknown) {
  console.warn(`[document-store] ${message}`, error)
}

/**
 * The workspace path of the folder that holds a file's child pages: its path without the extension. A file no Kition
 * opens any more has none (its own path, which names no folder): `Brand/` beside `Brand.ai` is a folder of its own, as
 * the tree shows it and as `move_document` moves it.
 */
export function childFolderPath(path: string): string {
  if (inferWorkspaceItemFormat(path) === 'retired') return path
  const slash = path.lastIndexOf('/')
  const name = path.slice(slash + 1)
  const dot = name.lastIndexOf('.')
  return dot > 0 ? path.slice(0, slash + 1) + name.slice(0, dot) : path
}

// --- The index ------------------------------------------------------------

let indexQueue: Promise<unknown> = Promise.resolve()

/** Runs index updates of this window one after another, so they do not conflict with each other. */
function queued<T>(task: () => Promise<T>): Promise<T> {
  const run = indexQueue.then(task, task)
  indexQueue = run.catch(() => undefined)
  return run
}

export type IndexChange = { before: Record<string, string>; after: Record<string, string> }

/**
 * Applies `change` to the index with a guarded write; `change` answers the new entries, or `null` for no change.
 * On a conflict (another writer changed the index meanwhile) it re-reads and applies `change` again.
 */
export function updateIndex(change: (entries: Record<string, string>) => Record<string, string> | null, options?: Options): Promise<IndexChange | null> {
  return queued(async () => {
    let lastConflict: unknown = null
    for (let attempt = 0; attempt <= INDEX_RETRIES; attempt += 1) {
      const index = await readDocumentIndex(storeOptions(options))
      const after = change({ ...index.entries })
      if (after === null) return null
      try {
        await writeDocumentIndex(after, index.version, storeOptions(options))
        return { before: index.entries, after }
      } catch (error) {
        if (!isDocumentIndexConflict(error)) throw error
        lastConflict = error
      }
    }
    throw lastConflict
  })
}

/** Deletes the store entries of documents the index no longer names (best effort). */
export async function dropUnreferenced(change: IndexChange | null, options?: Options) {
  if (!change) return
  const kept = new Set(Object.values(change.after))
  const dropped = new Set(Object.values(change.before).filter((fileId) => !kept.has(fileId)))
  for (const fileId of dropped) {
    try {
      await deleteDocumentStore(fileId, storeOptions(options))
    } catch (error) {
      if (isWorkspaceChanged(error)) throw error
      warn('could not delete a document store entry', error)
    }
  }
}

/** `entries` with `path` → `fileId`, or `null` when it already says so. */
export const withEntry = (path: string, fileId: string) => (entries: Record<string, string>) => {
  if (entries[path] === fileId) return null
  entries[path] = fileId
  return entries
}

/** `entries` with the keys `rename` maps moved; `null` when none moved. */
function remapEntries(entries: Record<string, string>, rename: (path: string) => string | null): Record<string, string> | null {
  const moved: [string, string, string][] = []
  for (const [path, fileId] of Object.entries(entries)) {
    const target = rename(path)
    if (target !== null && target !== path) moved.push([path, target, fileId])
  }
  if (moved.length === 0) return null
  for (const [path] of moved) delete entries[path]
  for (const [, target, fileId] of moved) entries[target] = fileId
  return entries
}

const branchTarget = (path: string, fromPrefix: string, toPrefix: string) => (path.startsWith(fromPrefix) ? toPrefix + path.slice(fromPrefix.length) : null)

/**
 * Where the index keeps a document whose file is gone, `.kition/data/deleted/<fileId>/<when>` (milliseconds since the
 * epoch), for `DELETED_KEPT_MS` after its file went (`pruneDocumentStore`): a path no file has, so the document is not
 * opened by path, while the index still names its id, so its KDM state and history stay in the store (an entry is
 * deleted only once no index path names it). A file restored or moved outside Kition meanwhile gets it back by its
 * content (`recognizeDocumentId`) when unchanged; otherwise it opens as a new document. A deleted path without its time
 * (the migration's) counts from the prune that finds it.
 */
const DELETED_PREFIX = '.kition/data/deleted/'
/** How long the data of a document whose file is gone is kept: by time, however often the workspace opens. */
export const DELETED_KEPT_MS = 30 * 24 * 60 * 60 * 1000
const deletedPath = (fileId: string, at = Date.now()) => `${DELETED_PREFIX}${fileId}/${at}`
const isDeletedPath = (path: string) => path.startsWith(DELETED_PREFIX)

/** When the file of a deleted path went, or `null` when the path does not say. */
function deletedAt(path: string): number | null {
  const rest = path.slice(DELETED_PREFIX.length)
  const slash = rest.lastIndexOf('/')
  const at = slash > 0 ? Number(rest.slice(slash + 1)) : NaN
  return Number.isSafeInteger(at) && at > 0 ? at : null
}

/** `entries` with the keys `drop` selects moved to their deleted paths; `null` when none. */
function buryEntries(entries: Record<string, string>, drop: (path: string) => boolean): Record<string, string> | null {
  const paths = Object.keys(entries).filter((path) => !isDeletedPath(path) && drop(path))
  if (paths.length === 0) return null
  for (const path of paths) {
    const fileId = entries[path]
    delete entries[path]
    entries[deletedPath(fileId)] = fileId
  }
  return entries
}

function filePaths(items: readonly WorkspaceDocumentTreeItem[], into = new Set<string>()): Set<string> {
  for (const item of items) {
    if (item.type === 'file') into.add(item.path)
    if (item.children) filePaths(item.children, into)
  }
  return into
}

// --- The workspace's files ---------------------------------------------------

/** The files of the workspace as last listed or as the app's tree shows them, for one root. */
let knownFiles: { root: string; paths: Set<string> } | null = null

/**
 * The workspace's files as the app's tree shows them (it follows the workspace's changes), so that opening a
 * document does not list the whole workspace to recognise a renamed file. `null` (or an empty tree) forgets them.
 */
export function noteWorkspaceFiles(root: string, items: readonly WorkspaceDocumentTreeItem[] | null) {
  knownFiles = root && items?.length ? { root, paths: filePaths(items) } : null
}

/** The workspace's files as last listed or noted for `root`, or `null` when none are known for it. */
export function knownWorkspaceFiles(root: string | undefined): Set<string> | null {
  return root && knownFiles?.root === root ? knownFiles.paths : null
}

/** Lists the workspace's files now (and keeps them as the known files); `null` when that fails or the root changed. */
export async function listFiles(options?: Options): Promise<Set<string> | null> {
  try {
    const workspace = await listWorkspaceDocuments()
    if (options?.expectedRoot && workspace.root_path !== options.expectedRoot) return null
    const paths = filePaths(workspace.items || [])
    knownFiles = paths.size ? { root: workspace.root_path, paths } : null
    return paths
  } catch (error) {
    warn('could not list the workspace', error)
    return null
  }
}

/** The index entries other than `path` that no existing file holds: documents whose files went away. */
export function orphans(others: [string, string][], existing: Set<string>): [string, string][] {
  const live = new Set(others.filter(([entryPath]) => existing.has(entryPath)).map(([, fileId]) => fileId))
  return others.filter(([entryPath, fileId]) => !existing.has(entryPath) && !live.has(fileId))
}

// --- Document ids -------------------------------------------------------------

/**
 * The document id of the file at `path`: the index's, or, for a path the index does not name, that of a document whose
 * file went away (renamed, moved or restored outside Kition) with this same content, which the desktop shell then binds
 * to `path` (the newest written when several match; one whose file still exists never: the file is a copy, a new
 * document). It hashes the file only for an unindexed path with a candidate of its size. `null`: a new document, or no
 * desktop shell; a failure is logged and answers `null`.
 */
export function recognizeDocumentId(path: string, options?: Options): Promise<string | null> {
  return queued(async () => {
    try {
      return await recognizeDocument(path, storeOptions(options))
    } catch (error) {
      if (isWorkspaceChanged(error)) throw error
      warn('could not recognise a file by its content', error)
      return null
    }
  })
}

/**
 * The document id the index keeps for the file at `path`, recognised by its content (`recognizeDocumentId`) or else
 * recording `mint()`'s there when it has none: for the KDM states editors keep in the store (a kit's, for a file that
 * cannot carry one), whose identity then follows the file's renames and moves.
 */
export async function bindDocumentId(path: string, mint: () => string, options?: Options): Promise<string> {
  await recognizeDocumentId(path, options)
  let fileId = ''
  await updateIndex((entries) => {
    fileId = entries[path] ?? mint()
    return withEntry(path, fileId)(entries)
  }, options)
  return fileId
}

// --- Identity across tree operations ----------------------------------------

/**
 * The file at `oldPath` is now at `newPath`; its child pages (the folder named like the file without its
 * extension) moved with it. Keeps their document ids on the new paths.
 */
export async function renameDocument(oldPath: string, newPath: string, options?: Options): Promise<void> {
  if (!oldPath || !newPath || oldPath === newPath) return
  const fromPrefix = `${childFolderPath(oldPath)}/`
  const toPrefix = `${childFolderPath(newPath)}/`
  await updateIndex((entries) => remapEntries(entries, (path) => (path === oldPath ? newPath : branchTarget(path, fromPrefix, toPrefix))), options)
}

/** The folder `oldFolder` is now at `newFolder`: keeps the document ids of every document inside it. */
export async function renameDocumentFolder(oldFolder: string, newFolder: string, options?: Options): Promise<void> {
  if (!oldFolder || !newFolder || oldFolder === newFolder) return
  await updateIndex((entries) => remapEntries(entries, (path) => branchTarget(path, `${oldFolder}/`, `${newFolder}/`)), options)
}

/**
 * The file at `path` (and its child pages) was deleted: their paths no longer name them. Their stored KDM states
 * are kept for `DELETED_KEPT_MS` (`pruneDocumentStore`), so a file restored meanwhile gets its identity and history
 * back.
 */
export async function forgetDocument(path: string, options?: Options): Promise<void> {
  if (!path) return
  const prefix = `${childFolderPath(path)}/`
  await updateIndex((entries) => buryEntries(entries, (entry) => entry === path || entry.startsWith(prefix)), options)
}

/** The folder was deleted: its documents' paths no longer name them; their KDM states are kept for `DELETED_KEPT_MS`. */
export async function forgetDocumentFolder(folder: string, options?: Options): Promise<void> {
  if (!folder) return
  await updateIndex((entries) => buryEntries(entries, (entry) => entry.startsWith(`${folder}/`)), options)
}

const prunedRoots = new Set<string>()

/** Prunes the store of the workspace at `root` the first time it opens in this window (best effort, never throws). */
export async function pruneDocumentStoreOnOpen(root: string): Promise<void> {
  if (!root || prunedRoots.has(root)) return
  prunedRoots.add(root)
  try {
    await pruneDocumentStore({ expectedRoot: root })
  } catch (error) {
    warn('could not prune the document store', error)
  }
}

/**
 * Prunes the store when a workspace opens (best effort): deletes the KDM states of documents whose files went more than
 * `DELETED_KEPT_MS` ago (in Kition, or outside it), and moves the entries of files that went away outside Kition to
 * their deleted paths, which keeps their KDM states and history that long. A file renamed or restored outside Kition
 * meanwhile gets its document back by its content when it is opened before then (`recognizeDocumentId`). A path the
 * workspace's file tree does not list is gone only when the desktop shell finds nothing there either: the tree leaves
 * out hidden files, links, and formats no kit opens, whose documents are still there.
 */
export async function pruneDocumentStore(options?: Options): Promise<void> {
  const listed = await listFiles(options)
  // An empty listing is more likely a failure than a workspace whose every document is gone.
  if (!listed || listed.size === 0) return
  const known = new Set(Object.keys((await readDocumentIndex(storeOptions(options))).entries))
  const unlisted = [...known].filter((path) => !isDeletedPath(path) && !listed.has(path))
  const present = await existingDocumentPaths(unlisted, storeOptions(options))
  const now = Date.now()
  const change = await updateIndex((entries) => {
    let changed = false
    const next: Record<string, string> = {}
    for (const [path, fileId] of Object.entries(entries)) {
      if (isDeletedPath(path)) {
        const at = deletedAt(path)
        if (at === null) {
          next[deletedPath(fileId, now)] = fileId
          changed = true
        } else if (now - at > DELETED_KEPT_MS) {
          changed = true
        } else {
          next[path] = fileId
        }
      } else if (listed.has(path) || present?.has(path) || !known.has(path)) {
        // Listed, there though not listed, or bound since the listing: judged at the next prune.
        next[path] = fileId
      } else {
        next[deletedPath(fileId, now)] = fileId
        changed = true
      }
    }
    return changed ? next : null
  }, options)
  await dropUnreferenced(change, options)
}

/**
 * `copyPath` was written as a copy of `sourcePath`: a new document. It gets no entry, so it is given an id when it is
 * opened (two files never share a document id), and a stale entry left at `copyPath` is forgotten. Only while the index
 * keeps a document whose file is gone does it get an id of its own now: opened without one it could be recognised by
 * its content as that document, and take its comments and history.
 */
export async function duplicateDocumentIdentity(sourcePath: string, copyPath: string, options?: Options): Promise<void> {
  if (!copyPath || copyPath === sourcePath) return
  const paths = Object.keys((await readDocumentIndex(storeOptions(options))).entries).filter((path) => path !== copyPath && !isDeletedPath(path))
  const existing = await existingDocumentPaths(paths, storeOptions(options))
  const change = await updateIndex((entries) => {
    const gone = Object.keys(entries).some((path) => isDeletedPath(path) || (path !== copyPath && existing && paths.includes(path) && !existing.has(path)))
    if (gone) return withEntry(copyPath, crypto.randomUUID())(entries)
    if (!(copyPath in entries)) return null
    delete entries[copyPath]
    return entries
  }, options)
  await dropUnreferenced(change, options)
}
