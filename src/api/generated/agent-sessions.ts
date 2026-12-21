/* eslint-disable */
/**
 * GENERATED FILE. Do not edit.
 * Source: contracts/runtime/agent-sessions.schema.json
 * Regenerate with: pnpm run contracts:generate
 */

import type { AgentAgentsAgentId } from './agent-agents'

export type AgentSessionsSession = {
  id: number
  user_id: number
  title: string
  /**
   * The workspace the session belongs to; empty for a session that predates workspace scoping.
   */
  workspace_root?: string
  active_document_path?: string
  model_id?: string
  agent?: AgentAgentsAgentId
  created_at: string | number
  updated_at: string | number
}

export type AgentSessionsPage = {
  items: AgentSessionsSession[]
}

export type AgentSessionsDeleted = {
  deleted: true
}

/**
 * The caller's agent sessions in the workspace the runtime serves, in the runtime envelope. GET /agent/sessions[?include=<id>,<id>...] answers a `page`: the latest 100 sessions of the workspace by updated_at, newest first (sessions that predate workspace scoping, with no workspace, among them), then the sessions `include` names that are not among those, however old (the chats pinned in AI Chat's history). `include` takes comma-separated session ids, at most 100 per request (a caller with more sends several requests and merges the pages by id); an id that is not a number, unknown, deleted, another user's, of no workspace or of another workspace adds nothing. DELETE /agent/sessions/{id} deletes the caller's session, stops its agent and answers `deleted`; another user's or an unknown session answers 404. POST /agent/sessions creates one (agent-agents.schema.json).
 */
export type AgentSessionsContract = AgentSessionsPage
