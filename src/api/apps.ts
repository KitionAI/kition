/**
 * The AI apps on this computer and the `kition` command line Kition brings for them
 * (`crates/kition-api/src/apps.rs`). Every answer is the state after the request.
 */
import request from './request'
import type { AppsApp, AppsCommand, AppsProblem, AppsState, AppsTerminal } from './generated/apps'

export type { AppsApp, AppsCommand, AppsProblem, AppsState, AppsTerminal }

const quiet = { suppressErrorMessage: true }

export function aiApps() {
  return request.get<AppsState>('/v1/apps', quiet)
}

/** Puts the command in place again after the computer refused it. */
export function retryAppsCommand() {
  return request.post<AppsState>('/v1/apps/command/retry', undefined, quiet)
}

/** Puts the command in place, or takes it away and keeps it away. */
export function setAppsCommand(enabled: boolean) {
  return request.put<AppsState>('/v1/apps/command', { enabled }, quiet)
}
