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
  })
})
