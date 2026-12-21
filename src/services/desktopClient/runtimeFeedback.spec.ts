// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { submitFeedbackReport } from './runtime'

afterEach(() => {
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  delete window.kitionDesktop
})

describe('feedback without the desktop shell', () => {
  it('sends the timestamp as Unix milliseconds and reads the time the service accepted it', async () => {
    const fetch = vi.fn().mockResolvedValue(new Response(JSON.stringify({ data: { ticketId: 'T-1', accepted_at: 1_766_225_000_123 } }), { status: 200 }))
    vi.stubGlobal('fetch', fetch)
    vi.spyOn(Date, 'now').mockReturnValue(1_766_225_000_000)
    await expect(submitFeedbackReport({ description: 'The export button does nothing.', contact_email: '' }))
      .resolves.toEqual({ ticket_id: 'T-1', accepted_at: '2025-12-20T10:03:20.123Z' })
    const body = JSON.parse(String(fetch.mock.calls[0]?.[1]?.body))
    expect(body.timestamp).toBe(1_766_225_000_000)
    expect(body.via).toBe('web')
  })

  it('says what happened when it fails: the status and the reason, or that the service was not reached', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response(JSON.stringify({ error: 'invalid JSON body' }), { status: 400 })))
    await expect(submitFeedbackReport({ description: 'The export button does nothing.' })).rejects.toThrow('status 400: invalid JSON body')
    vi.stubGlobal('fetch', vi.fn().mockRejectedValue(new TypeError('Failed to fetch')))
    await expect(submitFeedbackReport({ description: 'The export button does nothing.' })).rejects.toThrow('network: Failed to fetch')
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response(JSON.stringify({ data: {} }), { status: 200 })))
    await expect(submitFeedbackReport({ description: 'The export button does nothing.' })).rejects.toThrow(/^invalid: /)
  })
})

describe('feedback without the desktop shell, at its limits', () => {
  it('gives up after 15 seconds without an answer, and says it timed out', async () => {
    vi.useFakeTimers()
    try {
      vi.stubGlobal('fetch', vi.fn((_url: string, init: RequestInit) => new Promise((_, reject) => {
        init.signal?.addEventListener('abort', () => reject(new DOMException('The operation was aborted.', 'AbortError')))
      })))
      const sending = submitFeedbackReport({ description: 'The export button does nothing.' })
      const outcome = expect(sending).rejects.toThrow(/^timeout: /)
      await vi.advanceTimersByTimeAsync(14_999)
      await vi.advanceTimersByTimeAsync(1)
      await outcome
    } finally {
      vi.useRealTimers()
    }
  })

  it('reads only a time in whole milliseconds the renderer can hold', async () => {
    for (const accepted of [1e300, 8.64e15 + 1, 1.5, -1, 0, '2025-12-20T10:03:20.123Z', null]) {
      vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response(JSON.stringify({ data: { ticketId: 'T-2', accepted_at: accepted } }), { status: 200 })))
      await expect(submitFeedbackReport({ description: 'The export button does nothing.' }), String(accepted))
        .resolves.toEqual({ ticket_id: 'T-2', accepted_at: '' })
    }
  })
})
