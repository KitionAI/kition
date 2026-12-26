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
  /**
   * The chat's identity, the same on every computer; `id` is this computer's number for it.
   */
  chat_id?: string
  /**
   * The title taken from what was said: `New chat` until then.
   */
  title: string
  /**
   * The title the person gave the chat, shown in place of `title`; empty when they gave none.
   */
  own_title?: string
  /**
   * Whether the person pinned the chat in the history.
   */
  pinned?: boolean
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

export type AgentSessionsUpdate = {
  /**
   * The title taken from the chat's first message; a blank one answers 400.
   */
  title?: string
  /**
   * The title the person gives the chat; a blank one answers 400.
   */
  own_title?: string
  pinned?: boolean
}

export type AgentSessionsDeleted = {
  deleted: true
}

/**
 * The caller's agent sessions in the workspace the runtime serves, in the runtime envelope. GET /agent/sessions answers a `page`: the latest 100 sessions of the workspace by updated_at, newest first (sessions that predate workspace scoping, with no workspace, among them), then the pinned sessions of the workspace that are not among those, however old. PATCH /agent/sessions/{id} takes an `update` and answers the session as it is then. A session's names and pin are the chat's: they go with it in the workspace folder, and of two computers' changes the later one counts. DELETE /agent/sessions/{id} deletes the caller's session, stops its agent and answers `deleted`: its row keeps no title and its log no event, and what its turn still writes is refused. Another user's, a deleted or an unknown session answers 404. POST /agent/sessions creates one (agent-agents.schema.json).
 */
export type AgentSessionsContract = AgentSessionsPage
