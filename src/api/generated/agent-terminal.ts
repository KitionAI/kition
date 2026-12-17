/* eslint-disable */
/**
 * GENERATED FILE. Do not edit.
 * Source: contracts/runtime/agent-terminal.schema.json
 * Regenerate with: pnpm run contracts:generate
 */

export type AgentTerminalLine = AgentTerminalOutput | AgentTerminalExit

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

/**
 * The terminal of a session whose agent runs in one (kind `terminal` in agent-agents.schema.json). GET /agent/sessions/{id}/terminal?after=<seq>&cols=&rows= starts the agent on first use and streams NDJSON: one `output` line per piece of output after `after`, oldest first (the runtime keeps the last 512 KiB), then one `exit` line when the program ends. POST .../terminal/input writes `input`; POST .../terminal/resize and .../terminal/restart take a `size`. Kition never types into the terminal on its own.
 */
export type AgentTerminalContract = AgentTerminalLine
