/**
 * Which read-only Viewers show their file now, and who waits for one to: a file the Viewer shows
 * counts as opened (Getting Started) only once its picture, clip, sound, PDF or text loaded, so a
 * missing or unreadable file counts for nothing.
 */

/** A Viewer's file: a workspace file by its path, or a file from outside the workspace by its untitled document id. */
export type ViewerSource = { path: string } | { untitledId: string }

const keyOf = (source: ViewerSource) => ('path' in source ? `path:${source.path}` : `untitled:${source.untitledId}`)

/** The Viewers that show their file, by key: how many (a tab may mount its Viewer again). */
const shown = new Map<string, number>()
const waiters = new Map<string, Set<() => void>>()

/** The Viewer of `source` shows its file; answers the undo, for when it no longer does (closed, another file). */
export function markViewerShown(source: ViewerSource) {
  const key = keyOf(source)
  shown.set(key, (shown.get(key) ?? 0) + 1)
  const waiting = waiters.get(key)
  waiters.delete(key)
  waiting?.forEach((done) => done())
  let marked = true
  return () => {
    if (!marked) return
    marked = false
    const count = (shown.get(key) ?? 1) - 1
    if (count > 0) shown.set(key, count)
    else shown.delete(key)
  }
}

/**
 * Whether the Viewer of `source` shows its file within `timeoutMs`: at once when it does, `false`
 * when it did not in time or once `signal` aborts (the one who waits no longer wants it).
 */
export function whenViewerShown(source: ViewerSource, timeoutMs: number, signal?: AbortSignal): Promise<boolean> {
  const key = keyOf(source)
  if (shown.has(key)) return Promise.resolve(true)
  if (signal?.aborted) return Promise.resolve(false)
  return new Promise((resolve) => {
    const end = (result: boolean) => {
      window.clearTimeout(timer)
      signal?.removeEventListener('abort', abort)
      const waiting = waiters.get(key)
      waiting?.delete(done)
      if (waiting?.size === 0) waiters.delete(key)
      resolve(result)
    }
    const done = () => end(true)
    const abort = () => end(false)
    const timer = window.setTimeout(abort, timeoutMs)
    signal?.addEventListener('abort', abort, { once: true })
    const waiting = waiters.get(key) ?? new Set()
    waiting.add(done)
    waiters.set(key, waiting)
  })
}
