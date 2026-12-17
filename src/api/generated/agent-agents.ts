/* eslint-disable */
/**
 * GENERATED FILE. Do not edit.
 * Source: contracts/runtime/agent-agents.schema.json
 * Regenerate with: pnpm run contracts:generate
 */

/**
 * `kition` is Kition Agent; `codex` is Codex through its App Server (`codex app-server`); `codex-terminal` is Codex's own command line in a terminal; `claude` is Claude Code in a terminal; `gemini` is Gemini through Antigravity (`agy acp`); `grok` is Grok (`grok agent stdio`).
 */
export type AgentAgentsAgentId = "kition" | "codex" | "codex-terminal" | "claude" | "gemini" | "grok"

export type AgentAgentsPage = {
  items: AgentAgentsStatus[]
}

export type AgentAgentsStatus = {
  id: AgentAgentsAgentId
  name: string
  /**
   * How Kition talks to it: `builtin` is Kition Agent's own loop, `acp` the Agent Client Protocol, `app-server` Codex's App Server, `terminal` the agent's own command line in a terminal (agent-terminal.schema.json).
   */
  kind: "builtin" | "acp" | "app-server" | "terminal"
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
 * POST /agent/agents/{id}/check: Kition starts the agent and opens a session (for Codex, an ephemeral thread) without a prompt, so no model request is made; a terminal agent runs `--version`.
 */
export type AgentAgentsCheck = {
  ok: boolean
  /**
   * The model the agent reported, for chat agents.
   */
  model?: string
  /**
   * What `--version` printed, for terminal agents.
   */
  version?: string
  /**
   * Why the check failed, in words the person can act on (sign in, install, update).
   */
  message?: string
  elapsed_ms: number
}

/**
 * Who can answer an agent session: Kition Agent on the configured models, or an agent the user installed on this computer, driven over the Agent Client Protocol (ACP) or, for Codex, its App Server. A session names its agent when it is created (POST /agent/sessions with `agent`) and keeps it. GET /agent/agents lists them; POST /agent/sessions/{id}/approvals answers an external agent's permission request; POST /agent/sessions/{id}/cancel stops the running turn of any session; POST /agent/agents/{id}/check answers a `check`.
 */
export type AgentAgentsContract = AgentAgentsPage
