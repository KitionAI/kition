/* eslint-disable */
/**
 * GENERATED FILE. Do not edit.
 * Source: contracts/runtime/agent-agents.schema.json
 * Regenerate with: pnpm run contracts:generate
 */

/**
 * `kition` is Kition Agent; `gemini` is Gemini through Antigravity (`agy acp`); `grok` is Grok (`grok agent stdio`).
 */
export type AgentAgentsAgentId = "kition" | "gemini" | "grok"

export type AgentAgentsPage = {
  items: AgentAgentsStatus[]
}

export type AgentAgentsStatus = {
  id: AgentAgentsAgentId
  name: string
  kind: "builtin" | "acp"
  installed: boolean
  /**
   * The program's absolute path, when installed.
   */
  path?: string
  /**
   * The command that signs the user in to an external agent, run in a terminal.
   */
  sign_in?: string
  /**
   * Where to install an external agent.
   */
  install_url?: string
}

/**
 * The user's answer to an approval/asked that carries options: the call it asked about and the id of the chosen option.
 */
export type AgentAgentsApprovalAnswer = {
  call_id: string
  option_id: string
}

/**
 * Who can answer an agent session: Kition Agent on the configured models, or an agent the user installed on this computer and drives over the Agent Client Protocol (ACP). A session names its agent when it is created (POST /agent/sessions with `agent`) and keeps it. GET /agent/agents lists them; POST /agent/sessions/{id}/approvals answers an external agent's permission request; POST /agent/sessions/{id}/cancel stops the running turn of any session.
 */
export type AgentAgentsContract = AgentAgentsPage
