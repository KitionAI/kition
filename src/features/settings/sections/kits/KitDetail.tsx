import { useEffect, useRef } from 'react'
import { ArrowLeftIcon as ArrowLeft } from '@kition/tessera/icons/react'
import { Button } from '@kition/tessera/ui'
import { KitIcon } from '@/components/KitIcon'
import { SettingsGroup } from '@/features/settings/ui/SettingsPage'
import { SettingsRow } from '@/features/settings/ui/SettingsRow'
import { useSettingsShell } from '@/features/settings/ui/settingsShell'
import { useTranslation } from '@/i18n'
import type { KitCatalogEntry } from '@/lib/kitCatalog'
import { KitCommands } from './KitCommands'
import { KitProgramControl, KitProgramProblem } from './KitProgramControl'
import type { KitProgramsStore } from './useKitPrograms'

/** One kit: its background program, the files it edits, and its commands. Back and Esc return to the list. */
export function KitDetail({ entry, store, onBack }: { entry: KitCatalogEntry; store: KitProgramsStore; onBack: () => void }) {
  const { t } = useTranslation('settings')
  const { setBack } = useSettingsShell()
  const back = useRef(onBack)
  back.current = onBack
  const button = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    button.current?.focus()
    setBack?.(() => back.current())
    return () => setBack?.(null)
  }, [setBack])

  const program = store.state?.kits.find((kit) => kit.kit === entry.name)
  const files = (extensions: readonly string[]) => extensions.map((extension) => `.${extension}`).join('  ')

  return (
    <div className="settings-pane" data-testid="kit-detail" data-kit={entry.name}>
      <Button ref={button} size="sm" variant="ghost" className="-ml-2 mb-3" onClick={onBack} data-testid="kit-back">
        <ArrowLeft className="size-4" aria-hidden="true" />
        {t('kits.paneTitle')}
      </Button>
      <header className="settings-pane-header flex items-center gap-4">
        <KitIcon kit={entry.name} className="size-12" />
        <div className="min-w-0">
          <h2>{entry.title}</h2>
          {program ? <p>{t('kits.version', { version: program.wanted })}</p> : null}
        </div>
      </header>
      {program ? (
        <SettingsGroup title={t('kits.program')}>
          <div className="settings-row" data-state={program.state}>
            <div className="settings-row-copy">
              <strong>{program.inUse ? t('kits.version', { version: program.inUse }) : t('kits.notDownloaded')}</strong>
              <p>{t('kits.programDescription', { kit: entry.title })}</p>
            </div>
            <div className="settings-row-control">
              <KitProgramControl program={program} title={entry.title} store={store} />
            </div>
            <KitProgramProblem program={program} store={store} />
          </div>
        </SettingsGroup>
      ) : null}
      <SettingsGroup title={t('kits.formats')}>
        {entry.edits.length ? <SettingsRow title={t('kits.edits')} description={files(entry.edits)} /> : null}
        {entry.views.length ? <SettingsRow title={t('kits.views')} description={files(entry.views)} /> : null}
      </SettingsGroup>
      <KitCommands entry={entry} />
    </div>
  )
}
