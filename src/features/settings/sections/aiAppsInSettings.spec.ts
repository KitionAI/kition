import { createInstance, type TFunction } from 'i18next'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { SUPPORTED_LOCALES } from '@/i18n/types'

const bundles = import.meta.glob<Record<string, unknown>>('../../../i18n/locales/*/settings.json', { eager: true, import: 'default' })

function settingsT(locale: string): TFunction {
  const i18n = createInstance()
  const settings = bundles[`../../../i18n/locales/${locale}/settings.json`]
  void i18n.init({ lng: locale, fallbackLng: false, ns: ['settings'], defaultNS: 'settings', resources: { [locale]: { settings } }, initAsync: false })
  return i18n.getFixedT(locale, 'settings')
}

/** The registry and the search as they load in a Kition whose shell says `oneInstall`. */
async function settingsWith(oneInstall: boolean | undefined) {
  vi.resetModules()
  window.__KITION_DESKTOP__ = { shell: 'tauri', backendOrigin: '', platform: 'darwin', oneInstall }
  return { ...await import('./sectionRegistry'), ...await import('../search/settingsIndex') }
}

afterEach(() => { delete window.__KITION_DESKTOP__ })

describe('AI apps in Settings', () => {
  it.each([undefined, false])('is not there while Kition brings no command (%s)', async (oneInstall) => {
    const settings = await settingsWith(oneInstall)
    expect(settings.primarySettingsSections.map((section) => section.key)).not.toContain('apps')
    expect(settings.resolveSettingsSection('apps')).toBe('general')
    expect(settings.buildSettingsEntries(settingsT('en-US')).some((entry) => entry.page === 'apps')).toBe(false)
  })

  it('is after the local agents once Kition brings it, and found by search in every language', async () => {
    const settings = await settingsWith(true)
    const pages: string[] = settings.primarySettingsSections.map((section) => section.key)
    expect(pages.indexOf('apps')).toBe(pages.indexOf('agents') + 1)
    expect(settings.resolveSettingsSection('apps')).toBe('apps')
    for (const locale of SUPPORTED_LOCALES) {
      const entries = settings.buildSettingsEntries(settingsT(locale))
      const page = entries.find((entry) => entry.page === 'apps')!
      expect(page.title).not.toContain('sections.')
      for (const query of [page.title, 'cursor']) {
        expect(settings.searchSettings(query, entries).map((result) => result.page), `${locale}: ${query}`).toContain('apps')
      }
    }
  })
})
