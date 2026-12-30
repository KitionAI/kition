/**
 * Public entry of the settings feature for other features: opening Settings at a page and a row
 * (`openSettings`), leaving it as Back does, asking first when a typed secret would be lost (`leaveSettings`), the app's keyboard shortcuts as the person set them (`useAppShortcut`; `isAppShortcut` for a control that uses keys itself), and the row components a feature uses to draw its own rows inside a settings
 * page. Import from here, never from internal modules (enforced by tooling/dependency-cruiser.cjs).
 */
export { leaveSettings, openSettings, type SettingsTarget } from './openSettings'
export { SettingsGroup } from './ui/SettingsPage'
export { SettingsRow } from './ui/SettingsRow'
export { useSettingsPaletteItems } from './search/useSettingsPaletteItems'
export { isAppShortcut, useAppShortcut, useAppShortcuts } from './useAppShortcut'
