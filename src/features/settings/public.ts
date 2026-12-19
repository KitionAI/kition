/**
 * Public entry of the settings feature for other features: the row components a feature uses to
 * draw its own rows inside a settings page. Import from here, never from internal modules
 * (enforced by tooling/dependency-cruiser.cjs).
 */
export { SettingsGroup } from './ui/SettingsPage'
export { SettingsRow } from './ui/SettingsRow'
