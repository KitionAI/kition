import { beforeEach, describe, expect, it } from 'vitest'

import type { AgentSessionEventsSessionEvent } from '@/api/generated/agent-session-events'
import {
  agentChatPromptContext,
  agentConversationParts,
  agentTranscriptUpTo,
  keptAgentChatHistories,
  replaceAgentTurns,
} from './agentChatHistory'
import { nameAgentChats } from './agentChatStorage'
import { applySessionEvent, emptyAgentSessionView } from './agentSessionView'
import { chatIdentity, keptByWorkspace } from './__fixtures__/chatIdentity'

function chatOf(turns: [string, string][]) {
  let seq = 0
  return turns.flatMap(([message, reply], index) => {
    const turn = index + 1
    return [
      { type: 'turn/start', turn },
      { type: 'step/start', turn, step: 1 },
      { type: 'user/message', content: [{ type: 'text', text: message }], source: { kind: 'user' } },
      { type: 'assistant/message', turn, step: 1, content: reply, stopReason: 'completed' },
      { type: 'step/end', turn, step: 1 },
      { type: 'turn/end', turn, reason: 'completed' },
    ]
  }).map((body) => ({ seq: seq++, at: seq, ...body }) as AgentSessionEventsSessionEvent)
    .reduce(applySessionEvent, emptyAgentSessionView())
}

const view = chatOf([['One', 'Reply one'], ['Two', 'Reply two'], ['Three', 'Reply three']])

describe('agentChatHistory', () => {
  beforeEach(() => window.localStorage.clear())

  it('replaces a turn and every turn after it, keeping earlier runs that end before it', () => {
    const first = replaceAgentTurns(undefined, 2, 3)
    expect(first.replaced).toEqual([{ from: 2, to: 3 }])
    const second = replaceAgentTurns({ replaced: [{ from: 1, to: 1 }] }, 3, 5)
    expect(second.replaced).toEqual([{ from: 1, to: 1 }, { from: 3, to: 5 }])
    // Replacing from an earlier turn takes in the later run.
    expect(replaceAgentTurns(second, 1, 6).replaced).toEqual([{ from: 1, to: 6 }])
  })

  it('groups each stretch of replaced turns where it was', () => {
    const parts = agentConversationParts(view.turns, { replaced: [{ from: 1, to: 2 }] })
    expect(parts.map((part) => part.kind === 'turn' ? part.turn.turn : part.turns.map((turn) => turn.turn)))
      .toEqual([[1, 2], 3])
    // Two replacements one after the other read as one stretch.
    const adjacent = agentConversationParts(view.turns, { replaced: [{ from: 1, to: 1 }, { from: 2, to: 2 }] })
    expect(adjacent.map((part) => part.kind === 'turn' ? part.turn.turn : part.turns.map((turn) => turn.turn))).toEqual([[1, 2], 3])
    const apart = agentConversationParts(view.turns, { replaced: [{ from: 1, to: 1 }, { from: 3, to: 3 }] })
    expect(apart.map((part) => part.kind)).toEqual(['replaced', 'turn', 'replaced'])
  })

  it('takes the conversation up to a turn, without replaced turns, after the conversation it was branched from', () => {
    const history = { replaced: [{ from: 1, to: 1 }], branch: { title: 'Plan', transcript: [{ role: 'user' as const, text: 'Zero' }] } }
    expect(agentTranscriptUpTo(view, history, 2)).toEqual([
      { role: 'user', text: 'Zero' },
      { role: 'user', text: 'Two' },
      { role: 'assistant', text: 'Reply two' },
    ])
  })

  it('leaves out the oldest messages of a transcript over the limit', () => {
    const long = chatOf([['a'.repeat(30_000), 'b'.repeat(15_000)], ['Last', 'Reply']])
    expect(agentTranscriptUpTo(long, undefined, 2).map((message) => message.text.slice(0, 4)))
      .toEqual(['bbbb', 'Last', 'Repl'])
  })

  it('tells Kition Agent with every message what a chat carries and replaced; an agent on this computer once', () => {
    const history = {
      replaced: [{ from: 1, to: 1 }],
      branch: { title: 'Plan', transcript: [{ role: 'user' as const, text: 'Zero' }, { role: 'assistant' as const, text: 'Reply zero' }] },
    }
    const kition = agentChatPromptContext({ view, history, external: false, replacing: false })
    expect(kition).toContain('<conversation>\nUser: Zero\n\nAssistant: Reply zero\n</conversation>')
    expect(kition).toContain('disregard them and the replies to them:\n- One')
    expect(kition).not.toContain('- Two')

    expect(agentChatPromptContext({ view, history, external: true, replacing: false })).toBe('')
    expect(agentChatPromptContext({ view, history, external: true, replacing: true })).toContain('- One')
    const first = agentChatPromptContext({ view: emptyAgentSessionView(), history, external: true, replacing: false })
    expect(first).toContain('User: Zero')
    expect(agentChatPromptContext({ view, history: undefined, external: false, replacing: false })).toBe('')
  })

  it('keeps each workspace\'s histories on this computer and forgets one on request', () => {
    // The same chat in two workspaces, and one of which nothing readable is kept.
    nameAgentChats('/workspace', [
      { id: 7, ...chatIdentity(7, 'a') }, { id: 8, ...chatIdentity(7, 'b') }, { id: 3, ...chatIdentity(3, 'c') },
    ])
    keptAgentChatHistories.write(7, { replaced: [{ from: 1, to: 2 }] })
    keptAgentChatHistories.write(8, { replaced: [], branch: { title: 'T', transcript: [{ role: 'user', text: 'Hi' }] } })
    const branched = { 7: { replaced: [], branch: { title: 'T', transcript: [{ role: 'user', text: 'Hi' }] } } }
    expect(keptByWorkspace('kition.agent.chat-history.v2')).toEqual({ a: { 7: { replaced: [{ from: 1, to: 2 }] } }, b: branched })
    expect(keptAgentChatHistories.readAll([7])).toEqual({ 7: { replaced: [{ from: 1, to: 2 }] } })
    expect(keptAgentChatHistories.read(8)?.branch?.title).toBe('T')
    keptAgentChatHistories.write(7, undefined)
    expect(keptAgentChatHistories.readAll([7])).toEqual({})
    expect(keptByWorkspace('kition.agent.chat-history.v2'), 'what is kept of the other stays').toEqual({ b: branched })
    window.localStorage.setItem('kition.agent.chat-history.v2', JSON.stringify({
      [`c/${chatIdentity(3).chat_id}`]: { replaced: [{ from: 'x' }] },
    }))
    expect(keptAgentChatHistories.readAll([3])).toEqual({})
  })
})
