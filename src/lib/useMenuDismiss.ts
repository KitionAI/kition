import { useEffect, useRef } from 'react'

/** The menus open now that a press beside them closes. */
let openMenus = 0

/**
 * Closes an open menu at a press outside it, at Escape, and when the window loses the focus.
 * `inside` says whether a pressed element belongs to the menu (or to what opened it).
 *
 * A press in a kit's editor (an iframe) is the frame's alone and never reaches this window, so while a
 * menu is open the frames take no pointer (`data-menu-open` on the root element, app/styles.css): the
 * press lands on what holds the frame, in this window.
 */
export function useMenuDismiss(open: boolean, inside: (target: Element) => boolean, onClose: () => void) {
  const latest = useRef({ inside, onClose })
  latest.current = { inside, onClose }

  useEffect(() => {
    if (!open) return undefined
    const handlePointerDown = (event: MouseEvent) => {
      if (event.target instanceof Element && latest.current.inside(event.target)) return
      latest.current.onClose()
    }
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') latest.current.onClose()
    }
    const handleBlur = () => latest.current.onClose()
    openMenus += 1
    document.documentElement.dataset.menuOpen = 'true'
    window.addEventListener('mousedown', handlePointerDown)
    window.addEventListener('keydown', handleKeyDown)
    window.addEventListener('blur', handleBlur)
    return () => {
      openMenus -= 1
      if (openMenus === 0) delete document.documentElement.dataset.menuOpen
      window.removeEventListener('mousedown', handlePointerDown)
      window.removeEventListener('keydown', handleKeyDown)
      window.removeEventListener('blur', handleBlur)
    }
  }, [open])
}
