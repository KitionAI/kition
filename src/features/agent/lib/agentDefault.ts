import type { AgentId, AgentSession, AgentStatus } from '@/api/agent'

const KNOWN: AgentId[] = ['kition', 'codex', 'codex-terminal', 'claude', 'gemini', 'grok']

/** Kition Agent, listed before the runtime reports the installed agents. */
export const KITION_AGENT: AgentStatus = { id: 'kition', name: 'Kition Agent', kind: 'builtin', installed: true }

/** Agents that run in their own terminal, known before the runtime lists them. */
const TERMINAL_AGENTS: AgentId[] = ['claude', 'codex-terminal']

/** Whether the agent runs in its own terminal rather than the chat. */
export function isTerminalAgent(id: AgentId, agents: AgentStatus[] = []) {
  const listed = agents.find((agent) => agent.id === id)
  return listed ? listed.kind === 'terminal' : TERMINAL_AGENTS.includes(id)
}

/** The agent answering a session; sessions from before agents answer with Kition Agent. */
export function sessionAgentId(session: Pick<AgentSession, 'agent'> | null | undefined): AgentId {
  return session?.agent || 'kition'
}

/**
 * The agent a new chat starts with: the default (the agent, or API, the person chose last, in the
 * composer or in Settings › Local agents, kept in the desktop settings), unless that agent is no
 * longer installed; then API. Until the list of agents has loaded (only Kition Agent in it) the
 * default stands.
 */
export function newChatAgent(defaultAgent: AgentId, agents: Pick<AgentStatus, 'id' | 'installed'>[]): AgentId {
  if (defaultAgent === 'kition') return 'kition'
  if (agents.length <= 1) return defaultAgent
  return agents.some((agent) => agent.id === defaultAgent && agent.installed) ? defaultAgent : 'kition'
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
