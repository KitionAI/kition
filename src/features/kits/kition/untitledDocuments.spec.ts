import { afterEach, describe, expect, it, vi } from 'vitest'
import { forgetUntitledDocument, openExternalDocument, openUntitledDocument, readExternalDocument, registerUntitledSave, saveExternalDocument, saveUntitledDocument, untitledDocument, untitledDocumentPlaced, untitledDocumentSaved, untitledHasEdits, UNTITLED_OPEN_EVENT, UNTITLED_SAVED_EVENT } from './untitledDocuments'
import { openKitDocument } from './kitionFiles'
import { notify } from '@/lib/notify'

const encode = (text: string) => new TextEncoder().encode(text)

function listen(event: string) {
  const heard: unknown[] = []
  const listener = (each: Event) => heard.push((each as CustomEvent).detail)
  window.addEventListener(event, listener)
  return { heard, stop: () => window.removeEventListener(event, listener) }
}

describe('documents a kit made (KitFiles 1.2 FA19)', () => {
  const stops: Array<() => void> = []
  afterEach(() => stops.splice(0).forEach((stop) => stop()))

  it('opens bytes as a new tab in the kit that opens their extension, and keeps them only in memory', () => {
    const opened = listen(UNTITLED_OPEN_EVENT)
    stops.push(opened.stop)
    const bytes = encode('%PDF-1.7')
    expect(openUntitledDocument({ bytes, name: 'Report, pages 2-3.pdf' })).toBe(true)
    const [detail] = opened.heard as Array<{ id: string; name: string; format: string }>
    expect(detail).toMatchObject({ name: 'Report, pages 2-3.pdf', format: 'pdf' })
    const made = untitledDocument(detail!.id)!
    expect(new TextDecoder().decode(made.bytes)).toBe('%PDF-1.7')
    // A copy: the kit's buffer may be reused.
    bytes[0] = 0
    expect(new Uint8Array(made.bytes)[0]).toBe(37)
    forgetUntitledDocument(detail!.id)
    expect(untitledDocument(detail!.id)).toBeNull()
  })

  it('says once, when the document has a place, what the person is to know then', () => {
    const opened = listen(UNTITLED_OPEN_EVENT)
    stops.push(opened.stop)
    const told = vi.spyOn(notify, 'info').mockReturnValue('')
    const open = (name: string) => {
      openUntitledDocument({ bytes: encode('%PDF'), name, whenSaved: 'The versions stay.' })
      return untitledDocument((opened.heard.at(-1) as { id: string }).id)!
    }
    const [inside, outside] = [open('In.pdf'), open('Out.pdf')]
    expect(told).not.toHaveBeenCalled()
    untitledDocumentSaved(inside.id, 'exports/In.pdf')
    expect(told).toHaveBeenCalledTimes(1)
    untitledDocumentPlaced(outside, 'Out.pdf', outside.bytes, { external: 'file-9', version: 'v1' })
    untitledDocumentPlaced(outside, 'Out.pdf', outside.bytes, { external: 'file-9', version: 'v1' })
    expect(told.mock.calls.map(([text]) => text)).toEqual(['The versions stay.', 'The versions stay.'])
    forgetUntitledDocument(outside.id)
    told.mockRestore()
  })

  it('answers false for a type no kit of this build opens', () => {
    const opened = listen(UNTITLED_OPEN_EVENT)
    stops.push(opened.stop)
    expect(openUntitledDocument({ bytes: encode('x'), name: 'notes.unknownext' })).toBe(false)
    expect(opened.heard).toEqual([])
  })

  it('saves through its editor before its tab closes, and its tab becomes the saved file', async () => {
    const opened = listen(UNTITLED_OPEN_EVENT)
    const saved = listen(UNTITLED_SAVED_EVENT)
    stops.push(opened.stop, saved.stop)
    openUntitledDocument({ bytes: encode('%PDF'), name: 'Out.pdf' })
    const { id } = opened.heard[0] as { id: string }
    expect(await saveUntitledDocument(id)).toBe(false)
    const save = vi.fn(async () => true)
    const withdraw = registerUntitledSave(id, save)
    expect(await saveUntitledDocument(id)).toBe(true)
    withdraw()
    expect(await saveUntitledDocument(id)).toBe(false)
    untitledDocumentSaved(id, 'exports/Out.pdf')
    expect(saved.heard).toEqual([{ id, path: 'exports/Out.pdf' }])
    expect(untitledDocument(id)).toBeNull()
  })

  it('openKitDocument: bytes become an untitled tab, a workspace file its tab, a hidden or outside place nothing', async () => {
    const untitled = listen(UNTITLED_OPEN_EVENT)
    const paths = listen('kition:workspace:open-path')
    stops.push(untitled.stop, paths.stop)
    expect(await openKitDocument({ bytes: encode('%PDF'), name: 'A.pdf', placement: 'window', gesture: false })).toBe(true)
    expect(untitled.heard).toHaveLength(1)
    expect(await openKitDocument({ ref: 'in/a.pdf', name: 'a.pdf', placement: 'tab', gesture: true })).toBe(true)
    expect(await openKitDocument({ ref: '.kition/data/x.pdf', name: 'x.pdf', placement: 'tab', gesture: true })).toBe(false)
    expect(await openKitDocument({ ref: '.chosen/token/Out.pdf', name: 'Out.pdf', placement: 'tab', gesture: true })).toBe(false)
    expect(paths.heard).toEqual([{ path: 'in/a.pdf' }])
  })
})

