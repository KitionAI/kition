import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'

const bridge = { CopiedImageFiles: vi.fn(), ClipboardPictures: vi.fn() }
vi.mock('@/services/desktopClient/bridge', () => ({ getDesktopBridge: () => bridge }))

import { useDesktopPaste } from './kitDesktopPaste'

const set = (platform: string) => Object.assign(window, { __KITION_DESKTOP__: { platform } })

/** A frame with the hook on it; `paste` sends its window a paste of `entries`. */
function framed() {
  const element = document.createElement('iframe')
  document.body.append(element)
  const shown = { current: element }
  const Watching = () => {
    useDesktopPaste(shown, 0)
    return null
  }
  const root = createRoot(document.createElement('div'))
  act(() => root.render(createElement(Watching)))
  const paste = (entries: Record<string, string>) => {
    const data = { files: [], types: Object.keys(entries), getData: (type: string) => entries[type] ?? '' }
    const kit = element.contentWindow as Window & typeof globalThis
    kit.document.body.dispatchEvent(Object.assign(new kit.Event('paste', { bubbles: true, cancelable: true }), { clipboardData: data }))
  }
  return { paste, stop: () => act(() => root.unmount()) }
}

describe('useDesktopPaste', () => {
  afterEach(() => {
    vi.clearAllMocks()
    delete (window as { __KITION_DESKTOP__?: unknown }).__KITION_DESKTOP__
    document.body.replaceChildren()
  })

  it('reads the pictures of a copied text on macOS and Windows, the copied files on Linux', () => {
    bridge.CopiedImageFiles.mockReturnValue(new Promise(() => undefined))
    bridge.ClipboardPictures.mockReturnValue(new Promise(() => undefined))
    for (const [platform, files, pictures] of [['darwin', 0, 1], ['windows', 0, 2], ['linux', 1, 2]] as const) {
      set(platform)
      const { paste, stop } = framed()
      paste({ 'text/plain': '/home/a/b.png' })
      paste({ 'text/html': '<img src="file:///tmp/a.png">' })
      expect([bridge.CopiedImageFiles.mock.calls.length, bridge.ClipboardPictures.mock.calls.length]).toEqual([files, pictures])
      stop()
      paste({ 'text/html': '<img src="file:///tmp/a.png">' })
      expect(bridge.ClipboardPictures).toHaveBeenCalledTimes(pictures)
    }
  })
})
