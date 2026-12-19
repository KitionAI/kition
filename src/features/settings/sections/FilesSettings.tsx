import { useEffect, useState } from 'react'
import { getDesktopInfo, openRuntimePath, type DesktopInfo } from '@/services/desktop'
import { OnboardingGuidesPanel } from '@/features/settings/OnboardingGuidesPanel'
import { SettingsGroup, SettingsPage } from '@/features/settings/ui/SettingsPage'
import { NavigationRow } from '@/features/settings/ui/rows'
import { useTranslation } from '@/i18n'

type FolderKind = 'data' | 'cache' | 'logs' | 'exports'

/** Settings › Files & data: the folders Kition keeps on this computer, and sample data to import. */
export function FilesSettings() {
  const { t } = useTranslation('settings')
  const [desktopInfo, setDesktopInfo] = useState<DesktopInfo | null>(null)
  const [loading, setLoading] = useState(true)
  const [guidesOpen, setGuidesOpen] = useState(false)

  useEffect(() => {
    let mounted = true
    getDesktopInfo()
      .then((info) => {
        if (mounted) setDesktopInfo(info)
      })
      .catch(() => {})
      .finally(() => {
        if (mounted) setLoading(false)
      })
    return () => {
      mounted = false
    }
  }, [])

  const folders: Array<{ label: string; kind: FolderKind; path: string }> = [
    { label: t('runtime.dataDir'), kind: 'data', path: desktopInfo?.data_dir || '' },
    { label: t('runtime.cacheDir'), kind: 'cache', path: desktopInfo?.cache_dir || '' },
    { label: t('runtime.logsDir'), kind: 'logs', path: desktopInfo?.logs_dir || '' },
    { label: t('runtime.exportsDir'), kind: 'exports', path: desktopInfo?.exports_dir || '' },
  ]

  return (
    <SettingsPage title={t('runtime.paneTitle')} description={t('runtime.paneDescription')}>
      <SettingsGroup title={t('runtime.section')}>
        {loading ? <div className="settings-pane-loading">{t('runtime.loading')}</div> : null}
        {!loading && !desktopInfo ? <div className="settings-pane-empty">{t('runtime.empty')}</div> : null}
        {!loading && desktopInfo ? folders.map((folder) => (
          <NavigationRow
            key={folder.kind}
            title={folder.label}
            description={folder.path || t('runtime.desktopOnly')}
            actionLabel={t('common.open')}
            onClick={() => void openRuntimePath(folder.kind)}
          />
        )) : null}
      </SettingsGroup>
      <SettingsGroup title={t('runtime.sampleDataSection')} description={t('runtime.sampleDataDescription')}>
        <NavigationRow
          title={t('runtime.onboardingGuides')}
          description={t('runtime.onboardingGuidesDescription')}
          actionLabel={t('common.open')}
          onClick={() => setGuidesOpen(true)}
          testId="settings-open-sample-data"
        />
      </SettingsGroup>
      {guidesOpen ? <OnboardingGuidesPanel onClose={() => setGuidesOpen(false)} /> : null}
    </SettingsPage>
  )
}
