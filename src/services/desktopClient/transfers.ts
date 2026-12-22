/**
 * Bytes between the page and the desktop shell. A request is JSON, where bytes are base64 text: a third larger, built
 * and read on the page's own thread, and refused once it passes the engine's longest string (about 384 MB of bytes in
 * Chromium). So more than `INLINE_BYTES` travel beside the request, raw (src-tauri/src/transfers.rs): sent in pieces
 * the request then names (`<name>_upload`), or taken after an answer that names them (`<name>_download`).
 */
import { getDesktopBridge } from './bridge'
import { uint8ArrayToBase64 } from './base64'

/** Bytes up to this many stay in the JSON (the shell's `INLINE_MAX`). Photographs are over it: a presentation's hundred, turned into text, made the page stutter for seconds. */
export const INLINE_BYTES = 256 << 10
/** What one piece of an upload carries. */
const PIECE_BYTES = 8 << 20

/** The file the person gave could not be read (it went away, or may not be read). */
export class UnreadableFileError extends Error {}

/** The bytes of `source` from `start` to `end`. */
async function piece(source: Blob | Uint8Array, start: number, end: number) {
  if (source instanceof Uint8Array) return source.subarray(start, end)
  try {
    return new Uint8Array(await source.slice(start, end).arrayBuffer())
  } catch (error) {
    throw new UnreadableFileError(String((error as Error)?.message ?? error))
  }
}

const sizeOf = (source: Blob | Uint8Array) => (source instanceof Uint8Array ? source.byteLength : source.size)

/** Sends `source` to the shell a piece at a time, so a large file is never held whole; answers its token. */
async function upload(source: Blob | Uint8Array): Promise<string> {
  const bridge = getDesktopBridge()
  if (!bridge?.BeginUpload || !bridge.WriteUpload) throw new Error('sending a large file needs the desktop app')
  const token = await bridge.BeginUpload()
  try {
    for (let start = 0; start < sizeOf(source); start += PIECE_BYTES) {
      await bridge.WriteUpload(token, await piece(source, start, start + PIECE_BYTES))
    }
    return token
  } catch (error) {
    await bridge.ForgetUpload?.(token).catch(() => undefined)
    throw error
  }
}

/** `source` as a request's fields: base64 under `inline`, or, when it is large, its upload under `beside`. */
type Carry = (source: Blob | Uint8Array, inline: string, beside: string) => Promise<Record<string, string>>

/** Runs `send` with the way to put bytes in its request; an upload the shell did not take is dropped after it. */
export async function withCarriedBytes<T>(send: (carry: Carry) => Promise<T>): Promise<T> {
  const tokens: string[] = []
  const large = Boolean(getDesktopBridge()?.BeginUpload)
  try {
    return await send(async (source, inline, beside) => {
      if (!large || sizeOf(source) <= INLINE_BYTES) return { [inline]: uint8ArrayToBase64(await piece(source, 0, sizeOf(source))) }
      const token = await upload(source)
      tokens.push(token)
      return { [beside]: token }
    })
  } finally {
    for (const token of tokens) getDesktopBridge()?.ForgetUpload?.(token).catch(() => undefined)
  }
}

/** The bytes an answer said it holds under `token`; the shell gives them once. */
export async function takeDownload(token: string): Promise<ArrayBuffer> {
  const take = getDesktopBridge()?.TakeDownload
  if (!take) throw new Error('a large answer needs the desktop app')
  return take(token)
}
