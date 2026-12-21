import { useState } from 'react'
import { CircleCheckIcon as CircleCheck } from '@kition/tessera/icons/react'
import { useChecklistProgress, useGoToChecklistItem } from '@/features/checklist/public'
import { COMMUNITY_LINKS } from '@/features/community/public'
import { KITION_CHANGELOG_URL, KITION_DOCUMENTATION_URL, SupportAndTrustSettings } from '@/features/support/public'
import { useUpdateState } from '@/features/updates/public'
import { openExternalURL } from '@/services/desktop'
import { setChecklistHidden } from '@/services/desktopState'
import { useTranslation } from '@/i18n'
import { Button } from '@kition/tessera/ui'
import { SettingsGroup, SettingsPage } from '@/features/settings/ui/SettingsPage'
import { SettingsRow } from '@/features/settings/ui/SettingsRow'
import { NavigationRow, SwitchRow } from '@/features/settings/ui/rows'
import { leaveSettings } from '@/features/settings/openSettings'

const communityURL = (id: 'discord' | 'reddit') => COMMUNITY_LINKS.find((link) => link.id === id)?.url ?? ''

/**
 * The Getting Started checklist: each item, done or with the way there, and whether the workspace's
 * home shows it. Hiding it or showing it again keeps what is done.
 */
function GettingStartedChecklistGroup() {
  const { t } = useTranslation('settings')
  const { t: tWorkspace } = useTranslation('workspace')
  const progress = useChecklistProgress()
  const goTo = useGoToChecklistItem()
  // The last change of "Show on the workspace home" was not stored: the row says so.
  const [failed, setFailed] = useState(false)
  if (!progress) return null
  return (
    <SettingsGroup title={t('help.checklistSection', { done: progress.done, total: progress.total })}>
      {progress.items.map((item) => item.doneAt ? (
        <SettingsRow
          key={item.id}
          title={tWorkspace(`checklist.items.${item.id}.title`)}
          description={tWorkspace(`checklist.items.${item.id}.description`)}
          kind="checklist"
        >
          <span className="settings-checklist-done" data-testid={`help-checklist-done-${item.id}`}>
            <CircleCheck className="size-4" aria-hidden="true" />
            {t('help.checklistDone')}
          </span>
        </SettingsRow>
      ) : (
        <NavigationRow
          key={item.id}
          title={tWorkspace(`checklist.items.${item.id}.title`)}
          description={tWorkspace(`checklist.items.${item.id}.description`)}
          actionLabel={t('help.checklistGo')}
          // Leaves Settings as Back does: asks first when a typed secret is not saved.
          onClick={() => leaveSettings(() => goTo(item.id))}
          testId={`help-checklist-go-${item.id}`}
        />
      ))}
      <SwitchRow
        settingKey="help.checklistOnHome"
        title={t('help.checklistOnHome')}
        description={t('help.checklistOnHomeDescription')}
        checked={!progress.hidden}
        onCheckedChange={(shown) => {
          setFailed(false)
          setChecklistHidden(!shown).catch((error: unknown) => {
            console.warn('[checklist] could not store whether the home shows the checklist', error)
            setFailed(true)
          })
        }}
        error={failed ? t('common.saveFailed') : undefined}
        testId="help-checklist-on-home"
      />
    </SettingsGroup>
  )
}

/** Settings › Help & feedback: Getting Started again, the documentation and changelog, support and feedback, the community. */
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
          onClick={() => void openExternalURL(KITION_DOCUMENTATION_URL)}
        />
        <NavigationRow
          title={t('help.changelog')}
          description={t('help.changelogDescription')}
          actionLabel={t('help.openChangelog')}
          onClick={() => void openExternalURL(KITION_CHANGELOG_URL)}
          testId="help-open-changelog"
        />
      </SettingsGroup>
      <GettingStartedChecklistGroup />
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
