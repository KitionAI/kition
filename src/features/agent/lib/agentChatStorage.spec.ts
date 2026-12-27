import { beforeEach, expect, it } from 'vitest'

import { chatIdentity, keptByWorkspace } from './__fixtures__/chatIdentity'
import { agentChatStorage, nameAgentChats } from './agentChatStorage'

const key = 'test.kept'
const kept = agentChatStorage(key, (value) => (typeof value === 'string' && value ? value : undefined))

beforeEach(() => window.localStorage.clear())

it('keeps what a chat without an identity has too, by its folder and what there is to tell it by', () => {
  // One from before workspaces, and one of a folder that takes no identity.
  nameAgentChats('/a', [{ id: 101 }, { id: 102, chat_id: chatIdentity(102).chat_id, workspace_id: '' }])
  expect([kept.write(101, 'Old'), kept.write(102, 'Read-only')]).toEqual([true, true])
  expect(kept.readAll([101, 102])).toEqual({ 101: 'Old', 102: 'Read-only' })
  nameAgentChats('/b', [{ id: 101 }])
  expect(kept.read(101)).toBeUndefined()

  // The folder has an identity by now: the chat takes along what was kept without it.
  nameAgentChats('/a', [{ id: 102, ...chatIdentity(102, 'a') }])
  expect(kept.read(102)).toBe('Read-only')
  kept.write(102, 'With an identity')
  expect(kept.read(102)).toBe('With an identity')
  expect(keptByWorkspace(key).a).toEqual({ 102: 'With an identity' })
  kept.write(102, undefined)
  expect(kept.read(102)).toBeUndefined()
})
