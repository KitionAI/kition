import { afterEach, describe, expect, it, vi } from 'vitest'
import { expectMatchesContract } from '@/test/contracts'

const mocks = vi.hoisted(() => ({ get: vi.fn(), delete: vi.fn() }))

vi.mock('./request', () => ({ default: { get: mocks.get, delete: mocks.delete } }))

import { deleteAgentSession, listAgentSessions } from './agent'

function session(id: number) {
  return { id, user_id: 1, title: `Chat ${id}`, workspace_root: '/ws', agent: 'kition', created_at: id, updated_at: id }
}

/** The runtime's sessions route: the latest 100 of `all` (newest first), then the older ones `include` names. */
function runtimeListing(all: ReturnType<typeof session>[]) {
  mocks.get.mockImplementation(async (_path: string, config?: { params?: { include?: string } }) => {
    const include = (config?.params?.include || '').split(',').map(Number).slice(0, 100)
    const page = { items: [...all.slice(0, 100), ...all.slice(100).filter((each) => include.includes(each.id))] }
    expectMatchesContract(page, 'agent-sessions', 'page')
    return page
  })
}

const includes = () => mocks.get.mock.calls.map(([, config]) => config?.params?.include as string | undefined)

afterEach(() => {
  mocks.get.mockReset()
  mocks.delete.mockReset()
})

describe('listAgentSessions', () => {
  it('asks for the latest chats alone when none is pinned', async () => {
    runtimeListing([session(2), session(1)])
    const page = await listAgentSessions()
    expect(page.items.map((each) => each.id)).toEqual([2, 1])
    expect(mocks.get).toHaveBeenCalledOnce()
    expect(mocks.get).toHaveBeenCalledWith('/v1/agent/sessions', { params: {} })
  })

  it('asks for more than 100 pinned chats in batches of 100 and lists each chat once', async () => {
    // 250 chats, newest first: the latest 100 are 250..151; the 150 older ones are pinned.
    const all = Array.from({ length: 250 }, (_, index) => session(250 - index))
    runtimeListing(all)

    const page = await listAgentSessions(all.slice(100).map((each) => each.id))
    expect(includes().map((ids) => ids?.split(',').length)).toEqual([100, 50])
    expect(page.items).toHaveLength(250)
    expect(new Set(page.items.map((each) => each.id)).size).toBe(250)
    expect(page.items.at(-1)?.id).toBe(1)
  })
})

describe('deleteAgentSession', () => {
  it('answers what the runtime does for a deleted chat', async () => {
    const answer = { deleted: true }
    expectMatchesContract(answer, 'agent-sessions', 'deleted')
    mocks.delete.mockResolvedValue(answer)
    await expect(deleteAgentSession(7)).resolves.toEqual(answer)
    expect(mocks.delete).toHaveBeenCalledWith('/v1/agent/sessions/7')
  })
})
