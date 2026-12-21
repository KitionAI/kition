import { whenKitDocumentMounted, whenUntitledDocumentOpens } from '@/features/kits/public'
import { recordOpenedDocument } from '@/services/desktopState'
import type { WorkspaceDocumentFormat } from '@/services/desktop'
import { kitForWorkspaceFormat } from '@/services/workspaceFormats'
import { whenViewerShown, type ViewerSource } from './viewerShown'

/** How long the editor or Viewer of a document the person opened may take to show it, and the open still count. */
const OPEN_WAIT_MS = 60_000

/**
 * The person opened or made the document `source` of `format`: Getting Started's "open a file",
 * and its kind (the kit that edits it) for "a second kind of document" (kept on this computer
 * only). It counts once its editor opened it, or for a file no kit edits once the read-only Viewer
 * showed it, as an opened file of no kind; one that could not be opened or shown (missing, damaged:
 * its tab says so) counts for nothing. `signal` ends the wait: the workspace changed, or the
 * document was opened again (that open decides). Answers when the wait ended.
 */
export function recordOpenedOnceShown(format: WorkspaceDocumentFormat, source: ViewerSource, signal?: AbortSignal) {
  const kind = kitForWorkspaceFormat(format)?.name ?? null
  const shown: Promise<unknown> = !kind
    ? whenViewerShown(source, OPEN_WAIT_MS, signal)
    : 'path' in source
      ? whenKitDocumentMounted(source.path, OPEN_WAIT_MS, signal)
      : whenUntitledDocumentOpens(source.untitledId, OPEN_WAIT_MS)
  return shown.then((opened) => {
    if (opened) void recordOpenedDocument(kind)
  })
}
