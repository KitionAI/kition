import { KitionAccountPanel } from '@/features/account/public'
import { SettingsPage } from '@/features/settings/ui/SettingsPage'
import { useTranslation } from '@/i18n'

/**
 * Settings › Account & credits: the Kition account, its plan and credits. The sidebar's profile
 * button opens this page; there is no other account surface.
 */
export function AccountSettings() {
  const { t } = useTranslation('settings')
  return (
    <SettingsPage title={t('sections.account.label')} className="settings-account-pane">
      <KitionAccountPanel />
    </SettingsPage>
  )
}
