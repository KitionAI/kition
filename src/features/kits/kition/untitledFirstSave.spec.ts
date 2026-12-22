import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('./untitledDocuments', () => ({ untitledDocumentSaved: vi.fn() }))

import { untitledDocumentSaved } from './untitledDocuments'
import { untitledFirstSave } from './untitledFirstSave'

describe('the first save of an untitled document', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    vi.mocked(untitledDocumentSaved).mockClear()
  })
  afterEach(() => vi.useRealTimers())

  it("opens the file's tab only once the document's data is stored with it", async () => {
    const save = untitledFirstSave('one', () => true)
    expect(save.destination()).toBeUndefined()
    save.fileWritten('Notes/New.test')
    let stored: () => void = () => undefined
    const write = save.dataWrite(() => new Promise<void>((resolve) => { stored = resolve }))
    expect(save.destination()).toBe('Notes/New.test')
    save.kitSaved()
    await vi.advanceTimersByTimeAsync(10_000)
    expect(untitledDocumentSaved).not.toHaveBeenCalled()
    stored()
    await write
    await vi.advanceTimersByTimeAsync(0)
    expect(vi.mocked(untitledDocumentSaved).mock.calls).toEqual([['one', 'Notes/New.test']])
    expect(save.destination()).toBeUndefined()
  })

  it('opens it when the data was refused, when the kit wrote none, and when nothing was heard', async () => {
    const refused = untitledFirstSave('one', () => true)
    refused.fileWritten('A.test')
    await expect(refused.dataWrite(() => Promise.reject(new Error('no')))).rejects.toThrow('no')
    const none = untitledFirstSave('two', () => true)
    none.fileWritten('B.test')
    none.kitSaved()
    const quiet = untitledFirstSave('three', () => true)
    quiet.fileWritten('C.test')
    await vi.advanceTimersByTimeAsync(0)
    expect(vi.mocked(untitledDocumentSaved).mock.calls).toEqual([['one', 'A.test'], ['two', 'B.test']])
    await vi.advanceTimersByTimeAsync(5_001)
    expect(vi.mocked(untitledDocumentSaved).mock.calls.at(-1)).toEqual(['three', 'C.test'])
  })

  it('opens it at once for a kit that keeps no document data', async () => {
    untitledFirstSave('one', () => false).fileWritten('A.test')
    await vi.advanceTimersByTimeAsync(0)
    expect(vi.mocked(untitledDocumentSaved).mock.calls).toEqual([['one', 'A.test']])
  })
})
