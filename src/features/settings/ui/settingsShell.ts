import { createContext, useContext } from 'react'

/** What a settings page asks of the Settings page around it. */
export type SettingsShell = {
  /** Marks the secret `settingKey` as typed but not saved (or saved, with `false`): leaving then asks first. */
  setUnsavedSecret: (settingKey: string, unsaved: boolean) => void
}

const noShell: SettingsShell = {
  setUnsavedSecret: () => {},
}

export const SettingsShellContext = createContext<SettingsShell>(noShell)

export function useSettingsShell(): SettingsShell {
  return useContext(SettingsShellContext)
}
