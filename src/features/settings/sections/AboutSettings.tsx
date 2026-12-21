import { useState } from 'react'
import { Button } from '@kition/tessera/ui'
import { openExternalURL } from '@/services/desktop'
import { starKitionOnGitHub, useStarredOnGitHub } from '@/features/starPrompt/public'
import { SupportAndTrustSettings } from '@/features/support/public'
import { useUpdateState } from '@/features/updates/public'
import { getCurrentLocale, useTranslation } from '@/i18n'
import { SettingsGroup, SettingsPage } from '@/features/settings/ui/SettingsPage'
import { SettingsRow } from '@/features/settings/ui/SettingsRow'
import { NavigationRow } from '@/features/settings/ui/rows'
import { OpenSourceLicenses } from '@/features/settings/sections/OpenSourceLicenses'

function formatBuildTime(value: string) {
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) {
    return value
  }
  return date.toLocaleString(getCurrentLocale(), { hour12: false })
}

export const KITION_REPOSITORY_URL = 'https://github.com/KitionAI/kition'

/** Settings › About: the version and build, the licence, the open-source licences, and the source code. */
export function AboutSettings() {
  const { t } = useTranslation('settings')
  const updateState = useUpdateState()
  const [licensesOpen, setLicensesOpen] = useState(false)
  const starred = useStarredOnGitHub()

  return (
    <SettingsPage title={t('about.paneTitle')} description={t('about.paneDescription')}>
      <SettingsGroup title={t('about.buildSection')}>
        <SettingsRow
          title={t('about.appName')}
          description={t('about.buildInfo', { version: __APP_VERSION__, commit: __APP_COMMIT__, builtAt: formatBuildTime(__APP_BUILD_AT__) })}
        />
      </SettingsGroup>
      <SettingsGroup title={t('about.linksSection')}>
        <NavigationRow
          title={t('about.sourceCode')}
          description={t('about.sourceCodeDescription')}
          actionLabel={t('about.openGitHub')}
          onClick={() => void openExternalURL(KITION_REPOSITORY_URL)}
        />
        <NavigationRow
          title={t('about.reportIssue')}
          description={t('about.reportIssueDescription')}
          actionLabel={t('about.openIssues')}
          onClick={() => void openExternalURL(`${KITION_REPOSITORY_URL}/issues`)}
        />
        <NavigationRow
          title={t('about.license')}
          description={t('about.licenseDescription')}
          actionLabel={t('about.viewLicense')}
          onClick={() => void openExternalURL(`${KITION_REPOSITORY_URL}/blob/main/LICENSE`)}
        />
        <SettingsRow title={t('about.starOnGitHub')} description={t('about.starOnGitHubDescription')}>
          <Button size="md" variant="ghost" onClick={() => void starKitionOnGitHub()} data-testid="about-star-on-github">
            {starred ? t('about.starThanks') : t('about.starAction')}
          </Button>
        </SettingsRow>
        <SettingsRow title={t('about.openSourceLicenses')} description={t('about.openSourceLicensesDescription')}>
          <Button size="md" variant="secondary" aria-expanded={licensesOpen} onClick={() => setLicensesOpen((open) => !open)}>
            {licensesOpen ? t('about.hideOpenSourceLicenses') : t('about.viewOpenSourceLicenses')}
          </Button>
        </SettingsRow>
        {licensesOpen ? <OpenSourceLicenses /> : null}
      </SettingsGroup>
      <SupportAndTrustSettings
        parts={['legal']}
        appVersion={__APP_VERSION__}
        appCommit={__APP_COMMIT__}
        buildIdentity={__APP_BUILD_IDENTITY__}
        builtAt={__APP_BUILD_AT__}
        updateState={updateState}
      />
    </SettingsPage>
  )
}
