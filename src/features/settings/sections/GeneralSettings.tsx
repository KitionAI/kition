import { normalizeTranslationTargetPreference, TRANSLATION_LANGUAGES, translationLanguageEndonym, type TranslationTargetPreference } from '@/lib/translationLanguages'
import { createDefaultDesktopSettings } from '@/services/desktopSettings'
import { getLocaleEndonym, setCurrentLocale, SUPPORTED_LOCALES, useTranslation, type Locale } from '@/i18n'
import { SettingsGroup, SettingsPage } from '@/features/settings/ui/SettingsPage'
import { SelectRow, SwitchRow } from '@/features/settings/ui/rows'
import { useSettingsStore } from '@/features/settings/ui/useSettingsStore'

const defaults = createDefaultDesktopSettings().general

/** Settings › General: the language, and how Kition starts and quits. */
export function GeneralSettings() {
  const { t } = useTranslation('settings')
  const store = useSettingsStore()
  const general = store.settings.general

  if (store.loading) {
    return (
      <SettingsPage title={t('general.paneTitle')} description={t('general.paneDescription')}>
        <div className="settings-pane-loading">{t('general.loading')}</div>
      </SettingsPage>
    )
  }

  function setGeneral<Field extends keyof typeof general>(field: Field, value: (typeof general)[Field]) {
    store.apply(`general.${field}`, (current) => ({ ...current, general: { ...current.general, [field]: value } }))
  }

  return (
    <SettingsPage title={t('general.paneTitle')} description={t('general.paneDescription')} savedAt={store.savedAt}>
      <SettingsGroup title={t('language.label')}>
        <SelectRow<Locale>
          settingKey="general.language"
          title={t('language.label')}
          description={t('language.description')}
          value={general.language}
          options={SUPPORTED_LOCALES.map((locale) => ({ value: locale, label: getLocaleEndonym(locale) }))}
          onChange={(value) => store.apply('general.language', (current) => ({ ...current, general: { ...current.general, language: value } }), {
            effect: (state) => { setCurrentLocale(state.general.language) },
          })}
          defaultValue={defaults.language}
          error={store.errorOf('general.language')}
        />
        <SelectRow<TranslationTargetPreference>
          settingKey="general.translationTargetLanguage"
          title={t('language.translationTarget.label')}
          description={t('language.translationTarget.description')}
          value={general.translationTargetLanguage}
          options={[
            { value: 'auto', label: t('language.translationTarget.auto') },
            ...TRANSLATION_LANGUAGES.map((language) => ({ value: language, label: translationLanguageEndonym(language) })),
          ]}
          onChange={(value) => setGeneral('translationTargetLanguage', normalizeTranslationTargetPreference(value))}
          defaultValue={defaults.translationTargetLanguage}
          error={store.errorOf('general.translationTargetLanguage')}
          testId="settings-translation-target"
        />
      </SettingsGroup>
      <SettingsGroup title={t('general.launchSection')}>
        <SwitchRow
          settingKey="general.restoreWorkspaceOnLaunch"
          title={t('general.restoreWorkspaceOnLaunch')}
          checked={general.restoreWorkspaceOnLaunch}
          onCheckedChange={(checked) => setGeneral('restoreWorkspaceOnLaunch', checked)}
          defaultChecked={defaults.restoreWorkspaceOnLaunch}
          error={store.errorOf('general.restoreWorkspaceOnLaunch')}
        />
        <SwitchRow
          settingKey="general.confirmBeforeQuit"
          title={t('general.confirmBeforeQuit')}
          checked={general.confirmBeforeQuit}
          onCheckedChange={(checked) => setGeneral('confirmBeforeQuit', checked)}
          defaultChecked={defaults.confirmBeforeQuit}
          error={store.errorOf('general.confirmBeforeQuit')}
        />
      </SettingsGroup>
    </SettingsPage>
  )
}
