/**
 * The settings search: one declarative `*.search.ts` per page (its title, description and keywords,
 * and each row's), read in the language shown, ranked page title > row title > description >
 * keywords, case- and diacritic-folded, and matched as substrings (so Chinese needs no word breaks).
 * Pages whose other text mentions the query come last (`settingsSearch.ts`).
 */
import type { TFunction } from 'i18next'

import {
  hasSettingsSection,
  isAdvancedSettingsSection,
  settingsSections,
  type SettingsRowKey,
  type SettingsSectionKey,
} from '../sections/sectionRegistry'
import { aboutSearch } from './about.search'
import { accountSearch } from './account.search'
import { agentsSearch } from './agents.search'
import { appsSearch } from './apps.search'
import { developerSearch } from './developer.search'
import { displaySearch } from './display.search'
import { extensionsSearch } from './extensions.search'
import { filesSearch } from './files.search'
import { generalSearch } from './general.search'
import { helpSearch } from './help.search'
import { kitsSearch } from './kits.search'
import { modelsSearch } from './models.search'
import { networkSearch } from './network.search'
import { notificationsSearch } from './notifications.search'
import { privacySearch } from './privacy.search'
import type { SettingsPageSearch } from './searchTypes'
import { shortcutsSearch } from './shortcuts.search'
import { updatesSearch } from './updates.search'

const pageSearches: Record<SettingsSectionKey, SettingsPageSearch> = {
  general: generalSearch,
  display: displaySearch,
  models: modelsSearch,
  agents: agentsSearch,
  apps: appsSearch,
  account: accountSearch,
  files: filesSearch,
  notifications: notificationsSearch,
  shortcuts: shortcutsSearch,
  updates: updatesSearch,
  privacy: privacySearch,
  network: networkSearch,
  kits: kitsSearch,
  extensions: extensionsSearch,
  developer: developerSearch,
  help: helpSearch,
  about: aboutSearch,
}

/** Every page's search, in navigation order. */
export const settingsPageSearches: readonly SettingsPageSearch[] = settingsSections.map((section) => pageSearches[section.key])

/** Lower case, without accents (é is e, й is и), full-width forms as ASCII. */
export function foldSearchText(text: string): string {
  return text.normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase()
}

/** One thing the search can find: a page, or a row on it. */
export type SettingsSearchEntry = {
  page: SettingsSectionKey
  row?: SettingsRowKey
  /** As shown. */
  title: string
  description: string
  /** Where it is: "Appearance", "Advanced › Network"; empty for a page outside a group. */
  place: string
  /** Folded title, description and keywords. */
  fields: readonly [string, string, string]
}

export type SettingsSearchResult = {
  page: SettingsSectionKey
  row?: SettingsRowKey
  title: string
  place: string
  /** A stable id for the list (`page` or `page/row`). */
  id: string
}

/** The text of a translation key, without `{{placeholders}}`. */
function read(t: TFunction, key: string | undefined): string {
  if (!key) return ''
  return String(t(key)).replace(/\{\{[^}]*\}\}/g, '').replace(/\s+/g, ' ').trim()
}

/** Every page this Kition has and every row, read through `t` (the `settings` namespace) in the language shown. */
export function buildSettingsEntries(t: TFunction): SettingsSearchEntry[] {
  const advanced = read(t, 'sections.advanced.label')
  const entries: SettingsSearchEntry[] = []
  for (const search of settingsPageSearches) {
    if (!hasSettingsSection(search.page)) continue
    const pageTitle = read(t, search.title)
    const pageDescription = read(t, search.description)
    const inAdvanced = isAdvancedSettingsSection(search.page)
    entries.push({
      page: search.page,
      title: pageTitle,
      description: pageDescription,
      place: inAdvanced ? advanced : '',
      fields: [foldSearchText(pageTitle), foldSearchText(pageDescription), foldSearchText(read(t, search.keywords))],
    })
    for (const row of search.rows) {
      const title = read(t, row.title)
      const description = read(t, row.description)
      entries.push({
        page: search.page,
        row: row.row,
        title,
        description,
        place: inAdvanced ? `${advanced} › ${pageTitle}` : pageTitle,
        fields: [foldSearchText(title), foldSearchText(description), foldSearchText(read(t, row.keywords))],
      })
    }
  }
  return entries
}

/**
 * How well `entry` matches every token: by the best field that holds them all (page title 5, row
 * title 4, description 3, keywords 2; a field that starts with the query ranks first in its tier),
 * then 1 when the tokens are spread over the fields; 0 for no match.
 */
function scoreEntry(entry: SettingsSearchEntry, query: string, tokens: string[]): number {
  const tiers = [entry.row ? 4 : 5, 3, 2]
  for (let index = 0; index < entry.fields.length; index += 1) {
    const field = entry.fields[index]
    if (tokens.every((token) => field.includes(token))) return tiers[index] * 2 + (field.startsWith(query) ? 1 : 0)
  }
  const all = entry.fields.join(' ')
  return tokens.every((token) => all.includes(token)) ? 2 : 0
}

/**
 * The results for `query` (as typed), best first, ties in navigation order; then each page in
 * `mentioned` (pages whose other text holds the query) that nothing above comes from.
 */
export function searchSettings(query: string, entries: readonly SettingsSearchEntry[], mentioned: readonly SettingsSectionKey[] = []): SettingsSearchResult[] {
  const folded = foldSearchText(query.trim())
  const tokens = folded.split(/\s+/).filter(Boolean)
  if (!tokens.length) return []
  const scored = entries
    .map((entry, order) => ({ entry, order, score: scoreEntry(entry, folded, tokens) }))
    .filter((item) => item.score > 0)
    .sort((a, b) => b.score - a.score || a.order - b.order)
  const results: SettingsSearchResult[] = scored.map(({ entry }) => ({
    page: entry.page,
    row: entry.row,
    title: entry.title,
    place: entry.place,
    id: entry.row ? `${entry.page}/${entry.row}` : entry.page,
  }))
  const found = new Set(results.map((result) => result.page))
  for (const page of mentioned) {
    if (found.has(page)) continue
    const entry = entries.find((item) => item.page === page && !item.row)
    if (!entry) continue
    found.add(page)
    results.push({ page, title: entry.title, place: entry.place, id: page })
  }
  return results
}
