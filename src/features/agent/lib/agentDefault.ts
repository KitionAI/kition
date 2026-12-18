import type { AgentId, AgentStatus } from '@/api/agent'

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

/**
 * The agent a new chat starts with: the default (the agent, or API, the person chose last, here
 * or in Settings), unless that agent is no longer installed; then API. Until the list of agents
 * has loaded (only Kition Agent in it) the default stands.
 */
export function newChatAgent(defaultAgent: AgentId, agents: Pick<AgentStatus, 'id' | 'installed'>[]): AgentId {
  if (defaultAgent === 'kition') return 'kition'
  if (agents.length <= 1) return defaultAgent
  return agents.some((agent) => agent.id === defaultAgent && agent.installed) ? defaultAgent : 'kition'
}

export function writeDefaultAgent(id: AgentId) {
  try {
    window.localStorage.setItem(DEFAULT_AGENT_KEY, id)
  } catch {
    // Private mode: the choice lasts for this window only.
  }
}

/** The agent on this computer the person used last: where API → Agent goes back to. */
const LAST_LOCAL_KEY = 'kition.agent.lastLocal'

export function readLastLocalAgent(): AgentId | null {
  try {
    const stored = window.localStorage.getItem(LAST_LOCAL_KEY)
    return KNOWN.find((id) => id !== 'kition' && id === stored) ?? null
  } catch {
    return null
  }
}

export function writeLastLocalAgent(id: AgentId) {
  if (id === 'kition') return
  try {
    window.localStorage.setItem(LAST_LOCAL_KEY, id)
  } catch {
    // Private mode: the choice lasts for this window only.
  }
}

/**
 * Terminal sessions the person has typed into on this computer. A terminal
 * keeps its conversation in the agent's own process, never in the session
 * log, so this is how Kition knows such a session is in use.
 */
const USED_TERMINALS_KEY = 'kition.agent.usedTerminals'

export function readUsedTerminals(): Set<number> {
  try {
    const stored = JSON.parse(window.localStorage.getItem(USED_TERMINALS_KEY) || '[]')
    return new Set(Array.isArray(stored) ? stored.filter((id): id is number => typeof id === 'number') : [])
  } catch {
    return new Set()
  }
}

export function writeUsedTerminals(ids: Set<number>) {
  try {
    window.localStorage.setItem(USED_TERMINALS_KEY, JSON.stringify([...ids]))
  } catch {
    // Private mode: the mark lasts for this window only.
  }
}
