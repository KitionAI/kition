import { COMMUNITY_LINKS } from '@/features/community/public'
import { SupportAndTrustSettings } from '@/features/support/public'
import { useUpdateState } from '@/features/updates/public'
import { openExternalURL } from '@/services/desktop'
import { useTranslation } from '@/i18n'
import { Button } from '@kition/tessera/ui'
import { SettingsGroup, SettingsPage } from '@/features/settings/ui/SettingsPage'
import { SettingsRow } from '@/features/settings/ui/SettingsRow'
import { NavigationRow } from '@/features/settings/ui/rows'
import { KITION_REPOSITORY_URL } from './AboutSettings'

const communityURL = (id: 'discord' | 'reddit') => COMMUNITY_LINKS.find((link) => link.id === id)?.url ?? ''

/** Settings › Help & feedback: Getting Started again, support and feedback, the documentation, the community. */
export function HelpSettings() {
  const { t } = useTranslation('settings')
  const updateState = useUpdateState()
  return (
    <SettingsPage title={t('help.paneTitle')} description={t('help.paneDescription')}>
      <SettingsGroup title={t('help.gettingStartedSection')}>
        <NavigationRow
          title={t('help.gettingStarted')}
          description={t('help.gettingStartedDescription')}
          actionLabel={t('help.reopenGettingStarted')}
          onClick={() => window.dispatchEvent(new CustomEvent('kition:onboarding:open'))}
          testId="reopen-getting-started"
        />
        <NavigationRow
          title={t('help.docs')}
          description={t('help.docsDescription')}
          actionLabel={t('help.openDocs')}
          onClick={() => void openExternalURL(`${KITION_REPOSITORY_URL}#readme`)}
        />
      </SettingsGroup>
      <SupportAndTrustSettings
        parts={['help']}
        appVersion={__APP_VERSION__}
        appCommit={__APP_COMMIT__}
        buildIdentity={__APP_BUILD_IDENTITY__}
        builtAt={__APP_BUILD_AT__}
        updateState={updateState}
      />
      <SettingsGroup title={t('help.communitySection')}>
        <SettingsRow title={t('help.community')} description={t('help.communityDescription')}>
          <Button size="md" variant="secondary" onClick={() => void openExternalURL(communityURL('discord'))}>{t('help.openDiscord')}</Button>
          <Button size="md" variant="secondary" onClick={() => void openExternalURL(communityURL('reddit'))}>{t('help.openReddit')}</Button>
        </SettingsRow>
      </SettingsGroup>
    </SettingsPage>
  )
}
