import { describe, expect, it } from 'vitest'

import type { AgentSessionEventsSessionEvent } from '@/api/generated/agent-session-events'
import { expectMatchesContract } from '@/test/contracts'
import turnFromAnotherComputer from './__fixtures__/turnFromAnotherComputer.json'
import { applySessionEvent, emptyAgentSessionView, isGap } from './agentSessionView'

const events = turnFromAnotherComputer as AgentSessionEventsSessionEvent[]

describe('a turn that came with the workspace', () => {
  // The runtime numbers it as this file does (`agent_flow.rs`): the prompt that stays on the other computer leaves no hole.
  it('is shown whole', () => {
    let view = emptyAgentSessionView()
    for (const event of events) {
      expectMatchesContract(event, 'agent-session-events', 'sessionEvent')
      expect(isGap(view, event)).toBe(false)
      view = applySessionEvent(view, event)
    }
    expect(view.turns).toHaveLength(1)
    expect(view.turns[0]).toMatchObject({
      userText: expect.stringContaining('What is this?'),
      userImages: [],
      reply: 'A dot.',
      end: { reason: 'completed' },
    })
  })
})
