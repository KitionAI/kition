import { describe, expect, it } from 'vitest'

import type { AgentSessionEventsSessionEvent } from '@/api/generated/agent-session-events'
import { applySessionEvent, emptyAgentSessionView, pendingAgentQuestionOf, pendingApprovalOf } from './agentSessionView'

/** A Grok turn as kition-agent logs it: a tool that waits for permission, then the reply. */
const asked: AgentSessionEventsSessionEvent[] = [
  { seq: 0, at: 1, type: 'turn/start', turn: 1 },
  { seq: 1, at: 2, type: 'step/start', turn: 1, step: 1 },
  { seq: 2, at: 3, type: 'user/message', id: 'm1', content: [{ type: 'text', text: 'Clean the build' }], source: { kind: 'user' } },
  { seq: 3, at: 4, type: 'assistant/message', turn: 1, step: 1, content: '', stopReason: 'tool_use', provider: 'grok', model: 'grok-4.7' },
  { seq: 4, at: 5, type: 'tool/call', turn: 1, step: 1, callId: 't1', name: 'agent_execute', arguments: { title: 'rm -rf build', input: null }, hosted: false },
  {
    seq: 5, at: 6, type: 'approval/asked', id: 'approval:t1', toolName: 'agent_execute', callId: 't1', reason: 'rm -rf build',
    options: [
      { id: 'yes', name: 'Allow once', kind: 'allow_once' },
      { id: 'no', name: 'Reject', kind: 'reject_once' },
    ],
  },
]

const answered: AgentSessionEventsSessionEvent[] = [
  { seq: 6, at: 7, type: 'approval/decided', id: 'approval:t1', outcome: 'allowed-once' },
  {
    seq: 7, at: 8, type: 'tool/result', turn: 1, step: 1, callId: 't1', name: 'agent_execute',
    value: { name: 'agent_execute', summary: 'rm -rf build', output: '' }, content: [{ type: 'text', text: '' }],
    isError: false, meta: { kind: 'agent.tool', agent: 'grok', title: 'rm -rf build' }, hosted: false,
  },
  { seq: 8, at: 9, type: 'step/end', turn: 1, step: 1 },
  { seq: 9, at: 10, type: 'step/start', turn: 1, step: 2 },
  { seq: 10, at: 11, type: 'assistant/message', turn: 1, step: 2, content: 'Removed build/.', stopReason: 'end_turn', provider: 'grok', model: 'grok-4.7' },
  { seq: 11, at: 12, type: 'step/end', turn: 1, step: 2 },
  { seq: 12, at: 13, type: 'turn/end', turn: 1, reason: 'completed' },
]

describe('an external agent turn', () => {
  it('waits on its question while the turn runs, with the agent\'s own answers', () => {
    const view = asked.reduce(applySessionEvent, emptyAgentSessionView())
    const question = pendingAgentQuestionOf(view)
    expect(question).toMatchObject({ callId: 't1', reason: 'rm -rf build' })
    expect(question?.options?.map((option) => option.id)).toEqual(['yes', 'no'])
    // Not a paused Kition Agent turn: the shell approval card stays away.
    expect(pendingApprovalOf(view)).toBeNull()
  })

  it('settles the question and reads like any turn once answered', () => {
    const view = [...asked, ...answered].reduce(applySessionEvent, emptyAgentSessionView())
    expect(pendingAgentQuestionOf(view)).toBeNull()
    const [turn] = view.turns
    expect(turn.reply).toBe('Removed build/.')
    expect(turn.toolRuns).toHaveLength(1)
    expect(turn.toolRuns[0]).toMatchObject({ name: 'agent_execute', status: 'completed', summary: 'rm -rf build' })
    expect(turn.end?.reason).toBe('completed')
  })
})
