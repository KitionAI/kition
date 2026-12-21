import type { SettingsRowKey, SettingsSectionKey } from './sections/sectionRegistry'

/** Where Settings opens: a page, a row on it, and what the person came to do there. */
export type SettingsTarget = {
  page: SettingsSectionKey
  /** The row to scroll to, focus and tint (its `settingKey`). */
  row?: SettingsRowKey
  /** What the person came to do; a page may use it (Models & providers: the provider to show). */
  intent?: string
}

let opener: ((target: SettingsTarget) => void) | null = null

/**
 * Opens Settings at `target`. Every place that opens Settings comes through here: the sidebar, the
 * menu, the shortcut, the command palette, the agent panel, a kit's `settings.open`.
 */
export function openSettings(target: SettingsTarget) {
  opener?.(target)
}

/** The shell, which shows Settings, says how; returns the undo. */
export function setSettingsOpener(next: (target: SettingsTarget) => void): () => void {
  opener = next
  return () => {
    if (opener === next) opener = null
  }
}

let leaveGuard: ((leave: () => void) => void) | null = null

/**
 * Leaves the Settings page that is open, then runs `leave`: at once when nothing would be lost, or
 * after the person chose Discard when a secret they typed is not saved (Stay runs nothing). Runs
 * `leave` at once while Settings is closed. Every programmatic way out of Settings comes through
 * here (a Help menu row, a checklist item), like Back and Esc.
 */
export function leaveSettings(leave: () => void) {
  if (leaveGuard) leaveGuard(leave)
  else leave()
}

/** The open Settings page says how it lets the person leave; returns the undo. */
export function setSettingsLeaveGuard(next: (leave: () => void) => void): () => void {
  leaveGuard = next
  return () => {
    if (leaveGuard === next) leaveGuard = null
  }
}
