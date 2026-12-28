/** Pastes the desktop app's shell completes from the system clipboard, in the kit a frame shows. */
import { useEffect, type RefObject } from 'react'
import { getDesktopBridge } from '@/services/desktopClient/bridge'
import { watchPicturePaste } from './kitClipboardPictures'
import { watchCopiedImagePaste } from './kitCopiedFiles'

/** What this desktop app watches in a kit's window: copied image files on Linux, elsewhere the pictures of a copied text. */
function desktopPasteWatch(): ((frame: Window) => () => void) | null {
  const bridge = getDesktopBridge()
  const files = bridge?.CopiedImageFiles
  const pictures = bridge?.ClipboardPictures
  if (window.__KITION_DESKTOP__?.platform === 'linux') return files ? (frame) => watchCopiedImagePaste(frame, files) : null
  return pictures ? (frame) => watchPicturePaste(frame, pictures) : null
}

/** Watches pastes in the kit `frame` shows (`reopened` counts its reloads). */
export function useDesktopPaste(frame: RefObject<HTMLIFrameElement | null>, reopened: number) {
  useEffect(() => {
    const element = frame.current
    const watch = desktopPasteWatch()
    if (!element || !watch) return undefined
    let stop: (() => void) | null = null
    const attach = () => {
      stop?.()
      stop = element.contentWindow ? watch(element.contentWindow) : null
    }
    attach()
    element.addEventListener('load', attach)
    return () => {
      element.removeEventListener('load', attach)
      stop?.()
    }
  }, [frame, reopened])
}
