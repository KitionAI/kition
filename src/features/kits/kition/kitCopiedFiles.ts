/**
 * Image files copied in the file manager and pasted into a kit. Linux's webview gives the page
 * only their paths, as text, so a kit would paste `/home/<user>/Pictures/a.png` as text. The shell
 * takes that paste, reads the copied images from the system clipboard, and pastes them into the
 * kit as files, the way macOS and Windows paste them. When the clipboard holds no copied image
 * after all, the text is pasted as it was.
 */
import { useEffect, type RefObject } from 'react'
import { getDesktopBridge, type CopiedImageFile } from '@/services/desktopClient/bridge'

const IMAGE = /\.(png|jpe?g|gif|webp|svg|avif|bmp)$/i

/** Whether a paste carries the paths of copied image files in place of the files. */
export function pastesImagePaths(data: DataTransfer | null): boolean {
  if (!data || data.files.length > 0 || data.getData('text/html')) return false
  const lines = (data.getData('text/uri-list') || data.getData('text/plain'))
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line && !line.startsWith('#'))
  return lines.length > 0 && lines.every((line) => (line.startsWith('/') || line.startsWith('file://')) && IMAGE.test(line))
}

function bytesOf(base64: string): Uint8Array<ArrayBuffer> {
  const binary = atob(base64)
  const bytes = new Uint8Array(binary.length)
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index)
  return bytes
}

/** A field the person types in (not a kit's own text sink): a pasted path stays text there. */
function isTextField(target: EventTarget | null): boolean {
  const element = target as Element | null
  if (!element || typeof element.closest !== 'function') return false
  const field = element.closest('input, textarea, [contenteditable=""], [contenteditable="true"]')
  return Boolean(field && !field.classList.contains('kui-text-sink'))
}

type KitWindow = Window & typeof globalThis

/**
 * Watches pastes in the kit's window `frame`; `read` answers the copied image files. Answers the
 * function that stops watching.
 */
export function watchCopiedImagePaste(frame: Window, read: () => Promise<{ files: CopiedImageFile[] }>): () => void {
  const kit = frame as KitWindow
  const ours = new WeakSet<Event>()
  const paste = (event: Event) => {
    const data = (event as ClipboardEvent).clipboardData
    if (ours.has(event) || !pastesImagePaths(data) || isTextField(event.target)) return
    const target = event.target as Element
    const kept = (data?.types ?? []).filter((type) => type !== 'Files').map((type) => [type, data?.getData(type) ?? ''] as const)
    event.preventDefault()
    event.stopImmediatePropagation()
    void read()
      .then((answer) => answer.files, () => [] as CopiedImageFile[])
      .then((files) => {
        const transfer = new kit.DataTransfer()
        for (const file of files) transfer.items.add(new kit.File([bytesOf(file.bytes_base64)], file.name, { type: file.mime }))
        if (!files.length) for (const [type, value] of kept) transfer.setData(type, value)
        const again = new kit.ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true })
        ours.add(again)
        target.dispatchEvent(again)
        // A kit that leaves a text paste to the browser gets the text typed in.
        const text = kept.find(([type]) => type === 'text/plain')?.[1]
        if (!files.length && !again.defaultPrevented && text) kit.document.execCommand('insertText', false, text)
      })
  }
  kit.addEventListener('paste', paste, true)
  return () => kit.removeEventListener('paste', paste, true)
}

/** On Linux's desktop app, watches pastes in the kit `frame` shows (`reopened` counts its reloads). */
export function useCopiedImagePaste(frame: RefObject<HTMLIFrameElement | null>, reopened: number) {
  useEffect(() => {
    const element = frame.current
    const read = getDesktopBridge()?.CopiedImageFiles
    if (!element || !read || window.__KITION_DESKTOP__?.platform !== 'linux') return undefined
    let stop: (() => void) | null = null
    const attach = () => {
      stop?.()
      stop = element.contentWindow ? watchCopiedImagePaste(element.contentWindow, read) : null
    }
    attach()
    element.addEventListener('load', attach)
    return () => {
      element.removeEventListener('load', attach)
      stop?.()
    }
  }, [frame, reopened])
}
