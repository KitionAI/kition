/**
 * The files the person opened last in each workspace, newest first, kept in this window's storage
 * (on this computer only) for the workspace's home.
 */

const KEY = 'kition.document.recent-files.v1'
/** Files kept per workspace, and workspaces kept. */
const PER_WORKSPACE = 10
const WORKSPACES = 20

type RecentFiles = Record<string, string[]>

function readAll(): RecentFiles {
  try {
    const stored: unknown = JSON.parse(window.localStorage.getItem(KEY) ?? 'null')
    if (!stored || typeof stored !== 'object' || Array.isArray(stored)) return {}
    const all: RecentFiles = {}
    for (const [root, paths] of Object.entries(stored)) {
      if (Array.isArray(paths)) all[root] = paths.filter((path): path is string => typeof path === 'string' && Boolean(path))
    }
    return all
  } catch {
    return {}
  }
}

/** The files opened last in workspace `rootPath`, newest first. */
export function readRecentFiles(rootPath: string): string[] {
  if (!rootPath) return []
  return readAll()[rootPath] ?? []
}

/** Puts `path` first in workspace `rootPath`'s recent files; answers the new list. */
export function rememberRecentFile(rootPath: string, path: string): string[] {
  if (!rootPath || !path) return readRecentFiles(rootPath)
  const all = readAll()
  const next = [path, ...(all[rootPath] ?? []).filter((each) => each !== path)].slice(0, PER_WORKSPACE)
  // The workspace just used goes last in the object, so the oldest ones are dropped first.
  delete all[rootPath]
  all[rootPath] = next
  const roots = Object.keys(all)
  for (const old of roots.slice(0, Math.max(0, roots.length - WORKSPACES))) delete all[old]
  try {
    window.localStorage.setItem(KEY, JSON.stringify(all))
  } catch {
    // Storage is full or off: the list lasts as long as the window.
  }
  return next
}

/** A recent file the workspace's home lists. */
export type RecentFile = { path: string; name: string; folder: string }

/** The first `limit` of `paths` that are still files of the workspace (`files`), with their names. */
export function recentWorkspaceFiles(paths: readonly string[], files: ReadonlyArray<{ type: string; path: string; name: string }>, limit = 5): RecentFile[] {
  const byPath = new Map(files.filter((file) => file.type === 'file').map((file) => [file.path, file]))
  return paths.flatMap((path) => {
    const file = byPath.get(path)
    if (!file) return []
    const slash = path.lastIndexOf('/')
    return [{ path, name: file.name, folder: slash > 0 ? path.slice(0, slash) : '' }]
  }).slice(0, limit)
}
