import { WORKSPACE_RELOAD_EVENT } from '@/api/invalidation'
import { KITION_KIT_HOST, KitRpcError, createKitFile, revealInKit, type KitLinkRef, type KitOpenParams, type KitOpenResult } from '@/features/kits/public'
import { listWorkspaceDocuments, readDocumentIndex } from '@/services/desktop'
import { flattenWorkspaceDocumentItems } from '../../lib/workspaceTree'
import { creatableKits } from './kitEditors'

/** A workspace path's segments, `.` and `..` resolved; `null` above the root or through a hidden folder (LR2). */
function workspaceSegments(path: string) {
  const parts: string[] = []
  for (const part of path.replace(/\\/g, '/').split('/')) {
    if (!part || part === '.') continue
    if (part === '..') {
      if (!parts.length) return null
      parts.pop()
    } else if (part.startsWith('.')) return null
    else parts.push(part)
  }
  return parts.length ? parts : null
}

const extensionOf = (path: string) => (/\.([^./]+)$/.exec(path)?.[1] ?? '').toLowerCase()
const stemOf = (path: string) => (path.split('/').pop() ?? '').replace(/\.[^.]*$/, '').toLowerCase()

/**
 * Whether a link's name gives its file's extension: one a kit creates, or one that reads as an
 * extension (a letter, then up to nine letters or digits), so `logo.png` names `logo.png` while
 * `v1.2` and `Mr. Smith` are names without one.
 */
const namesExtension = (name: string) => {
  const extension = extensionOf(name)
  return /^[a-z][a-z0-9]{0,9}$/.test(extension) || creatableKits().some((kit) => kit.create.extension === extension)
}

/** Unicode code-point order (not UTF-16 code units, not the locale's collation). */
function compareCodePoints(a: string, b: string) {
  const [pa, pb] = [Array.from(a, (c) => c.codePointAt(0) ?? 0), Array.from(b, (c) => c.codePointAt(0) ?? 0)]
  for (let i = 0; i < Math.min(pa.length, pb.length); i += 1) if (pa[i] !== pb[i]) return (pa[i] ?? 0) - (pb[i] ?? 0)
  return pa.length - pb.length
}

/**
 * The workspace file a kit's link names from the document at `from` (KitLinks 1.0 LR4), by its
 * path or name: a path relative to the document's folder (a leading `/` from the workspace root),
 * or, for a bare name, the workspace file whose base name without its extension matches it
 * case-insensitively (a name that gives an extension matches the whole file name, extension too):
 * among several, one in the document's own folder first, then the shortest path (fewest segments),
 * then the first in Unicode code-point order of the path. A name no file has answers the path a new
 * file would take beside the document (OP4 creates the target the link names): the name as it is
 * when it gives an extension (`namesExtension`), else with the document's. `null` for a link Kition cannot place in
 * the workspace by path or name (none, a path above the root or in a hidden folder).
 */
function resolveByPath(link: KitLinkRef, from: string, files: readonly string[]): { path: string; exists: boolean } | null {
  const folder = from.split('/').filter(Boolean).slice(0, -1).join('/')
  if (link.path) {
    const parts = workspaceSegments(link.path.startsWith('/') ? link.path : `${folder}/${link.path}`)
    if (!parts) return null
    const path = parts.join('/')
    return { path, exists: files.includes(path) }
  }
  const name = link.name?.trim()
  if (!name || name.includes('/') || name.startsWith('.')) return null
  const extension = extensionOf(from)
  const wanted = name.toLowerCase()
  const named = files.filter((path) => {
    const base = (path.split('/').pop() ?? '').toLowerCase()
    return (base === wanted || stemOf(path) === wanted) && workspaceSegments(path)?.join('/') === path
  })
  const rank = (path: string) => {
    const segments = path.split('/')
    return [segments.slice(0, -1).join('/') === folder ? 0 : 1, segments.length] as const
  }
  const found = named.sort((a, b) => {
    const [ra, rb] = [rank(a), rank(b)]
    return ra[0] - rb[0] || ra[1] - rb[1] || compareCodePoints(a, b)
  })[0]
  if (found) return { path: found, exists: true }
  const file = extension && !namesExtension(name) ? `${name}.${extension}` : name
  return { path: [folder, file].filter(Boolean).join('/'), exists: false }
}

