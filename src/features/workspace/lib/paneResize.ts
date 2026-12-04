import type { PointerEvent as ReactPointerEvent } from 'react'

/**
 * Drag to resize a pane from its edge.
 *
 * The drag never re-renders React: each pointer move only records the width, and one animation
 * frame writes it to the DOM through `apply` (CSS custom properties). The pane's owner gets the
 * final width once, in `commit`, when the pointer is released. The handle captures the pointer,
 * and a transparent shield covers the window while dragging, so kit frames (iframes) under the
 * pointer cannot swallow the moves; text selection is off until the drag ends.
 */
export type PaneResizeOptions = {
  startWidth: number
  /** 1 when the pane grows as the pointer moves right (a left pane), -1 for a right pane. */
  direction: 1 | -1
  clamp: (width: number) => number
  /** Writes `width` to the DOM; called at most once per animation frame, and once at the end. */
  apply: (width: number, handle: HTMLElement) => void
  /** The final width, once, when the drag ends. */
  commit: (width: number) => void
}

export const PANE_RESIZE_SHIELD_CLASS = 'pane-resize-shield'

export function startPaneResize(event: ReactPointerEvent<HTMLElement>, options: PaneResizeOptions) {
  if (event.button !== 0) return
  event.preventDefault()

  const handle = event.currentTarget
  const view = handle.ownerDocument.defaultView ?? window
  const doc = handle.ownerDocument
  const root = doc.documentElement
  const pointerId = event.pointerId
  const startX = event.clientX
  let width = options.clamp(options.startWidth)
  let frame = 0
  let ended = false

  const shield = doc.createElement('div')
  shield.className = PANE_RESIZE_SHIELD_CLASS
  shield.setAttribute('aria-hidden', 'true')
  shield.dataset.testid = 'pane-resize-shield'
  doc.body.appendChild(shield)
  root.dataset.paneResizing = 'true'
  handle.dataset.dragging = 'true'
  try {
    handle.setPointerCapture(pointerId)
  } catch {
    // The pointer is already gone (released before this ran): the shield still catches moves.
  }

  const flush = () => {
    frame = 0
    options.apply(width, handle)
  }

  const handleMove = (moveEvent: PointerEvent) => {
    if (moveEvent.pointerId !== undefined && moveEvent.pointerId !== pointerId) return
    width = options.clamp(options.startWidth + options.direction * (moveEvent.clientX - startX))
    if (!frame) frame = view.requestAnimationFrame(flush)
  }

  const end = (endEvent?: Event) => {
    if (ended) return
    if (endEvent && 'pointerId' in endEvent && endEvent.pointerId !== pointerId) return
    ended = true
    if (frame) view.cancelAnimationFrame(frame)
    frame = 0
    view.removeEventListener('pointermove', handleMove)
    view.removeEventListener('pointerup', end)
    view.removeEventListener('pointercancel', end)
    view.removeEventListener('blur', end)
    try {
      if (handle.hasPointerCapture(pointerId)) handle.releasePointerCapture(pointerId)
    } catch {
      // Already released.
    }
    shield.remove()
    delete root.dataset.paneResizing
    delete handle.dataset.dragging
    options.apply(width, handle)
    options.commit(width)
  }

  view.addEventListener('pointermove', handleMove)
  view.addEventListener('pointerup', end)
  view.addEventListener('pointercancel', end)
  view.addEventListener('blur', end)
}
