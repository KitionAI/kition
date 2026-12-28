import { describe, expect, it, vi } from 'vitest'
import { leavesPictures, watchPicturePaste, withPictures } from './kitClipboardPictures'

const FILE = '<img width="120"  height="80"  src="file:////Users/a/Library/Data/tmp/ksohtml//wps1.jpg" >'
const PNG = { mime: 'image/png', bytes_base64: 'iVBORw0K' }
const JPEG = { mime: 'image/jpeg', bytes_base64: '/9j/' }

describe('leavesPictures', () => {
  it('finds pictures the page cannot read', () => {
    expect(leavesPictures(`<p>a</p>${FILE}`)).toBe(true)
    // WebKit gives a page such a picture without its address.
    expect(leavesPictures('<img width="120" height="80">')).toBe(true)
    expect(leavesPictures("<IMG SRC='file:///C:/Temp/msohtmlclip1/01/clip_image002.png'>")).toBe(true)
  })

  it('leaves any other HTML alone', () => {
    expect(leavesPictures('<p>text</p>')).toBe(false)
    expect(leavesPictures('<img src="https://example.com/a.png"><img src="data:image/png;base64,AAAA">')).toBe(false)
    expect(leavesPictures('')).toBe(false)
  })
})

describe('withPictures', () => {
  it('puts the pictures in, in order, and keeps their size', () => {
    expect(withPictures(`<p>${FILE}</p><img alt="a > b" height="3">`, [PNG, JPEG])).toBe(
      '<p><img src="data:image/png;base64,iVBORw0K" width="120"  height="80"  ></p><img src="data:image/jpeg;base64,/9j/" alt="a > b" height="3">',
    )
  })

  it('counts the pictures that have an address of their own, and keeps them', () => {
    const web = '<img src="https://example.com/a.png">'
    expect(withPictures(`${web}<img src="file:///b.png">`, [JPEG, PNG])).toBe(`${web}<img src="data:image/png;base64,iVBORw0K">`)
  })

  it('leaves a picture no page shows, and everything when the counts differ', () => {
    expect(withPictures(`${FILE}<img>`, [null, PNG])).toBe(`${FILE}<img src="data:image/png;base64,iVBORw0K">`)
    expect(withPictures(FILE, [])).toBe(FILE)
    expect(withPictures(FILE, [PNG, PNG])).toBe(FILE)
  })
})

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

/** A kit's window; `seen` records the pastes that reach the kit. */
function kitWindow() {
  const sink = document.createElement('textarea')
  sink.className = 'kui-text-sink'
  document.body.append(sink)
  const kit = Object.assign(new EventTarget(), {
    DataTransfer: class {
      constructor() {
        return clipboard({})
      }
    },
    ClipboardEvent: FakePaste,
    document: { execCommand: vi.fn() },
  })
  const seen: Clipboard[] = []
  sink.addEventListener('paste', (event) => {
    seen.push((event as unknown as FakePaste).clipboardData)
    event.preventDefault()
  })
  /** The paste at the window, before the kit's own handlers. */
  const paste = (data: Clipboard, on: Element = sink) => {
    const event = new FakePaste('paste', { clipboardData: data, bubbles: true, cancelable: true })
    kit.dispatchEvent(Object.defineProperty(event, 'target', { value: on }))
    return event
  }
  return { kit, seen, paste }
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 0))

describe('watchPicturePaste', () => {
  it('pastes the text again with its pictures', async () => {
    const { kit, seen, paste } = kitWindow()
    const read = vi.fn().mockResolvedValue({ pictures: [PNG] })
    const stop = watchPicturePaste(kit as unknown as Window, read)
    const preview = new File(['x'], 'preview.png', { type: 'image/png' })
    expect(paste(clipboard({ 'text/plain': 'a', 'text/html': `<p>a</p>${FILE}` }, [preview])).defaultPrevented).toBe(true)
    await flush()
    expect(read).toHaveBeenCalledOnce()
    expect(seen).toHaveLength(1)
    expect(seen[0]!.getData('text/html')).toContain('src="data:image/png;base64,iVBORw0K"')
    expect(seen[0]!.getData('text/plain')).toBe('a')
    expect(seen[0]!.files).toEqual([preview])
    expect(kit.document.execCommand).not.toHaveBeenCalled()
    stop()
  })

  it('pastes the text as it was when the pictures cannot be read', async () => {
    const { kit, seen, paste } = kitWindow()
    const stop = watchPicturePaste(kit as unknown as Window, vi.fn().mockRejectedValue(new Error('no clipboard')))
    paste(clipboard({ 'text/plain': 'a', 'text/html': FILE }))
    await flush()
    expect(seen.map((data) => [data.getData('text/plain'), data.getData('text/html')])).toEqual([['a', FILE]])
    stop()
  })

  it('leaves other pastes, and those in a text field, to the kit', () => {
    const { kit, paste } = kitWindow()
    const read = vi.fn()
    const stop = watchPicturePaste(kit as unknown as Window, read)
    const field = document.createElement('textarea')
    document.body.append(field)
    expect(paste(clipboard({ 'text/plain': 'a', 'text/html': '<p>a</p>' })).defaultPrevented).toBe(false)
    expect(paste(clipboard({ 'text/plain': 'a', 'text/html': FILE }), field).defaultPrevented).toBe(false)
    expect(paste(clipboard({}, [new File([], 'a.png')])).defaultPrevented).toBe(false)
    expect(read).not.toHaveBeenCalled()
    stop()
  })
})
