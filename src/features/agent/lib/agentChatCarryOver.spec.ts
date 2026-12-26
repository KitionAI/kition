import { beforeEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({ listAgentSessions: vi.fn(), updateAgentSession: vi.fn() }))

vi.mock('@/api/agent', () => mocks)

import { carryOverChatNames } from './agentChatCarryOver'

const key = 'kition.agent.chat-index.v1'
const keep = (kept: unknown) => window.localStorage.setItem(key, JSON.stringify(kept))

function session(id: number, title: string, more: object = {}) {
  return { id, user_id: 1, title, own_title: '', pinned: false, agent: 'kition', created_at: 1, updated_at: 1, ...more }
}

/** The runtime could not do it, and why. */
function refused(status: number) {
  return Object.assign(new Error('refused'), { response: { status } })
}

beforeEach(() => {
  window.localStorage.clear()
  mocks.listAgentSessions.mockReset()
  mocks.updateAgentSession.mockReset()
})

describe('carryOverChatNames', () => {
  it('gives each name that differs and each pin to the runtime, those of old chats that are not listed too', async () => {
    keep({
      '/a': { 1: { title: 'Our trip' }, 2: { title: 'Plan', pinned: true }, 3: { title: 'Here', pinned: true }, 300: { title: 'Budget', pinned: true }, 301: { title: 'Old', pinned: true } },
    })
    mocks.listAgentSessions.mockResolvedValue({
      items: [session(1, 'Trip'), session(2, 'Plan'), session(3, 'Runtime', { own_title: 'Named elsewhere', pinned: true })],
    })
    const titles: Record<number, string> = { 1: 'Trip', 2: 'Plan', 300: 'Money', 301: 'Old' }
    mocks.updateAgentSession.mockImplementation(async (id: number, change: object) => session(id, titles[id], change))
    await expect(carryOverChatNames('/a')).resolves.toBe(true)
    expect(mocks.updateAgentSession.mock.calls).toEqual([
      [1, { own_title: 'Our trip' }],
      [2, { pinned: true }],
      [300, { pinned: true }],
      [300, { own_title: 'Budget' }],
      [301, { pinned: true }],
    ])
    expect(window.localStorage.getItem(key)).toBeNull()
    await expect(carryOverChatNames('/a')).resolves.toBe(false)
    expect(mocks.listAgentSessions).toHaveBeenCalledTimes(1)
  })

  it('forgets the name of a deleted chat, and tries again what the runtime could not keep', async () => {
    keep({ '/a': { 4: { title: 'Gone' }, 5: { title: 'Kept' } } })
    mocks.listAgentSessions.mockResolvedValue({ items: [session(5, 'Plan')] })
    mocks.updateAgentSession.mockRejectedValueOnce(refused(404)).mockRejectedValueOnce(refused(500))
    await carryOverChatNames('/a')
    expect(window.localStorage.getItem(key)).not.toBeNull()
    mocks.updateAgentSession.mockRejectedValueOnce(refused(404)).mockResolvedValueOnce(session(5, 'Plan'))
    await carryOverChatNames('/a')
    expect(window.localStorage.getItem(key)).toBeNull()

    keep({ '/a': { 5: { title: 'Kept' } } })
    mocks.listAgentSessions.mockRejectedValue(refused(500))
    await expect(carryOverChatNames('/a')).resolves.toBe(false)
    expect(window.localStorage.getItem(key)).not.toBeNull()
  })

  it('has nothing to do for storage without names', async () => {
    for (const kept of ['', '{', 'null', '{"/a":{}}', '{"/b":{"1":{"title":"B"}}}']) {
      window.localStorage.setItem(key, kept)
      await expect(carryOverChatNames('/a')).resolves.toBe(false)
    }
    expect(mocks.listAgentSessions).not.toHaveBeenCalled()
  })
})
