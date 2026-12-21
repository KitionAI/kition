import type { AgentId, AgentStatus } from '@/api/agent'

/**
 * Whether an agent takes the write mode (Edit directly or Draft first, the turn's `executionMode`), so the composer
 * shows it. The runtime lists no capability flags for an agent (agent-agents.schema.json: id, name, kind,
 * installed, path, sign_in, install_url), so this is read from how Kition talks to it: only Kition Agent's own loop
 * (`builtin`) applies the mode. An agent on this computer edits live: Kition's MCP endpoint does not narrow its kit
 * tools by the mode, and its instructions tell it not to pass `draft: true`. Before the runtime has listed the
 * agents, only Kition Agent takes it.
 */
export function agentTakesWriteMode(id: AgentId, agents: Pick<AgentStatus, 'id' | 'kind'>[] = []) {
  const listed = agents.find((agent) => agent.id === id)
  return listed ? listed.kind === 'builtin' : id === 'kition'
}
