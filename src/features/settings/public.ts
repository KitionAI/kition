/**
 * Public entry of the settings feature for other features: opening Settings at a page and a row
 * (`openSettings`), the app's keyboard shortcuts as the person set them (`useAppShortcut`), and the row components a feature uses to draw its own rows inside a settings
 * page. Import from here, never from internal modules (enforced by tooling/dependency-cruiser.cjs).
 */
export { openSettings, type SettingsTarget } from './openSettings'
export { SettingsGroup } from './ui/SettingsPage'
export { SettingsRow } from './ui/SettingsRow'
export { useSettingsPaletteItems } from './search/useSettingsPaletteItems'
export { useAppShortcut, useAppShortcuts } from './useAppShortcut'
