import { describe, expect, it } from 'vitest'

import { agentTerminalStatus, TERMINAL_QUIET_MS } from './agentTerminalStatus'

describe('agentTerminalStatus', () => {
  it('reads starting, working, waiting and exited from the output alone', () => {
    expect(agentTerminalStatus({ lastOutputAt: null, exited: false, now: 10 })).toBe('starting')
    expect(agentTerminalStatus({ lastOutputAt: 1000, exited: false, now: 1000 + TERMINAL_QUIET_MS - 1 })).toBe('working')
    expect(agentTerminalStatus({ lastOutputAt: 1000, exited: false, now: 1000 + TERMINAL_QUIET_MS })).toBe('waiting')
    expect(agentTerminalStatus({ lastOutputAt: 1000, exited: true, now: 1001 })).toBe('exited')
  })
})
