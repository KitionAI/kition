/* eslint-disable */
/**
 * GENERATED FILE. Do not edit.
 * Source: contracts/runtime/apps.schema.json
 * Regenerate with: pnpm run contracts:generate
 */

export type AppsState = {
  command: AppsCommand
  /**
   * What typing kition in a terminal starts. own: the command Kition put in place. other: the one in `terminal`. maybe: the one in `terminal`, when the terminal's own settings name its folder. none: nothing.
   */
  typed: "none" | "own" | "other" | "maybe"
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
   * placing: being put in place now. failed: it could not be put in place or, when offBy names somebody, could not be taken away, and is still there. absent: this build brings no command.
   */
  state: "placed" | "placing" | "failed" | "off" | "absent"
  /**
   * The command's path, which stays the same over updates; null while no command is there, or it is off or absent. A failed update leaves the older one.
   */
  path: string | null
  /**
   * The version at the path.
   */
  version: string | null
  /**
   * Who turned the command off: the person here, or KITION_NO_COMMAND in Kition's environment. place: this Kition runs from a disk image or from among the downloads, puts no command in place there, and is to be put with the other applications first.
   */
  offBy: "person" | "environment" | "place" | null
  /**
   * Why it failed: why the command is not in place, or, when it is turned off, why it is still there.
   */
  problem: AppsProblem | null
  /**
   * The program of another installed Kition that provides the command now.
   */
  other: string | null
}

export type AppsProblem = {
  /**
   * write: the system did not let Kition write the path. run: the program at the path does not run. silent: it did not answer in time. wrong: it runs and is not the command this Kition brings. theirs: a file or folder that Kition did not put there, or that was changed since, is at the path. damaged: Kition's list of what it put there cannot be read; it begins again once the path and also are deleted. gone: it was in place and something deleted it. changed: the program at the path is another one than Kition put there; a new try puts Kition's back and keeps the other in the folder also. busy: another Kition is putting its own in place.
   */
  kind: "write" | "run" | "silent" | "wrong" | "theirs" | "damaged" | "gone" | "changed" | "busy"
  path: string | null
  /**
   * For damaged, the second file that is to be deleted; for changed, the folder that keeps the program that was at the path.
   */
  also?: string
  /**
   * The system's reason, in its words.
   */
  why: string | null
}

export type AppsTerminal = {
  path: string
  /**
   * The version its installation names; null when there is none to read. The program is not started.
   */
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
