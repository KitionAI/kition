/**
 * A kit's document leaving the workspace and coming back. In the workspace a document is unpacked: it refers to its
 * attachments as `kition-asset:<hash>` and their bytes are in the workspace's asset store. What is shared is packed:
 * File ▸ Send a Copy… (host service `file.sendCopy`) saves one file with the document, every asset it refers to and
 * every workspace file it links (its kit's `links/changed`, `kitLinks.ts`),
 * and opening such a file in the workspace unpacks it first. The packing itself is the desktop shell's
 * (`src-tauri/src/workspace/package.rs`); Kition names no kit here.
 */
import { notifyKitFileChanged } from '@/api/kits'
import { fileManagerContext } from '@/lib/fileManager'
import { notify } from '@/lib/notify'
import { getDesktopBridge } from '@/services/desktopClient/bridge'
import { sendWorkspaceCopy, servesWorkspaceCopies, unpackWorkspacePackage } from '@/services/desktopClient/assetStore'
import { inferWorkspaceItemFormat } from '@/services/workspaceFormats'

/** Kition's own text formats: a copy of one leaves as a ZIP any editor of the format reads, with plain links. */
const TEXT_FORMATS = new Set(['markdown', 'text', 'html'])

export function isTextDocument(path: string) {
  return TEXT_FORMATS.has(inferWorkspaceItemFormat(path))
}

type Translate = (key: string, options?: Record<string, unknown>) => string

/**
 * The `file.sendCopy` flow for the workspace file `path`, or undefined where Kition does not pack documents (the
 * browser preview). `beforePacking` saves the editor's unsaved changes, so the copy is the document as shown.
 */
export function kitSendCopy({ path, kitId, t, beforePacking, links }: { path: string; kitId: string; t: () => Translate; beforePacking: () => Promise<void>; links?: () => string[] }): (() => Promise<boolean>) | undefined {
  if (!servesWorkspaceCopies()) return undefined
  return async () => {
    const translate = t()
    try {
      await beforePacking()
      // The workspace files the document links (a film's media) go with it, as its kit reported them.
      const sent = await sendWorkspaceCopy({ path, kit: kitId, text: isTextDocument(path), links: links?.() ?? [], dialogTitle: translate('kitEditor.sendCopy.title') })
      if (!sent.path) return false
      // Show in Finder opens the folder the copy went to, with the copy selected.
      const token = sent.reveal
      const reveal = getDesktopBridge()?.RevealChosenFile
      // With the button the notice stays longer, so there is time to press it.
      const options = token && reveal ? [{ duration: 8000, action: { label: translate('kitEditor.sendCopy.reveal', fileManagerContext()), onClick: () => void reveal(token).catch(() => undefined) } }] : []
      const missing = sent.missing.length + (sent.unlinked?.length ?? 0)
      if (missing > 0) notify.warning(translate('kitEditor.sendCopy.missing', { name: sent.name, count: missing }), ...options)
      else notify.success(translate('kitEditor.sendCopy.saved', { name: sent.name }), ...options)
      return true
    } catch (error) {
      notify.error(translate('kitEditor.sendCopy.failed', { reason: error instanceof Error ? error.message : String(error) }))
      return false
    }
  }
}

/** Tells the person which folder holds the files `path` links that could not go where it looks for them (`aside`). */
export function warnLinkedAside(path: string, aside: string[] | undefined, t: Translate) {
  if (!aside?.length) return
  const folder = aside[0].split('/').slice(0, -1).join('/')
  notify.warning(t('kitEditor.linkedAside', { name: path.split('/').pop() ?? path, folder, count: aside.length }), { duration: 15_000 })
}

/** Tells the person that the comments and version history a sent copy carried did not come in with its document `path`. */
export function warnDataLeft(path: string, t: Translate) {
  notify.warning(t('kitEditor.dataLeft', { name: path.split('/').pop() ?? path }), { duration: 15_000 })
}

/**
 * Before a kit opens the workspace file `path`: when the file is a Kition package (a copy someone sent), its assets
 * go into the store, the comments part it carried into the document's data entry (the kit's KDM state read then hands
 * it over, and the kit brings the threads in), and the file becomes its document. Linked files that could not go where
 * the document looks for them are in a folder beside it, and the person is told. Answers whether it was a package.
 */
export async function unpackBeforeOpening(path: string, t: () => Translate): Promise<boolean> {
  const result = await unpackWorkspacePackage(path)
  if (!result.unpacked) return false
  warnLinkedAside(path, result.aside, t())
  notifyKitFileChanged(path)
  return true
}
