import { describe, expect, it } from 'vitest'

import type { AgentStatus } from '@/api/agent'
import { agentTakesWriteMode } from './agentCapabilities'

const agents: Pick<AgentStatus, 'id' | 'kind'>[] = [
  { id: 'kition', kind: 'builtin' },
  { id: 'codex', kind: 'app-server' },
  { id: 'grok', kind: 'acp' },
  { id: 'claude', kind: 'terminal' },
]

describe('agentTakesWriteMode', () => {
  it('offers the write mode for Kition Agent only, read from how Kition talks to each agent', () => {
    expect(agents.filter((agent) => agentTakesWriteMode(agent.id, agents)).map((agent) => agent.id)).toEqual(['kition'])
  })

  it('offers it for Kition Agent alone before the runtime lists the agents', () => {
    expect(agentTakesWriteMode('kition')).toBe(true)
    expect(agentTakesWriteMode('codex')).toBe(false)
  })
})