describe('a file Open With opened from outside the workspace', () => {
  const stops: Array<() => void> = []
  afterEach(() => {
    stops.splice(0).forEach((stop) => stop())
    delete window.kitionDesktop
  })

  it('opens where it is in one tab, saves in its place, and asks before closing only with unsaved edits', async () => {
    const opened = listen(UNTITLED_OPEN_EVENT)
    stops.push(opened.stop)
    const written: Array<[string, string]> = []
    const forgotten: string[] = []
    window.kitionDesktop = {
      WriteExternalFile: async (token, bytes) => (written.push([token, new TextDecoder().decode(bytes)]), 'v2'),
      ForgetExternalFile: async (token) => void forgotten.push(token),
    }
    openExternalDocument({ token: 't1', name: 'Room.kscene', bytes: encode('scene').buffer as ArrayBuffer })
    // Opened again while its tab is open: the same tab, with the bytes it opened with.
    openExternalDocument({ token: 't1', name: 'Room.kscene', bytes: encode('newer').buffer as ArrayBuffer })
    const [first, second] = opened.heard as Array<{ id: string; name: string; format: string }>
    expect(second).toEqual(first)
    expect(first).toMatchObject({ name: 'Room.kscene' })
    const document = untitledDocument(first!.id)!
    expect(document.external).toBe('t1')
    expect(new TextDecoder().decode(document.bytes)).toBe('scene')
    // Nothing to lose until its editor has unsaved edits.
    expect(untitledHasEdits(first!.id)).toBe(false)
    let dirty = true
    registerUntitledSave(first!.id, async () => true, () => dirty)
    expect(untitledHasEdits(first!.id)).toBe(true)
    dirty = false
    expect(untitledHasEdits(first!.id)).toBe(false)
    await saveExternalDocument(document, encode('edited'))
    expect(written).toEqual([['t1', 'edited']])
    forgetUntitledDocument(first!.id)
    expect(forgotten).toEqual(['t1'])
    expect(untitledDocument(first!.id)).toBeNull()
  })

  it('reads the file as it is now with its version, and saves over the version its editor names', async () => {
    const calls: string[] = []
    window.kitionDesktop = {
      StampExternalFile: async (token) => (calls.push(`stamp ${token}`), 'v1'),
      ReadExternalFile: async (token) => (calls.push(`read ${token}`), encode('newer').buffer as ArrayBuffer),
      WriteExternalFile: async (token, _bytes, expected) => {
        calls.push(`write ${token} over ${expected}`)
        if (expected !== 'v1') throw new Error('WORKSPACE_SAVE_CONFLICT')
        return 'v2'
      },
    }
    const { id } = openExternalDocument({ token: 't2', name: 'Room.kscene', bytes: encode('as opened').buffer as ArrayBuffer })
    const document = untitledDocument(id)!
    const read = await readExternalDocument(document)
    expect([new TextDecoder().decode(read.bytes), read.stamp]).toEqual(['newer', 'v1'])
    expect(await saveExternalDocument(document, encode('mine'), 'v1')).toBe('v2')
    await expect(saveExternalDocument(document, encode('mine'), 'v0')).rejects.toThrow('WORKSPACE_SAVE_CONFLICT')
    // The version before the bytes, so a change between the two is seen at the next check.
    expect(calls).toEqual(['stamp t2', 'read t2', 'write t2 over v1', 'write t2 over v0'])
    forgetUntitledDocument(id)
  })

  it('reads the file once when it opens, and again once it has changed', async () => {
    const disk = { text: 'as opened', version: 'v1', reads: 0 }
    window.kitionDesktop = {
      StampExternalFile: async () => disk.version,
      ReadExternalFile: async () => (disk.reads++, encode(disk.text).buffer as ArrayBuffer),
    }
    const { id } = openExternalDocument({ token: 't3', name: 'Room.kscene', bytes: encode('as opened').buffer as ArrayBuffer, version: 'v1' })
    const document = untitledDocument(id)!
    const read = async () => {
      const { bytes, stamp } = await readExternalDocument(document)
      return [new TextDecoder().decode(bytes), stamp, disk.reads]
    }
    expect(await read()).toEqual(['as opened', 'v1', 0])
    // The editor has its own copy: it may take the buffer it was given.
    expect(await read()).toEqual(['as opened', 'v1', 0])
    Object.assign(disk, { text: 'theirs', version: 'v2' })
    expect(await read()).toEqual(['theirs', 'v2', 1])
    forgetUntitledDocument(id)
  })

  it('a document a kit made always has something to lose', () => {
    const opened = listen(UNTITLED_OPEN_EVENT)
    stops.push(opened.stop)
    openUntitledDocument({ bytes: encode('%PDF'), name: 'New.pdf' })
    const { id } = opened.heard[0] as { id: string }
    registerUntitledSave(id, async () => true, () => false)
    expect(untitledHasEdits(id)).toBe(true)
    forgetUntitledDocument(id)
  })
})
