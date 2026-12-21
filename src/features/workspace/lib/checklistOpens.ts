import { recordOpenedDocument } from '@/services/desktopState'
import type { WorkspaceDocumentFormat } from '@/services/desktop'
import { kitForWorkspaceFormat } from '@/services/workspaceFormats'

/** How long the editor of a document the person opened may take to open it, and the open still count. */
const OPEN_WAIT_MS = 60_000

/**
 * The person opened or made a document of `format`: Getting Started's "open a file", and its kind
 * (the kit that edits it) for "a second kind of document" (kept on this computer only). A document
 * a kit edits counts once `editorOpens` answers that its editor opened it, so one that could not be
 * opened (missing, damaged: its tab says so) counts for nothing. A file the read-only Viewer shows
 * counts at once, as an opened file of no kind.
 */
export function recordOpenedOnceShown(format: WorkspaceDocumentFormat, editorOpens: (timeoutMs: number) => Promise<unknown>) {
  const kind = kitForWorkspaceFormat(format)?.name ?? null
  if (!kind) {
    void recordOpenedDocument(null)
    return
  }
  void editorOpens(OPEN_WAIT_MS).then((opened) => {
    if (opened) void recordOpenedDocument(kind)
  })
}
