import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { useWorkspaceChrome } from './useWorkspaceChrome'

const WIDTH_KEY = 'kition.document.sidebar.width.v1'

let container: HTMLDivElement
let root: Root | null = null
let renders = 0
let frames: FrameRequestCallback[] = []

function Probe() {
  renders += 1
  const chrome = useWorkspaceChrome()
  return createElement(
    'div',
    { className: 'document-workspace', 'data-width': chrome.workspaceSidebarWidth },
    createElement('button', { type: 'button', className: 'document-sidebar-resizer', onPointerDown: chrome.handleWorkspaceSidebarResize }),
  )
}

function pointer(type: string, clientX: number, target: EventTarget = window) {
  const event = new MouseEvent(type, { bubbles: true, cancelable: true, clientX, button: 0 })
  Object.defineProperty(event, 'pointerId', { value: 1 })
  target.dispatchEvent(event)
}

function runFrames() {
  const pending = frames
  frames = []
  for (const callback of pending) callback(performance.now())
}

beforeEach(() => {
  renders = 0
  frames = []
  localStorage.setItem(WIDTH_KEY, '300')
  vi.spyOn(window, 'requestAnimationFrame').mockImplementation((callback) => {
    frames.push(callback)
    return frames.length
  })
  vi.spyOn(window, 'cancelAnimationFrame').mockImplementation(() => {})
  HTMLElement.prototype.setPointerCapture = vi.fn()
  HTMLElement.prototype.releasePointerCapture = vi.fn()
  HTMLElement.prototype.hasPointerCapture = vi.fn(() => true)
  container = document.createElement('div')
  document.body.appendChild(container)
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  container.remove()
  localStorage.removeItem(WIDTH_KEY)
  document.documentElement.style.removeProperty('--app-sidebar-width')
  vi.restoreAllMocks()
})

describe('useWorkspaceChrome sidebar resize', () => {
  it('moves the sidebar edge once per frame without rendering, and commits the width once on release', async () => {
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(Probe))
    })
    const workspace = container.querySelector<HTMLElement>('.document-workspace')!
    const handle = container.querySelector<HTMLButtonElement>('.document-sidebar-resizer')!
    const setItem = vi.spyOn(Storage.prototype, 'setItem')
    const rendersBefore = renders

    act(() => pointer('pointerdown', 300, handle))
    expect(handle.setPointerCapture).toHaveBeenCalledWith(1)
    expect(document.querySelector('.pane-resize-shield')).not.toBeNull()
    expect(document.documentElement.dataset.paneResizing).toBe('true')

    act(() => {
      for (let x = 305; x <= 400; x += 5) pointer('pointermove', x)
    })
    // Twenty moves wait for one frame; nothing is rendered or stored.
    expect(frames).toHaveLength(1)
    expect(workspace.style.getPropertyValue('--app-sidebar-width')).toBe('')
    runFrames()
    expect(workspace.style.getPropertyValue('--app-sidebar-width')).toBe('400px')
    expect(document.documentElement.style.getPropertyValue('--app-sidebar-width')).toBe('400px')

    act(() => pointer('pointermove', 900))
    runFrames()
    // Clamped to the sidebar's maximum.
    expect(workspace.style.getPropertyValue('--app-sidebar-width')).toBe('480px')
    expect(renders).toBe(rendersBefore)
    expect(setItem).not.toHaveBeenCalledWith(WIDTH_KEY, expect.anything())

    await act(async () => pointer('pointerup', 900))
    expect(setItem).toHaveBeenCalledTimes(1)
    expect(setItem).toHaveBeenCalledWith(WIDTH_KEY, '480')
    expect(workspace.dataset.width).toBe('480')
    expect(document.querySelector('.pane-resize-shield')).toBeNull()
    expect(document.documentElement.dataset.paneResizing).toBeUndefined()
    expect(handle.dataset.dragging).toBeUndefined()

    // Moves after the release do nothing.
    act(() => pointer('pointermove', 250))
    expect(frames).toHaveLength(0)
  })
})
