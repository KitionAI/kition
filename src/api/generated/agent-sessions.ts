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
   * Only in the list: the number of the last event of the session's log (`agent-session-events.schema.json`), missing while it has none. A page that has read less of the log reads on: a turn of another window, or what another computer said, came with it.
   */
  last_event?: number
  /**
   * Only in the list and in the answer to an `update`: true when an earlier version gave the session its number, in this database, so that what that version's page kept by the number is this chat's. Missing for any other: another chat may have had its number there.
   */
  earlier?: boolean
  /**
   * The identity of the workspace the chat belongs to (`.kition/workspace.json`), the same wherever its folder is; empty for a session that predates it.
   */
  workspace_id?: string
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
  /**
   * `own_title` and `pinned` are what an earlier version kept outside the runtime: each is taken only when the person gave the session none since, on any computer, and a title only when the session is not called so anyway. A session that is not `earlier` takes neither: the answer says whether it is.
   */
  earlier?: boolean
}

export type AgentSessionsDeleted = {
  /**
   * False only for `?unused=true`: the session is not unused, and stays.
   */
  deleted: boolean
}

/**
 * The caller's agent sessions in the workspace the runtime serves, in the runtime envelope. GET /agent/sessions answers a `page`: the latest 100 sessions of the workspace by updated_at, newest first (sessions that predate workspace scoping, with no workspace, among them), then the pinned sessions of the workspace that are not among those, however old, then those of `?open=<id>,<id>` that are not: a page names the ones it has open, which stay listed until they are deleted. PATCH /agent/sessions/{id} takes an `update` and answers the session as it is then. A session's names and pin are the chat's: they go with it in the workspace folder, and of two computers' changes the later one counts. DELETE /agent/sessions/{id} deletes the caller's session, stops its agent and answers `deleted`: its row keeps no title and its log no event, and what its turn still writes is refused; the other computers that have the workspace delete it too. DELETE /agent/sessions/{id}?unused=true takes a session away only when nothing was done with it (no event, no name, no pin, no turn, and nothing of the chat in the workspace folder), tells no other computer, and answers `deleted: false` when it stays. Another user's, a deleted or an unknown session answers 404. POST /agent/sessions creates one (agent-agents.schema.json).
 */
export type AgentSessionsContract = AgentSessionsPage
