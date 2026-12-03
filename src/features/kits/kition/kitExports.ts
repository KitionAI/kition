import type { KitOpenParams } from '@kition/sdk/host'
import { WORKSPACE_RELOAD_EVENT } from '@/api/invalidation'
import { inferWorkspaceItemFormat, kitForWorkspaceFormat } from '@/services/workspaceFormats'

/**
 * The files a kit frame exported in this session (`host/write` in mode `export`, the kit's `host.exportFile`), and the
 * one way a kit continues in one of them: "Save as <the kit's own format>" (Doc's Save as Kition Document with a
 * `.docx` open, Sheet's Save as Kition Sheet with a workbook open) writes the new file beside the document through
 * `host.exportFile`, then asks to open the path it answered (`host/open` with `link.path`, placement `tab`). When that
 * file is one this frame exported, with no edit to the document since, and the same kit edits it, Kition shows it in
 * this tab in the document's place, as Save As does: the person goes on editing the new file, and the file the tab
 * showed stays as it was last saved. Any other `host/open` (another file, a file of another kit, an edit since the
 * export, placement `beside`) opens a tab as a link does.
 */
export type KitExports = {
  /** Every file the frame exported, as the host wrote it (File ▸ Reveal of an export checks against these). */
  paths: ReadonlySet<string>
  /** Records an export the host wrote at the workspace path `path`. */
  add: (path: string) => void
  /** The exported file `params` asks to open in place of `from`, the frame's document; null when it opens as a link. */
  replacement: (params: KitOpenParams, from: string) => string | null
}

/** The workspace path `link` names from the document at `from` (a leading `/` from the root); null above the root. */
function linkedPath(link: string, from: string) {
  const parts = link.startsWith('/') ? [] : from.split('/').slice(0, -1)
  for (const part of link.replace(/\\/g, '/').split('/')) {
    if (!part || part === '.') continue
    if (part === '..') {
      if (!parts.length) return null
      parts.pop()
    } else parts.push(part)
  }
  return parts.length ? parts.join('/') : null
}

/** The id of the kit of this build that edits (or views) the workspace file at `path`. */
const kitOfPath = (path: string) => kitForWorkspaceFormat(inferWorkspaceItemFormat(path), { views: true })?.id

export function kitExports({ kitId, revision, kitOf = kitOfPath }: { kitId: string; revision: () => number; kitOf?: (path: string) => string | undefined }): KitExports {
  const paths = new Set<string>()
  const exportedAt = new Map<string, number>()
  return {
    paths,
    add: (path) => {
      paths.add(path)
      exportedAt.set(path, revision())
    },
    replacement: (params, from) => {
      if (params.placement === 'beside' || !params.link.path) return null
      const target = linkedPath(params.link.path, from)
      if (!target || target === from || exportedAt.get(target) !== revision()) return null
      return kitOf(target) === kitId ? target : null
    },
  }
}

/** Shows the workspace file `target` in the tab of `from`, which closes (as Save As does); after the kit has its answer. */
export function openInPlace(target: string, from: string) {
  window.dispatchEvent(new CustomEvent(WORKSPACE_RELOAD_EVENT, { detail: { treeOnly: true } }))
  window.setTimeout(() => window.dispatchEvent(new CustomEvent('kition:workspace:open-path', { detail: { path: target, savedFrom: from } })), 0)
}
