import i18next from 'i18next'
import { extensionOf, sanitizeFileName, type KitConnection, type KitServiceParams } from '@kition/sdk/host'
import { KitRpcError } from '@kition/sdk/protocol'
import { WORKSPACE_RELOAD_EVENT } from '@/api/invalidation'
import { notifyKitFileChanged, writeKitFile } from '@/api/kits'
import { openWithUnsavedEdits } from './kitBridge'
import { saveFailureText } from './kitFailures'
import { visiblePath } from './kitionFiles'
import type { HeldDocumentData } from './kitionHost'
import { holdReplacedData, replacedDataUnchanged } from './replacedDocumentData'
import { untitledDocumentSaved } from './untitledDocuments'
import type { WorkspacePickRequest } from './WorkspaceFilePicker'

export const SAVE_AS_EVENT = 'kition:workspace:save-as'

/** `held`: the stored data of the file it replaces, as the person chose it; unset for a new file and for the document's own. */
type SaveDestination = { path: string; held?: HeldDocumentData; write: (bytes: ArrayBuffer) => Promise<void> }
type SaveAsDocument = {
  path: string
  kitId: string
  untitledId: string | null
  pick: (request: WorkspacePickRequest) => Promise<string[]>
  revision: () => number
}

const fileLimit = 2 ** 31 // PUT /kits/files

/** Why a Save As failed, in the interface language: the File menu's Save As shows it as a toast. */
function failure(key: 'saveAsSameFormat' | 'saveAsTooLarge' | 'saveAsDestinationUnsaved' | 'saveAsDestinationChanged' | 'saveAsNotSaved') {
  return i18next.t(`kitHost.${key}`, { ns: 'workspace' })
}

/** A single editor's Save As. A kit can hand over its bytes through the service. From the native
 * menu, document/save asks the running kit to serialize its own format, including unsaved edits. */
export function kitSaveAs({ path, kitId, untitledId, pick, revision }: SaveAsDocument) {
  let pending = false
  let destination: SaveDestination | null = null

  async function choose(name: string, extension: string, save: (target: SaveDestination) => Promise<void>) {
    if (pending) return { path: null }
    pending = true
    const startingRevision = revision()
    try {
      const suggested = sanitizeFileName(name)
      const suggestedName = extension && extensionOf(suggested) !== extension ? `${suggested}.${extension}` : suggested
      let replacement: string | undefined
      const [target] = await pick({
        purpose: i18next.t('kitHost.saveAs', { ns: 'workspace' }), mode: 'save', suggestedName, accept: extension ? [extension] : [],
        workspaceOnly: true, confirmReplacement: (selected) => { replacement = selected },
      })
      if (!target) return { path: null }
      if (!visiblePath(target) || (extension && extensionOf(target) !== extension)) throw new KitRpcError(-32000, failure('saveAsSameFormat'), { reason: 'not-allowed' })
      // Over the document's own file the editor holds what it read of it; an untitled document has read nothing.
      const replacesOther = replacement === target && (target !== path || untitledId !== null)
      const held = replacesOther ? await holdReplacedData(target, kitId).catch((error: unknown) => { throw new KitRpcError(-32000, saveFailureText(error), { reason: 'failed' }) }) : undefined
      const write = async (bytes: ArrayBuffer) => {
        if (bytes.byteLength > fileLimit) throw new KitRpcError(-32602, failure('saveAsTooLarge'))
        // An untitled document's path is only its name: a workspace file of that name is another document.
        if ((target !== path || untitledId !== null) && openWithUnsavedEdits(target)) throw new KitRpcError(-32000, failure('saveAsDestinationUnsaved'), { reason: 'not-allowed' })
        let unchanged = true
        try {
          unchanged = !held || (await replacedDataUnchanged(target, kitId, held))
          if (unchanged) await writeKitFile(target, new Uint8Array(bytes), replacement === target ? { document: target } : {})
        } catch (error) {
          throw new KitRpcError(-32000, saveFailureText(error), { reason: 'failed' })
        }
        if (!unchanged) throw new KitRpcError(-32000, failure('saveAsDestinationChanged'), { reason: 'not-allowed' })
      }
      await save({ path: target, held, write })
      notifyKitFileChanged(target)
      window.dispatchEvent(new CustomEvent(WORKSPACE_RELOAD_EVENT, { detail: { treeOnly: true } }))
      // Let the service reply before replacing its frame. Preserve any newer unsaved edits in
      // their source tab if an edit raced the picker or the write.
      window.setTimeout(() => {
        const replace = revision() === startingRevision
        if (untitledId && replace) untitledDocumentSaved(untitledId, target)
        else window.dispatchEvent(new CustomEvent('kition:workspace:open-path', { detail: { path: target, savedFrom: replace && !untitledId ? path : undefined } }))
      }, 0)
      return { path: target }
    } finally {
      pending = false
    }
  }

  return {
    service: ({ name, format, bytes }: KitServiceParams<'file.saveAs'>['params']) => {
      if (bytes.byteLength > fileLimit) throw new KitRpcError(-32602, failure('saveAsTooLarge'))
      return choose(name || path, format?.toLowerCase() || extensionOf(path), (target) => target.write(bytes))
    },
    menu: (connection: KitConnection) => choose(path, extensionOf(path), async (target) => {
      let written = false
      destination = { path: target.path, held: target.held, write: async (bytes) => { await target.write(bytes); written = true } }
      try {
        await connection.save()
        if (!written) throw new KitRpcError(-32000, failure('saveAsNotSaved'), { reason: 'failed' })
      } finally {
        destination = null
      }
    }),
    // Only host/write in save mode and its associated KDM state write use this destination. The
    // callers still validate the incoming path against the document that owns this session.
    destination: () => destination,
  }
}
