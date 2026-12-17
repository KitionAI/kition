/** How long a terminal stays "working" after its last output. */
export const TERMINAL_QUIET_MS = 2500

export type AgentTerminalStatus = 'starting' | 'working' | 'waiting' | 'exited'

/**
 * What a terminal agent is doing, read from its output: working while it
 * writes, waiting once it has been quiet for a moment, exited when its
 * program ended. Kition never reads the screen to decide more.
 */
export function agentTerminalStatus(input: {
  lastOutputAt: number | null
  exited: boolean
  now: number
}): AgentTerminalStatus {
  if (input.exited) return 'exited'
  if (input.lastOutputAt === null) return 'starting'
  return input.now - input.lastOutputAt < TERMINAL_QUIET_MS ? 'working' : 'waiting'
}
