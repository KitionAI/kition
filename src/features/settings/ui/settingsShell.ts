import { createContext, useContext } from 'react'

/** What Settings was last asked to show on the page: a row and what the person came to do. */
export type SettingsPageTarget = {
  row?: string
  intent?: string
  /** A new id asks again for the same row. */
  id: number
}

/** What a settings page asks of the Settings page around it. */
export type SettingsShell = {
  /** Marks the secret `settingKey` as typed but not saved (or saved, with `false`): leaving then asks first. */
  setUnsavedSecret: (settingKey: string, unsaved: boolean) => void
  /** What Esc does before it closes Settings, while the page shows something over its first view; `null` for none. */
  setBack?: (back: (() => void) | null) => void
  /** The row a search result or a deep link is showing: a page opens what holds it (a closed section, a provider). */
  target?: SettingsPageTarget | null
}

const noShell: SettingsShell = {
  setUnsavedSecret: () => {},
  target: null,
}

export const SettingsShellContext = createContext<SettingsShell>(noShell)

export function useSettingsShell(): SettingsShell {
  return useContext(SettingsShellContext)
}