/**
 * The workspace file a kit's link names from the document at `from` (KitLinks 1.0 LR4, document-data
 * A7): the path (or name) decides. Only when it names no existing file does the link's `fileId`
 * count, as a hint to follow a target renamed or moved within Kition: `fileIds` is the workspace's
 * document index (`.kition/data/index.json`, path to file id), and an id it gives an existing,
 * visible file answers that file's current path. An id the index does not give (a link written by
 * another host) is ignored, and the path's answer stands.
 */
export function resolveKitLink(link: KitLinkRef, from: string, files: readonly string[], fileIds: Readonly<Record<string, string>> = {}): { path: string; exists: boolean } | null {
  const byPath = resolveByPath(link, from, files)
  if (byPath?.exists || !link.fileId) return byPath
  const renamed = Object.keys(fileIds).find((path) => fileIds[path] === link.fileId && files.includes(path) && workspaceSegments(path)?.join('/') === path)
  return renamed ? { path: renamed, exists: true } : byPath
}

/** What opening a kit's link needs of Kition. */
export type KitLinkOpener = {
  /** Every file of the workspace, by path. */
  files: () => Promise<string[]>
  /** The workspace's document index: each indexed path's file id (the `fileId` of the links Kition resolves). */
  fileIds: () => Promise<Record<string, string>>
  /** Makes a new, empty file at `path` with a kit that creates its extension (`kit` picks one); `false` when none does. */
  create: (path: string, kit?: string) => Promise<boolean>
  /** Opens `path` in a tab, showing `view` in its editor when there is one. */
  open: (path: string, view?: KitOpenParams['view']) => void
}

const refused = (reason: 'not-found' | 'no-kit', message: string) => new KitRpcError(-32000, message, { reason })

/**
 * `host/open` from the kit editing `from` (KitLinks 1.0 OP2 to OP5): the linked workspace file
 * (`resolveKitLink`: the path decides, the `fileId` follows a rename) opens in a tab with its view (OP3); a missing one is `not-found`, unless `create` asks for a new
 * file, which a kit that creates its extension makes first (OP4, never replacing a file), else
 * `no-kit`. Kition opens files in tabs only, so `placement` `beside` opens a tab too.
 */
export async function openKitLink(from: string, params: KitOpenParams, opener: KitLinkOpener): Promise<KitOpenResult> {
  const [files, fileIds] = await Promise.all([opener.files(), params.link.fileId ? opener.fileIds() : {}])
  const target = resolveKitLink(params.link, from, files, fileIds)
  if (!target) throw refused('not-found', 'the link names no file of the workspace')
  if (!target.exists) {
    if (!params.create) throw refused('not-found', `${target.path} is not in the workspace`)
    if (!(await opener.create(target.path, params.create.kit))) throw refused('no-kit', `no kit makes .${extensionOf(target.path)} files`)
  }
  opener.open(target.path, params.view)
  return { opened: true }
}

/**
 * Writes a new document to `path`, made by the engine of a kit that creates its extension (`kit`,
 * when given, picks the kit), as the create menu makes one; replaces what is there (the runtime's
 * empty placeholder for an agent's `new_document`). False when no kit makes such files.
 */
export async function makeKitDocument(path: string, kit?: string): Promise<boolean> {
  const extension = extensionOf(path)
  const entry = creatableKits().find((candidate) => candidate.create.extension === extension && (!kit || candidate.embedded.kitId === kit))
  if (!entry) return false
  await createKitFile(KITION_KIT_HOST, entry.engine, path, entry.create.size)
  return true
}

/**
 * Kition's side of opening: the workspace's files from its tree, their file ids from the document
 * index (none when it does not read: the path alone decides), a new file made by the engine of
 * a kit that creates its extension (as the create menu makes one), and a tab opened by path, its
 * kit editor shown at `view`.
 */
export const KITION_LINK_OPENER: KitLinkOpener = {
  files: async () => flattenWorkspaceDocumentItems((await listWorkspaceDocuments()).items ?? []).map((item) => item.path),
  fileIds: async () => (await readDocumentIndex().catch(() => null))?.entries ?? {},
  create: async (path, kit) => {
    if (!(await makeKitDocument(path, kit))) return false
    window.dispatchEvent(new Event(WORKSPACE_RELOAD_EVENT))
    return true
  },
  open: (path, view) => {
    if (view) revealInKit(path, view)
    window.dispatchEvent(new CustomEvent('kition:workspace:open-path', { detail: { path } }))
  },
}
