import { createInstance, type TFunction } from 'i18next'
import { describe, expect, it } from 'vitest'

import { parseAppLocation } from '@/app/appLocation'
import { SUPPORTED_LOCALES } from '@/i18n/types'
import { settingsSections } from '../sections/sectionRegistry'
import { buildSettingsEntries, foldSearchText, searchSettings, settingsPageSearches } from './settingsIndex'

const bundles = import.meta.glob<Record<string, unknown>>('../../../i18n/locales/*/{settings,agent}.json', { eager: true, import: 'default' })

/** The `settings` namespace's `t` of `locale`, as Settings reads it (other namespaces as `ns:key`). */
function settingsT(locale: string): TFunction {
  const read = (ns: string) => bundles[`../../../i18n/locales/${locale}/${ns}.json`]
  const i18n = createInstance()
  void i18n.init({
    lng: locale,
    fallbackLng: false,
    ns: ['settings', 'agent'],
    defaultNS: 'settings',
    resources: { [locale]: { settings: read('settings'), agent: read('agent') } },
    initAsync: false,
  })
  return i18n.getFixedT(locale, 'settings')
}

const registered = settingsSections.flatMap((section) => section.settingKeys.map((row) => ({ page: section.key, row })))

describe('the settings search index', () => {
  it('has one declarative search per page, and every setting of the registry as a row of its own page', () => {
    expect(settingsPageSearches.map((search) => search.page)).toEqual(settingsSections.map((section) => section.key))
    for (const section of settingsSections) {
      const search = settingsPageSearches.find((item) => item.page === section.key)!
      expect(search.rows.map((row) => row.row).sort()).toEqual([...section.settingKeys].sort())
    }
  })

  it.each([...SUPPORTED_LOCALES])('reaches every page and every row by search and by deep link in %s', (locale) => {
    const t = settingsT(locale)
    const entries = buildSettingsEntries(t)
    for (const entry of entries) {
      // Every text is translated (no key shows through), and the title finds the entry.
      expect(entry.title).not.toMatch(/^[\w-]+(\.[\w-]+)+$/)
      expect(entry.fields.join(' ')).not.toMatch(/\{\{|search\.keywords/)
      const found = searchSettings(entry.title, entries)
      expect(found.some((result) => result.page === entry.page && result.row === entry.row), `${locale}: ${entry.title}`).toBe(true)
    }
    for (const { page, row } of registered) {
      expect(entries.filter((entry) => entry.row === row)).toEqual([expect.objectContaining({ page, row })])
      expect(parseAppLocation({ pathname: '/settings', search: `?section=${page}&row=${row}`, state: null }))
        .toEqual({ view: 'settings', section: page, row })
    }
  })

  it('ranks page title, then row title, then description, then keywords', () => {
    const entries = buildSettingsEntries(settingsT('en-US'))
    // "Appearance" is a page title; "theme" is a row title (Theme) and in the page's description and keywords.
    expect(searchSettings('appearance', entries)[0]).toMatchObject({ page: 'display', row: undefined })
    expect(searchSettings('theme', entries)[0]).toMatchObject({ page: 'display', row: 'general.theme' })
    // Only keywords: "dark mode" names the theme row and the page.
    expect(searchSettings('dark mode', entries).map((result) => result.id)).toEqual(expect.arrayContaining(['display/general.theme']))
    expect(searchSettings('telemetry', entries)[0].page).toBe('privacy')
    expect(searchSettings('', entries)).toEqual([])
  })

  it('folds case and accents and matches Chinese by substring', () => {
    expect(foldSearchText('Thème SOMBRE')).toBe('theme sombre')
    expect(searchSettings('MODE SOMBRE', buildSettingsEntries(settingsT('fr-FR')))[0]).toMatchObject({ row: 'general.theme' })
    expect(searchSettings('apparence', buildSettingsEntries(settingsT('fr-FR')))[0]).toMatchObject({ page: 'display' })
    const chinese = buildSettingsEntries(settingsT('zh-CN'))
    expect(searchSettings('深色', chinese)[0]).toMatchObject({ row: 'general.theme' })
    expect(searchSettings('代理', chinese).map((result) => result.page)).toContain('network')
    expect(searchSettings('ТЁМНАЯ', buildSettingsEntries(settingsT('ru-RU')))[0]).toMatchObject({ row: 'general.theme' })
  })

  it('says where each result is, Advanced pages included', () => {
    const entries = buildSettingsEntries(settingsT('en-US'))
    expect(searchSettings('use proxy', entries)[0]).toMatchObject({ row: 'proxy.enabled', place: 'Advanced › Network' })
    expect(searchSettings('network', entries)[0]).toMatchObject({ page: 'network', place: 'Advanced' })
    expect(searchSettings('debug mode', entries)[0]).toMatchObject({ row: 'general.debug', place: 'Advanced › Developer' })
  })

  it('adds the pages that only mention the query last, once', () => {
    const entries = buildSettingsEntries(settingsT('en-US'))
    const results = searchSettings('zzz-only-mentioned', entries, ['about', 'about'])
    expect(results.map((result) => result.id)).toEqual(['about'])
    const theme = searchSettings('theme', entries, ['display', 'help'])
    expect(theme.at(-1)).toEqual({ page: 'help', title: 'Help & feedback', place: '', id: 'help' })
    expect(theme.filter((result) => result.page === 'display' && !result.row)).toHaveLength(1)
  })
})
