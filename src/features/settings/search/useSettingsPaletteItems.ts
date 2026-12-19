import { useMemo } from 'react'
import { useTranslation } from '@/i18n'
import type { SettingsTarget } from '../openSettings'
import type { SettingsRowKey } from '../sections/sectionRegistry'
import { buildSettingsEntries } from './settingsIndex'

/** The rows people change most, which the command palette lists after the pages. */
const PALETTE_ROWS: readonly SettingsRowKey[] = [
  'general.theme',
  'general.language',
  'display.zoomLevel',
  'display.reduceMotion',
  'providers.apiKey',
  'agents.defaultAgent',
  'agents.kitEditMode',
  'proxy.enabled',
  'general.autoCheckUpdates',
]

export type SettingsPaletteItem = {
  /** `settings.<page>` or `setting.<settingKey>`. */
  key: string
  title: string
  hint: string
  target: SettingsTarget
}

/** "Settings: <page>" for every page, then "Settings: <row>" for the most used rows, in the language shown. */
export function useSettingsPaletteItems(): SettingsPaletteItem[] {
  const { t, i18n } = useTranslation('settings')
  return useMemo(() => {
    const entries = buildSettingsEntries(t)
    const name = (title: string) => t('search.paletteItem', { name: title })
    const pages = entries.filter((entry) => !entry.row).map((entry) => ({
      key: `settings.${entry.page}`,
      title: name(entry.title),
      hint: entry.description || entry.place,
      target: { page: entry.page },
    }))
    const rows = PALETTE_ROWS.flatMap((row) => {
      const entry = entries.find((item) => item.row === row)
      return entry ? [{ key: `setting.${row}`, title: name(entry.title), hint: entry.place, target: { page: entry.page, row } }] : []
    })
    return [...pages, ...rows]
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [t, i18n.language])
}
