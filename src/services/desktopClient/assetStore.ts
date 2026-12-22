/**
 * The workspace's asset store: the attachments documents refer to as `kition-asset:<sha256>`, shared by every
 * document and kit of the workspace (Kit UI protocol host services `asset.put` and `asset.get`). The desktop shell
 * keeps them in `.kition/objects/sha256/` and packs a document with them to send a copy, or unpacks such a package
 * when it is opened. Without a desktop bridge the browser preview keeps assets in memory for the page's life (no
 * packages there).
 */
import { getDesktopBridge, type WorkspaceCopyResult, type WorkspaceUnpackResult } from './bridge'
import { takeDownload, withCarriedBytes } from './transfers'

export type { WorkspaceCopyResult, WorkspaceUnpackResult } from './bridge'

/** An asset's bytes and type. */
export type StoredAsset = { bytes: ArrayBuffer; mime: string }

const ASSET_HASH = /^[0-9a-f]{64}$/
const memory = new Map<string, StoredAsset>()

function base64ToArrayBuffer(text: string): ArrayBuffer {
  const binary = atob(text)
  const bytes = new Uint8Array(binary.length)
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index)
  return bytes.buffer
}

/** The lowercase hex SHA-256 of `bytes`. */
export async function sha256Hex(bytes: ArrayBuffer | Uint8Array): Promise<string> {
  const digest = await crypto.subtle.digest('SHA-256', bytes instanceof Uint8Array ? bytes.slice() : bytes)
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, '0')).join('')
}

/** Keeps `bytes` as `mime` and answers their hash; bytes the store has already are not written again. */
export async function putAsset(bytes: ArrayBuffer, mime: string): Promise<string> {
  const view = new Uint8Array(bytes)
  const hash = await sha256Hex(view)
  const bridge = getDesktopBridge()
  const put = bridge?.PutAsset
  if (put) {
    const answer = await withCarriedBytes(async (carry) => put({ ...(await carry(view, 'bytes_base64', 'bytes_upload')), mime, hash }))
    if (answer?.hash !== hash) throw new Error('the asset store answered another hash')
    return hash
  }
  if (!memory.has(hash)) memory.set(hash, { bytes: view.slice().buffer, mime })
  return hash
}

/** The asset named `hash`, or `null` when the store does not have it. */
export async function getAsset(hash: string): Promise<StoredAsset | null> {
  if (!ASSET_HASH.test(hash)) return null
  const bridge = getDesktopBridge()
  if (bridge?.GetAsset) {
    const answer = await bridge.GetAsset({ hash })
    if (!answer) return null
    const large = answer.bytes_download
    return { bytes: large ? await takeDownload(large) : base64ToArrayBuffer(answer.bytes_base64 ?? ''), mime: answer.mime }
  }
  const kept = memory.get(hash)
  return kept ? { bytes: kept.bytes.slice(0), mime: kept.mime } : null
}

/** Whether this Kition packs documents to send a copy (the desktop app). */
export function servesWorkspaceCopies(): boolean {
  return Boolean(getDesktopBridge()?.SendWorkspaceCopy)
}

/**
 * Packs the workspace file `path` (a `kit` document) with every asset it refers to and saves the package where the
 * person chooses. A `text` document leaves as `<name>.zip` that any editor of its format reads.
 */
export async function sendWorkspaceCopy(request: { path: string; kit: string; text: boolean; links?: string[]; dialogTitle: string }): Promise<WorkspaceCopyResult> {
  const bridge = getDesktopBridge()
  if (!bridge?.SendWorkspaceCopy) throw new Error('sending a copy needs the desktop app')
  return bridge.SendWorkspaceCopy({ path: request.path, kit: request.kit, text: request.text, ...(request.links?.length ? { links: request.links } : {}), dialog_title: request.dialogTitle })
}

/**
 * Unpacks the workspace file `path` in place when it is a Kition package (its assets into the store, the file
 * replaced by its document); any other file is left as it is. Without the desktop app nothing is unpacked.
 */
export async function unpackWorkspacePackage(path: string): Promise<WorkspaceUnpackResult> {
  const bridge = getDesktopBridge()
  if (!bridge?.UnpackWorkspacePackage) return { unpacked: false }
  return bridge.UnpackWorkspacePackage({ path })
}

/** Forgets the browser preview's assets (tests). */
export function clearMemoryAssets() {
  memory.clear()
}
