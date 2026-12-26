/* eslint-disable */
/**
 * GENERATED FILE. Do not edit.
 * Source: contracts/runtime/apps.schema.json
 * Regenerate with: pnpm run contracts:generate
 */

export type AppsState = {
  command: AppsCommand
  /**
   * The kition a terminal finds, when it is another one than Kition's; null when there is none.
   */
  terminal: AppsTerminal | null
  /**
   * The AI apps found on this computer.
   */
  apps: AppsApp[]
}

export type AppsCommand = {
  /**
   * placing: being put in place now. absent: this build brings no command.
   */
  state: "placed" | "placing" | "failed" | "off" | "absent"
  /**
   * The command's path, which stays the same over updates; null while no command is there. A failed update leaves the older one.
   */
  path: string | null
  /**
   * The version at the path.
   */
  version: string | null
  /**
   * Who turned the command off: the person here, or KITION_NO_COMMAND in Kition's environment.
   */
  offBy: "person" | "environment" | null
  /**
   * Why the command is not in place, when it failed.
   */
  problem: AppsProblem | null
  /**
   * The program of another installed Kition that provides the command now.
   */
  other: string | null
}

export type AppsProblem = {
  /**
   * write: the system did not let Kition write the path. run: the program at the path does not run. gone: it was in place and something deleted it. busy: another Kition is putting its own in place.
   */
  kind: "write" | "run" | "gone" | "busy"
  path: string | null
  /**
   * The system's reason, in its words.
   */
  why: string | null
}

export type AppsTerminal = {
  path: string
  version: string | null
  /**
   * Whether npm installed it.
   */
  npm: boolean
  /**
   * Whether it is older than the command Kition put in place.
   */
  older: boolean
}

export type AppsApp = {
  id: "claude" | "codex" | "cursor"
  name: string
  /**
   * What to paste into a terminal to connect the app; null while no command is there.
   */
  line: string | null
  /**
   * When the app last used the command (Unix milliseconds); null when it never did.
   */
  used: number | null
}

/**
 * PUT /v1/apps/command: turns the command on (it is put in place) or off (it is taken away).
 */
export type AppsSetCommand = {
  enabled: boolean
}

/**
 * GET /v1/apps, POST /v1/apps/command/retry and PUT /v1/apps/command: the kition command line Kition brings for other AI apps, and the AI apps on this computer that can use it. Every answer is the state after the request. Kition's own window alone may ask; a Kition that has this turned off answers 404.
 */
export type AppsContract = AppsState
