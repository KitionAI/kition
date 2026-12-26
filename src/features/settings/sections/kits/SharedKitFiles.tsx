import { useCallback, useEffect, useState } from 'react'
import { Button, useConfirm } from '@kition/tessera/ui'
import { cleanSharedKitFiles, sharedKitFiles, type KitsSharedFile } from '@/api/kits'
import { formatUpdateBytes } from '@/features/updates/public'
import { SettingsGroup } from '@/features/settings/ui/SettingsPage'
import { SettingsRow } from '@/features/settings/ui/SettingsRow'
import { useTranslation } from '@/i18n'
import { kitByName } from '@/lib/kitCatalog'
import { useDelayedFlag } from '@/lib/useDelayedFlag'
import { sharedResources, type SharedResource } from './sharedFileGroups'

/** The fonts and other files several kits use, each kept once; and those none uses any more, to remove. */
export function SharedKitFiles({ onCleaned }: { onCleaned: () => void }) {
  const { t } = useTranslation('settings')
  const confirm = useConfirm()
  const [files, setFiles] = useState<KitsSharedFile[] | null>(null)
  const [problem, setProblem] = useState<string | null>(null)
  const [cleaning, setCleaning] = useState(false)
  const loading = useDelayedFlag(files === null && problem === null, 200)

  const read = useCallback(() => sharedKitFiles().then(
    (found) => {
      setFiles(found)
      setProblem(null)
    },
    () => setProblem(t('kits.loadFailed')),
  ), [t])
  useEffect(() => {
    void read()
  }, [read])

  const unused = files?.filter((file) => file.path === null) ?? []
  const size = formatUpdateBytes(unused.reduce((sum, file) => sum + file.size, 0))
  const clean = async () => {
    if (!(await confirm({ title: t('kits.cleanTitle'), message: t('kits.cleanMessage', { size }), confirmLabel: t('kits.clean'), testId: 'kits-clean-confirm' }))) return
    setCleaning(true)
    try {
      await cleanSharedKitFiles()
      await read()
      onCleaned()
    } catch (error) {
      setProblem(error instanceof Error ? error.message : String(error))
    } finally {
      setCleaning(false)
    }
  }

  return (
    <>
      {problem ? (
        <div className="settings-page-note is-error flex items-center justify-between gap-3" role="alert">
          {problem}
          <Button size="sm" variant="secondary" onClick={() => void read()}>{t('kits.retry')}</Button>
        </div>
      ) : null}
      {loading ? <p className="settings-pane-loading" role="status">{t('kits.loading')}</p> : null}
      {unused.length ? (
        <SettingsGroup title={t('kits.unused')}>
          <SettingsRow title={t('kits.unusedFiles', { count: unused.length, size })} description={t('kits.unusedDescription')}>
            <Button size="sm" variant="secondary" onClick={() => void clean()} disabled={cleaning} data-testid="kits-clean">{t('kits.clean')}</Button>
          </SettingsRow>
        </SettingsGroup>
      ) : null}
      {sharedResources(files ?? []).map(({ kind, title, resources }) => (
        <SettingsGroup key={kind} title={t(`kits.kind.${kind}`, { defaultValue: title })} description={t('kits.filesDescription')}>
          {resources.map((resource) => <ResourceRow key={resource.id} resource={resource} />)}
        </SettingsGroup>
      ))}
    </>
  )
}

function ResourceRow({ resource }: { resource: SharedResource }) {
  const { t } = useTranslation('settings')
  const kits = resource.kits.map((kit) => kitByName(kit)?.title ?? kit)
  const about = [t('kits.fileCount', { count: resource.files }), formatUpdateBytes(resource.size), ...resource.licenses]
  return (
    <div className="settings-row" data-testid="shared-resource" data-resource={resource.id} data-standing={resource.standing}>
      <div className="settings-row-copy">
        <strong>{resource.title}</strong>
        <p>{about.join(' · ')}</p>
        <p className="settings-row-note">{t('kits.usedBy', { kits: kits.join(', ') })}</p>
      </div>
      <div className="settings-row-control text-[13px] text-muted-foreground">{t(`kits.standing.${resource.standing}`)}</div>
    </div>
  )
}
