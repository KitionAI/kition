import { describe, expect, it, vi } from 'vitest'
import { pastesImagePaths, watchCopiedImagePaste } from './kitCopiedFiles'

/** A clipboard's data as the page reads it. */
function clipboard(entries: Record<string, string>, files: File[] = []) {
  const data = new Map(Object.entries(entries))
  return {
    files,
    items: { add: (file: File) => files.push(file) },
    get types() {
      return [...data.keys(), ...(files.length ? ['Files'] : [])]
    },
    getData: (type: string) => data.get(type) ?? '',
    setData: (type: string, value: string) => void data.set(type, value),
  }
}
type Clipboard = ReturnType<typeof clipboard>

class FakePaste extends Event {
  clipboardData: Clipboard
  constructor(type: string, init: { clipboardData: Clipboard; bubbles?: boolean; cancelable?: boolean }) {
    super(type, init)
    this.clipboardData = init.clipboardData
  }
}

/** A kit's window: its own DataTransfer, File and ClipboardEvent; `seen` records what reaches the kit. */
function kitWindow() {
  const target = document.createElement('textarea')
  target.className = 'kui-text-sink'
  document.body.append(target)
  const kit = Object.assign(new EventTarget(), {
    DataTransfer: class {
      constructor() {
        return clipboard({})
      }
    },
    File,
    ClipboardEvent: FakePaste,
    document: { execCommand: vi.fn() },
  })
  const seen: Clipboard[] = []
  // The kit's own paste handler sits on its document, after the window's capture.
  target.addEventListener('paste', (event) => {
    seen.push((event as unknown as FakePaste).clipboardData)
    if ((event as unknown as FakePaste).clipboardData.files.length) event.preventDefault()
  })
  const paste = (data: Clipboard, on: Element = target) => {
    const event = new FakePaste('paste', { clipboardData: data, bubbles: true, cancelable: true })
    // The window's capture listener runs first, as in a browser.
    kit.dispatchEvent(Object.defineProperty(event, 'target', { value: on }))
    if (!event.defaultPrevented) on.dispatchEvent(new FakePaste('paste', { clipboardData: data, bubbles: true, cancelable: true }))
    return event
  }
  return { kit, target, seen, paste }
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 0))

describe('pastesImagePaths', () => {
  it('takes the paths and file addresses of copied images', () => {
    expect(pastesImagePaths(clipboard({ 'text/plain': '/home/a/图片/菜单_002.png' }) as unknown as DataTransfer)).toBe(true)
    expect(pastesImagePaths(clipboard({ 'text/uri-list': 'file:///home/a/b.JPG\r\nfile:///home/a/c.webp' }) as unknown as DataTransfer)).toBe(true)
  })

  it('leaves any other paste alone', () => {
    expect(pastesImagePaths(clipboard({ 'text/plain': 'hello' }) as unknown as DataTransfer)).toBe(false)
    expect(pastesImagePaths(clipboard({ 'text/plain': '/home/a/notes.txt' }) as unknown as DataTransfer)).toBe(false)
    expect(pastesImagePaths(clipboard({ 'text/plain': '/home/a/b.png\nsee this' }) as unknown as DataTransfer)).toBe(false)
    expect(pastesImagePaths(clipboard({ 'text/plain': '/a.png', 'text/html': '<img src="/a.png">' }) as unknown as DataTransfer)).toBe(false)
    expect(pastesImagePaths(clipboard({ 'text/plain': '/a.png' }, [new File([], 'a.png')]) as unknown as DataTransfer)).toBe(false)
    expect(pastesImagePaths(null)).toBe(false)
  })
})

describe('watchCopiedImagePaste', () => {
  it('pastes the copied images as files in place of their paths', async () => {
    const { kit, seen, paste } = kitWindow()
    const read = vi.fn().mockResolvedValue({ files: [{ name: '菜单_002.png', mime: 'image/png', bytes_base64: btoa('\x89PNG') }] })
    const stop = watchCopiedImagePaste(kit as unknown as Window, read)
    const original = paste(clipboard({ 'text/plain': '/home/a/图片/菜单_002.png' }))
    expect(original.defaultPrevented).toBe(true)
    await flush()
    expect(read).toHaveBeenCalledOnce()
    expect(seen).toHaveLength(1)
    const [file] = seen[0]!.files
    expect([file?.name, file?.type, file?.size]).toEqual(['菜单_002.png', 'image/png', 4])
    expect(seen[0]!.getData('text/plain')).toBe('')
    stop()
  })

  it('pastes the text as it was when the clipboard holds no copied image', async () => {
    const { kit, seen, paste } = kitWindow()
    const stop = watchCopiedImagePaste(kit as unknown as Window, vi.fn().mockResolvedValue({ files: [] }))
    paste(clipboard({ 'text/plain': '/home/a/b.png' }))
    await flush()
    expect(seen.map((data) => [data.files.length, data.getData('text/plain')])).toEqual([[0, '/home/a/b.png']])
    expect(kit.document.execCommand).toHaveBeenCalledWith('insertText', false, '/home/a/b.png')
    stop()
  })

  it('leaves a path pasted in a text field as text', async () => {
    const { kit, paste } = kitWindow()
    const read = vi.fn()
    const stop = watchCopiedImagePaste(kit as unknown as Window, read)
    const field = document.createElement('input')
    document.body.append(field)
    expect(paste(clipboard({ 'text/plain': '/home/a/b.png' }), field).defaultPrevented).toBe(false)
    expect(read).not.toHaveBeenCalled()
    stop()
  })
})
