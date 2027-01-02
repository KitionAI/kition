/* eslint-disable */
/**
 * GENERATED FILE. Do not edit.
 * Source: contracts/runtime/agent-terminal.schema.json
 * Regenerate with: pnpm run contracts:generate
 */

export type AgentTerminalLine = AgentTerminalOutput | AgentTerminalExit | AgentTerminalConversation

export type AgentTerminalOutput = {
  /**
   * Counts the terminal's output from 1.
   */
  seq: number
  /**
   * The bytes the program wrote.
   */
  data: string
}

export type AgentTerminalExit = {
  /**
   * The program's exit code; -1 when unknown.
   */
  exited: number
}

export type AgentTerminalConversation = {
  /**
   * This computer has no record of the chat's conversation (it is of another computer, or the agent deleted it), so the agent began a new one.
   */
  conversation: "missing"
}

export type AgentTerminalInput = {
  /**
   * What the user typed or pasted.
   */
  data: string
}

export type AgentTerminalSize = {
  cols: number
  rows: number
}

export type AgentTerminalDocument = {
  /**
   * The open document's path in the workspace folder; empty when none is open.
   */
  path: string
}

/**
 * The structured result of `open_document`.
 */
export type AgentTerminalOpenDocument = {
  /**
   * Whether a document is open in Kition.
   */
  open: boolean
  /**
   * Its path in the workspace folder.
   */
  path?: string
  /**
   * Its path on disk.
   */
  absolutePath?: string
}

/**
 * The terminal of a session whose agent runs in one (kind `terminal` in agent-agents.schema.json). GET /agent/sessions/{id}/terminal?after=<seq>&cols=&rows= starts the agent on first use and streams NDJSON: one `output` line per piece of output after `after`, oldest first (the runtime keeps the last 512 KiB), then one `exit` line when the program ends. Claude Code goes on with the chat's conversation each time it starts, after its exit and after Kition was quit: it says at POST .../terminal/conversation which conversation it is in (its `session_id` and the `prompt`, with every message and at the end of every turn; the answer is empty), and with the call `note_conversation` of the session's MCP server, which is not among the tools it lists, when the person changes it with /clear or /resume; the chat is called what Claude Code calls it. When that conversation has no record on this computer, the first line of the stream is a `conversation` line and a new one begins. POST .../terminal/input writes `input`; POST .../terminal/resize and .../terminal/restart take a `size`. Kition never types into the terminal on its own. The window also tells the runtime which document is open beside the terminal (POST .../terminal/document, a `document`), and the agent reads it through the session's own MCP server at POST /agent/sessions/{id}/mcp (server `kition-context`, one read-only tool `open_document`, reached with the session's scoped token from transport.schema.json), since nothing typed in the terminal carries it. The agent reaches Kition's kit tools at the session's own POST /agent/sessions/{id}/mcp/kits (the tools POST /mcp/kits serves, with the same token, as an agent of the session's own, so one session's undo never takes back another's edit): each kit write it asks for is logged in the session's log as `tool/call` when it starts and `tool/result` with the kit's receipt (or its error) when it ends, in a turn opened at the first write and ended when the terminal exits, after the writes under way; the `exit` line follows that end, so the window reads what the session changed from the log.
 */
export type AgentTerminalContract = AgentTerminalLine
