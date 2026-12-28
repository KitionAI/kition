/**
 * Pictures of a text copied in another application and pasted into a kit. A word processor's
 * HTML names its pictures by the addresses of its own temporary files, which no page can read
 * (WebKit gives the page the pictures without their addresses). The shell takes that paste, reads
 * the pictures from the clipboard's RTF of the same text, and pastes the HTML again with the
 * pictures in it. When the clipboard does not hold them after all, the paste goes on as it was.
 */
import type { ClipboardPicture } from '@/services/desktopClient/bridge'
import { isTextField } from './kitCopiedFiles'

const PICTURE = /<img\b(?:"[^"]*"|'[^']*'|[^'">])*>/gi
const SOURCE = /\ssrc\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))/i

/** Whether the picture `tag` (an `<img …>`) names one no page can read: another application's file, or nothing. */
function isLeftOut(tag: string): boolean {
  const source = SOURCE.exec(tag)
  const address = (source?.[1] ?? source?.[2] ?? source?.[3] ?? '').trim()
  return !/^(?:https?|data|blob):/i.test(address)
}

/** Whether `html` has pictures no page can read. */
export const leavesPictures = (html: string) => (html.match(PICTURE) ?? []).some(isLeftOut)

/**
 * `html` with the pictures no page can read taken from `pictures`, those of the whole text in its
 * order. Unless both count the same pictures, it is not known which is which: `html` as it was.
 */
export function withPictures(html: string, pictures: ReadonlyArray<ClipboardPicture | null>): string {
  if ((html.match(PICTURE) ?? []).length !== pictures.length) return html
  let index = 0
  return html.replace(PICTURE, (tag) => {
    const picture = pictures[index++]
    if (!picture || !isLeftOut(tag)) return tag
    return tag.replace(SOURCE, '').replace(/^<img/i, (name) => `${name} src="data:${picture.mime};base64,${picture.bytes_base64}"`)
  })
}

type KitWindow = Window & typeof globalThis

/**
 * Watches pastes in the kit's window `frame`; `read` answers the pictures of the text on the
 * clipboard. Answers the function that stops watching.
 */
export function watchPicturePaste(frame: Window, read: () => Promise<{ pictures: Array<ClipboardPicture | null> }>): () => void {
  const kit = frame as KitWindow
  const ours = new WeakSet<Event>()
  const paste = (event: Event) => {
    const data = (event as ClipboardEvent).clipboardData
    if (ours.has(event) || !data || isTextField(event.target) || !leavesPictures(data.getData('text/html'))) return
    const target = event.target as Element
    // The event's data is gone once this handler returns.
    const kept = data.types.filter((type) => type !== 'Files').map((type) => [type, data.getData(type)] as const)
    const files = Array.from(data.files)
    event.preventDefault()
    event.stopImmediatePropagation()
    void read()
      .then((answer) => answer.pictures, () => [])
      .then((pictures) => {
        const transfer = new kit.DataTransfer()
        for (const file of files) transfer.items.add(file)
        for (const [type, value] of kept) transfer.setData(type, type === 'text/html' ? withPictures(value, pictures) : value)
        const again = new kit.ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true })
        ours.add(again)
        target.dispatchEvent(again)
        // A kit that leaves a text paste to the browser gets the text typed in.
        const text = kept.find(([type]) => type === 'text/plain')?.[1]
        if (!again.defaultPrevented && text) kit.document.execCommand('insertText', false, text)
      })
  }
  kit.addEventListener('paste', paste, true)
  return () => kit.removeEventListener('paste', paste, true)
}
