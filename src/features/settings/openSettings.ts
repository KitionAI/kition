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
