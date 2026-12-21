/**
 * Which turns a chat saw end live: a turn/end that comes on the stream counts (also when the whole reply comes in one
 * piece, and when events went missing before it and the log read brings them), one read from the log, page by page,
 * never does; another workspace and a deleted chat forget it.
 */
import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import type { AgentStreamNotification } from '@/api/agentStream'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({ listAgentSessionEvents: vi.fn() }))

vi.mock('@/api/agent', () => ({
  answerAgentApproval: vi.fn(),
  listAgentSessionEvents: mocks.listAgentSessionEvents,
}))
vi.mock('@/services/desktopNotifications', () => ({ notifyFromAgentEvent: vi.fn() }))
vi.mock('@/services/desktopState', () => ({ recordAgentTaskDone: vi.fn() }))

const at = Date.parse('2026-12-01T10:00:00.000Z')
const events = (turn: number, from: number) => [
  { type: 'turn/start', turn },
  { type: 'step/start', turn, step: 1 },
  { type: 'user/message', turn, content: [{ type: 'text', text: 'Sum it' }], source: { kind: 'user' } },
  { type: 'assistant/message', turn, step: 1, content: 'Done.', stopReason: 'completed' },
  { type: 'turn/end', turn, reason: 'completed' },
].map((body, index) => ({ seq: from + index, at: at + index, ...body }))

const live = (event: object) => ({ jsonrpc: '2.0', method: 'session.event', params: { sessionId: '1', event } }) as unknown as AgentStreamNotification

async function mountReceipts() {
  const { useAgentReceipts } = await import('./useAgentReceipts')
  const latest: { current: any } = { current: null }
  function Harness() {
    latest.current = useAgentReceipts({ workspace: { root: '', generation: 0, deletedChats: new Set() }, onError: vi.fn() })
    return null
  }
  const container = document.createElement('div')
  const root = createRoot(container)
  await act(async () => root.render(createElement(Harness)))
  return { latest, unmount: () => act(async () => root.unmount()) }
}

describe('useAgentReceipts: turns that end live', () => {
  beforeEach(() => {
    vi.resetModules()
    mocks.listAgentSessionEvents.mockReset()
  })

  it('counts a turn/end from the stream, also when the whole reply comes at once', async () => {
    const { latest, unmount } = await mountReceipts()
    // Every event of the turn in one go, as agentStream hands over one chunk: React never renders it running.
    await act(async () => {
      for (const event of events(1, 0)) latest.current.receiveNotification(1, live(event), () => {})
    })
    expect(latest.current.agentSessionViews[1].turns.at(-1).reply).toBe('Done.')
    expect(latest.current.agentLiveTurnEnds[1]).toBe(1)
    await unmount()
  })

  it('counts a turn/end that came on the stream after a gap once the log read brings the turn in', async () => {
    const { latest, unmount } = await mountReceipts()
    const turn = events(1, 0)
    let read: (page: { items: unknown[] }) => void = () => {}
    mocks.listAgentSessionEvents
      .mockReturnValueOnce(new Promise((resolve) => { read = resolve }))
      .mockResolvedValue({ items: [] })
    await act(async () => {
      for (const event of turn.slice(0, 2)) latest.current.receiveNotification(1, live(event), () => {})
      // The reply went missing on the stream; its turn/end comes past the gap.
      latest.current.receiveNotification(1, live(turn[4]), () => {})
    })
    expect(latest.current.agentSessionViews[1].turns.at(-1).end).toBeFalsy()
    expect(latest.current.agentLiveTurnEnds[1]).toBeUndefined()

    await act(async () => {
      read({ items: turn.slice(2) })
      await Promise.resolve()
    })
    expect(latest.current.agentSessionViews[1].turns.at(-1).reply).toBe('Done.')
    expect(latest.current.agentLiveTurnEnds[1]).toBe(1)
    await unmount()
  })

  it('never counts a turn read from the log, on one page or across two', async () => {
    const { latest, unmount } = await mountReceipts()
    const logged = events(1, 0)
    mocks.listAgentSessionEvents
      .mockResolvedValueOnce({ items: logged.slice(0, 3) })
      .mockResolvedValueOnce({ items: logged.slice(3) })
      .mockResolvedValue({ items: [] })
    await act(async () => { await latest.current.syncSessionEvents(1) })
    await act(async () => { await latest.current.syncSessionEvents(1) })
    expect(latest.current.agentSessionViews[1].turns.at(-1).end).toBeTruthy()
    expect(latest.current.agentLiveTurnEnds[1]).toBeUndefined()

    // The next turn ends live; a deleted chat and another workspace forget it.
    await act(async () => {
      for (const event of events(2, 5)) latest.current.receiveNotification(1, live(event), () => {})
    })
    expect(latest.current.agentLiveTurnEnds[1]).toBe(2)
    await act(async () => latest.current.forgetReceipts(1))
    expect(latest.current.agentLiveTurnEnds[1]).toBeUndefined()
    await act(async () => {
      for (const event of events(1, 0)) latest.current.receiveNotification(3, live(event), () => {})
    })
    await act(async () => latest.current.resetReceipts())
    expect(latest.current.agentLiveTurnEnds).toEqual({})
    await unmount()
  })
})
