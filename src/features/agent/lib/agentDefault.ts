import type { AgentId } from '@/api/agent'

/** Where the agent new conversations start with is remembered. */
const DEFAULT_AGENT_KEY = 'kition.agent.default'

const KNOWN: AgentId[] = ['kition', 'codex', 'codex-terminal', 'claude', 'gemini', 'grok']

/** The agent new conversations start with; Kition Agent unless the person chose another. */
export function readDefaultAgent(): AgentId {
  try {
    const stored = window.localStorage.getItem(DEFAULT_AGENT_KEY)
    return KNOWN.find((id) => id === stored) ?? 'kition'
  } catch {
    return 'kition'
  }
}

export function writeDefaultAgent(id: AgentId) {
  try {
    window.localStorage.setItem(DEFAULT_AGENT_KEY, id)
  } catch {
    // Private mode: the choice lasts for this window only.
  }
}
