import { beforeEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({ updateAgentSession: vi.fn() }))

vi.mock('@/api/agent', () => mocks)

import { chatIdentity } from './__fixtures__/chatIdentity'
import { carryOverChatNames, carryOverDrafts, forgetAgentChatName } from './agentChatCarryOver'
import { forgetAgentChat } from './agentChatDelete'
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
  mocks.updateAgentSession.mockResolvedValue({ earlier: true })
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
      return { earlier: true }
    })
    await expect(carryOverChatNames('/a')).resolves.toBe(true)
    expect(kept()).toEqual({ '/a': { 4: { title: 'Gone' }, 5: { title: 'Later' } } })

    mocks.updateAgentSession.mockReset()
    mocks.updateAgentSession.mockRejectedValue(new Error('no runtime'))
    await expect(carryOverChatNames('/a')).resolves.toBe(false)
    expect(kept()).toEqual({ '/a': { 4: { title: 'Gone' }, 5: { title: 'Later' } } })
    mocks.updateAgentSession.mockImplementation(async (id: number) => {
      if (id === 4) throw refused(404)
      return { earlier: true }
    })
    await expect(carryOverChatNames('/a')).resolves.toBe(true)
    expect(kept()).toEqual({ '/a': { 4: { title: 'Gone' } } })
    mocks.updateAgentSession.mockResolvedValue({ earlier: true })
    await expect(carryOverChatNames('/a')).resolves.toBe(true)
    expect(mocks.updateAgentSession.mock.calls).toEqual([
      [4, { own_title: 'Gone', earlier: true }],
      [5, { own_title: 'Later', earlier: true }],
      [4, { own_title: 'Gone', earlier: true }],
      [5, { own_title: 'Later', earlier: true }],
      [4, { own_title: 'Gone', earlier: true }],
    ])
    expect(kept()).toBeNull()
  })

  it('keeps a name that the runtime took for no chat: the number is another chat\'s there', async () => {
    keep({ '/a': { 7: { title: 'Mine', pinned: true }, 8: { title: 'Taken' } } })
    mocks.updateAgentSession.mockImplementation(async (id: number) => (id === 8 ? { id, earlier: true } : { id }))
    await expect(carryOverChatNames('/a')).resolves.toBe(true)
    expect(kept()).toEqual({ '/a': { 7: { title: 'Mine', pinned: true } } })
    await expect(carryOverChatNames('/a')).resolves.toBe(false)
    expect(kept()).toEqual({ '/a': { 7: { title: 'Mine', pinned: true } } })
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
  const historiesKey = 'kition.agent.chat-history.v1'
  const chat = (id: number, was = id) => (
    { id, ...chatIdentity(was), earlier: id === was, user_id: 1, title: 'New chat', created_at: 1, updated_at: 1 }
  )
  const keepDrafts = (drafts: unknown) => window.localStorage.setItem(draftsKey, JSON.stringify(drafts))
  const drafts = () => JSON.parse(window.localStorage.getItem(draftsKey) ?? 'null')

  it('gives an unsent draft to the chat that had the number it was kept by, once, and takes nothing else away', () => {
    keepDrafts({ '/a': { 1: 'Half a thought', 2: 'Lost its chat', 3: 'Not listed' }, '/b': { 1: 'Another workspace' } })
    const histories = '{"/a":{"1":{"replaced":[{"from":1,"to":2}]}}}'
    window.localStorage.setItem(historiesKey, histories)
    // Row 2 is another chat by now, and row 3 is not among the listed ones.
    const chats = [chat(1), chat(2, 9)]
    nameAgentChats('/a', chats)
    carryOverDrafts(' /a ', chats)
    expect(keptAgentDrafts.readAll([1, 2])).toEqual({ 1: 'Half a thought' })
    expect(drafts()).toEqual({ '/a': { 2: 'Lost its chat', 3: 'Not listed' }, '/b': { 1: 'Another workspace' } })
    expect(window.localStorage.getItem(historiesKey)).toBe(histories)

    keptAgentDrafts.write(1, undefined)
    carryOverDrafts('/a', chats)
    expect(keptAgentDrafts.read(1)).toBeUndefined()
  })

  it('gives nothing to a chat of another computer that has the number there and here', () => {
    keepDrafts({ '/a': { 7: 'Of my seventh chat' } })
    // The database is new: the first row 7 in it is the seventh chat of the other computer.
    const other = { ...chat(7), earlier: undefined }
    nameAgentChats('/a', [other])
    carryOverDrafts('/a', [other])
    expect(keptAgentDrafts.read(7)).toBeUndefined()
    forgetAgentChat('/a', 7)
    expect(drafts()).toEqual({ '/a': { 7: 'Of my seventh chat' } })
  })

  it('takes a draft away only when it is where it belongs: not from a full storage, and not beside a newer one', () => {
    keepDrafts({ '/a': { 1: 'First', 2: 'Second' } })
    const chats = [chat(1), chat(2)]
    nameAgentChats('/a', chats)
    keptAgentDrafts.write(2, 'Written since')
    const setItem = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('full', 'QuotaExceededError')
    })
    carryOverDrafts('/a', chats)
    setItem.mockRestore()
    expect(drafts()).toEqual({ '/a': { 1: 'First', 2: 'Second' } })

    carryOverDrafts('/a', chats)
    expect(keptAgentDrafts.readAll([1, 2])).toEqual({ 1: 'First', 2: 'Written since' })
    expect(drafts()).toEqual({ '/a': { 2: 'Second' } })
  })

  it('forgets what was kept of a chat the person deletes, and of no other', () => {
    window.localStorage.setItem(historiesKey, JSON.stringify({ '/a': { 1: { replaced: [] }, 2: { replaced: [] } } }))
    keep({ '/a': { 1: { title: 'Gone' } } })
    keepDrafts({ '/a': { 1: 'Gone' }, '/b': { 1: 'B' } })
    nameAgentChats('/a', [chat(1)])
    forgetAgentChat('/a', 1)
    expect(JSON.parse(window.localStorage.getItem(historiesKey)!)).toEqual({ '/a': { 2: { replaced: [] } } })
    expect(drafts()).toEqual({ '/b': { 1: 'B' } })
    expect(window.localStorage.getItem(key)).toBeNull()
  })
})
