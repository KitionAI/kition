import { afterEach, describe, expect, it, vi } from 'vitest'
import { forgetUntitledDocument, registerUntitledSave, whenUntitledDocumentOpens } from './untitledDocuments'

afterEach(() => vi.useRealTimers())

describe('waiting for the editor of an untitled document', () => {
  it('answers true once its editor opens it, at once when it is open, and false when it does not open in time', async () => {
    const waiting = whenUntitledDocumentOpens('external-a')
    const withdraw = registerUntitledSave('external-a', async () => true)
    await expect(waiting).resolves.toBe(true)
    await expect(whenUntitledDocumentOpens('external-a')).resolves.toBe(true)
    withdraw()
    forgetUntitledDocument('external-a')

    vi.useFakeTimers()
    const never = whenUntitledDocumentOpens('external-b', 1000)
    vi.advanceTimersByTime(1000)
    await expect(never).resolves.toBe(false)
    // An editor that opens later does not answer the wait that ended.
    registerUntitledSave('external-b', async () => true)()
    forgetUntitledDocument('external-b')
  })

  it('answers false at once when the tab closes before its editor opened the file', async () => {
    vi.useFakeTimers()
    const waiting = whenUntitledDocumentOpens('external-c', 60_000)
    forgetUntitledDocument('external-c')
    await expect(waiting).resolves.toBe(false)
    // An editor that opens later does not answer the wait that ended.
    registerUntitledSave('external-c', async () => true)()
    forgetUntitledDocument('external-c')
  })
})
