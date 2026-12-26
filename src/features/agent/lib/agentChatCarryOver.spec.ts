import { beforeEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({ updateAgentSession: vi.fn() }))

vi.mock('@/api/agent', () => mocks)

import { chatIdentity } from './__fixtures__/chatIdentity'
import { carryOverChatNames, carryOverDrafts, forgetAgentChatName } from './agentChatCarryOver'
import { nameAgentChats } from './agentChatStorage'
import { keptAgentDrafts } from './agentComposerStore'

const key = 'kition.agent.chat-index.v1'
const keep = (kept: unknown) => window.localStorage.setItem(key, JSON.stringify(kept))
const kept = () => JSON.parse(window.localStorage.getItem(key) ?? 'null')

/** The runtime could not do it, and why. */
function refused(status: number) {
  return Object.assign(new Error('refused'), { response: { status } })
}

beforeEach(() => {
  window.localStorage.clear()
  mocks.updateAgentSession.mockReset()
  mocks.updateAgentSession.mockResolvedValue({})
})

describe('carryOverChatNames', () => {
  it('gives each chat\'s name, trimmed, and pin to the runtime once, as what an earlier version kept', async () => {
    keep({
      '/a': { 1: { title: '  Our trip ' }, 2: { title: 'Plan', pinned: true }, 300: { title: ' ', pinned: true }, 301: { pinned: false } },
      '/b': { 1: { title: 'Another workspace' } },
    })
    await expect(carryOverChatNames(' /a ')).resolves.toBe(true)
    expect(mocks.updateAgentSession.mock.calls).toEqual([
      [1, { own_title: 'Our trip', earlier: true }],
      [2, { own_title: 'Plan', pinned: true, earlier: true }],
      [300, { pinned: true, earlier: true }],
    ])
    expect(kept()).toEqual({ '/b': { 1: { title: 'Another workspace' } } })
    await expect(carryOverChatNames('/a')).resolves.toBe(false)
    expect(mocks.updateAgentSession).toHaveBeenCalledTimes(3)
  })

  it('sends only what the runtime could not keep a second time', async () => {
    keep({ '/a': { 3: { title: 'Taken' }, 4: { title: 'Gone' }, 5: { title: 'Later' }, 6: { title: 'Taken too' } } })
    mocks.updateAgentSession.mockImplementation(async (id: number) => {
      if (id === 4) throw refused(404)
      if (id === 5) throw refused(500)
      return {}
    })
    await expect(carryOverChatNames('/a')).resolves.toBe(true)
    expect(kept()).toEqual({ '/a': { 5: { title: 'Later' } } })

    mocks.updateAgentSession.mockReset()
    mocks.updateAgentSession.mockRejectedValueOnce(new Error('no runtime')).mockResolvedValueOnce({})
    await expect(carryOverChatNames('/a')).resolves.toBe(false)
    await expect(carryOverChatNames('/a')).resolves.toBe(true)
    expect(mocks.updateAgentSession.mock.calls).toEqual([
      [5, { own_title: 'Later', earlier: true }],
      [5, { own_title: 'Later', earlier: true }],
    ])
    expect(kept()).toBeNull()
  })

  it('drops what is no chat\'s', async () => {
    keep({ '/a': { drafts: { title: 'No number' }, 0: { title: 'None' }, '-3': { title: 'None' }, 1.5: { pinned: true }, 8: null } })
    await expect(carryOverChatNames('/a')).resolves.toBe(false)
    expect(kept()).toBeNull()
    for (const stored of ['', '{', 'null', '{"/a":{}}', '{"/b":{"1":{"title":"B"}}}']) {
      window.localStorage.setItem(key, stored)
      await expect(carryOverChatNames('/a')).resolves.toBe(false)
      expect(window.localStorage.getItem(key)).toBe(stored)
    }
    expect(mocks.updateAgentSession).not.toHaveBeenCalled()
  })
})

describe('forgetAgentChatName', () => {
  it('forgets one chat of one workspace', () => {
    keep({ '/a': { 1: { title: 'A' }, 2: { pinned: true } }, '/b': { 1: { title: 'B' } } })
    forgetAgentChatName('/a', 1)
    forgetAgentChatName('/c', 1)
    expect(kept()).toEqual({ '/a': { 2: { pinned: true } }, '/b': { 1: { title: 'B' } } })
    forgetAgentChatName('/a', 2)
    forgetAgentChatName('/b', 1)
    expect(kept()).toBeNull()
  })
})

describe('carryOverDrafts', () => {
  const draftsKey = 'kition.agent.drafts.v1'
  const chat = (id: number, was: number) => ({ id, ...chatIdentity(was), user_id: 1, title: 'New chat', created_at: 1, updated_at: 1 })

  it('gives an unsent draft to the chat that had the number it was kept by, once, and never to another', () => {
    window.localStorage.setItem(draftsKey, JSON.stringify({ '/a': { 1: 'Half a thought', 2: 'Lost its chat', 3: 'Not listed' } }))
    window.localStorage.setItem('kition.agent.chat-history.v1', '{"/a":{"1":{"replaced":[{"from":1,"to":2}]}}}')
    // Row 2 is another chat by now, and row 3 is not among the listed ones.
    const chats = [chat(1, 1), chat(2, 9)]
    nameAgentChats(chats)
    carryOverDrafts(' /a ', chats)
    expect(keptAgentDrafts.readAll([1, 2])).toEqual({ 1: 'Half a thought' })
    expect(JSON.parse(window.localStorage.getItem(draftsKey)!)).toEqual({ '/a': { 2: 'Lost its chat', 3: 'Not listed' } })
    expect(window.localStorage.getItem('kition.agent.chat-history.v1')).toBeNull()

    keptAgentDrafts.write(1, 'Another thought')
    carryOverDrafts('/a', chats)
    expect(keptAgentDrafts.read(1)).toBe('Another thought')
  })
})
