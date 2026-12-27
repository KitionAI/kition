import { afterEach, describe, expect, it, vi } from 'vitest'
import { expectMatchesContract } from '@/test/contracts'

const mocks = vi.hoisted(() => ({ get: vi.fn(), patch: vi.fn(), delete: vi.fn() }))

vi.mock('./request', () => ({ default: { get: mocks.get, patch: mocks.patch, delete: mocks.delete } }))

import { deleteAgentSession, listAgentSessions, updateAgentSession } from './agent'

function session(id: number) {
  return {
    id, user_id: 1, chat_id: id.toString(16).padStart(32, '0'), title: `Chat ${id}`, own_title: '', pinned: false,
    workspace_root: '/ws', agent: 'kition', created_at: id, updated_at: id,
  }
}

afterEach(() => {
  mocks.get.mockReset()
  mocks.patch.mockReset()
  mocks.delete.mockReset()
})

describe('listAgentSessions', () => {
  it('answers the chats with the names and pins the runtime keeps', async () => {
    const page = { items: [session(2), { ...session(1), own_title: 'Our trip', pinned: true }] }
    expectMatchesContract(page, 'agent-sessions', 'page')
    mocks.get.mockResolvedValue(page)
    await expect(listAgentSessions()).resolves.toEqual(page)
    expect(mocks.get).toHaveBeenCalledOnce()
    expect(mocks.get).toHaveBeenCalledWith('/v1/agent/sessions')
  })

  it('names the chats that are to be among them however old they are', async () => {
    mocks.get.mockResolvedValue({ items: [] })
    await listAgentSessions([7, 12])
    expect(mocks.get).toHaveBeenCalledWith('/v1/agent/sessions?open=7,12')
  })
})

describe('updateAgentSession', () => {
  it('sends a name or a pin and answers the chat as it is then', async () => {
    const change = { own_title: 'Our trip', pinned: true }
    expectMatchesContract(change, 'agent-sessions', 'update')
    mocks.patch.mockResolvedValue({ ...session(7), ...change })
    await expect(updateAgentSession(7, change)).resolves.toMatchObject(change)
    expect(mocks.patch).toHaveBeenCalledWith('/v1/agent/sessions/7', change)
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

  it('asks for an unused chat only, which the runtime may keep', async () => {
    const answer = { deleted: false }
    expectMatchesContract(answer, 'agent-sessions', 'deleted')
    mocks.delete.mockResolvedValue(answer)
    await expect(deleteAgentSession(7, { unused: true })).resolves.toEqual(answer)
    expect(mocks.delete).toHaveBeenCalledWith('/v1/agent/sessions/7?unused=true')
  })
})
