import type { SettingsRowKey, SettingsSectionKey } from '../sections/sectionRegistry'

/**
 * A translation key of the text that is searched: in the `settings` namespace, or `<ns>:<key>` for
 * another namespace. The text is read in the language shown, so every language searches its own.
 */
type SearchText = string

/** One row of a page in the search: its setting, title, description and keywords. */
type SettingsRowSearch = {
  row: SettingsRowKey
  title: SearchText
  description?: SearchText
  /** Other words people use for it, comma-separated in the translation. */
  keywords?: SearchText
}

/** What the search finds on one settings page: the page itself and each of its rows. */
export type SettingsPageSearch = {
  page: SettingsSectionKey
  title: SearchText
  description?: SearchText
  keywords: SearchText
  rows: readonly SettingsRowSearch[]
}
