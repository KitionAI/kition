import { useEffect, useRef, useState } from 'react'
import { ChevronRightIcon as ChevronRight } from '@kition/tessera/icons/react'
import { Button, Segmented } from '@kition/tessera/ui'
import type { KitsPrograms } from '@/api/kits'
import { KitIcon } from '@/components/KitIcon'
import { formatUpdateBytes } from '@/features/updates/public'
import { SettingsGroup, SettingsPage } from '@/features/settings/ui/SettingsPage'
import { SettingsRow } from '@/features/settings/ui/SettingsRow'
import { useTranslation } from '@/i18n'
import { fileManagerContext } from '@/lib/fileManager'
import { kitCatalog, type KitCatalogEntry } from '@/lib/kitCatalog'
import { useDelayedFlag } from '@/lib/useDelayedFlag'
import { isDesktopRuntime, openRuntimePath } from '@/services/desktop'
import { KitDetail } from './KitDetail'
import { KitProgramControl, KitProgramProblem } from './KitProgramControl'
import { KitSearchField } from './KitSearchField'
import { SharedKitFiles } from './SharedKitFiles'
import { canInstall, useKitPrograms, type KitProgramsStore } from './useKitPrograms'

type View = 'kits' | 'files'

/**
 * Settings > Kits: every kit of this build with its background program, the files the kits share, and
 * the room both take. A kit opens to its formats and commands.
 */
export function KitsSettings() {
  const { t } = useTranslation('settings')
  const store = useKitPrograms()
  const [view, setView] = useState<View>('kits')
  const [open, setOpen] = useState<string | null>(null)
  const [query, setQuery] = useState('')
  // The kit last opened, whose row gets the focus back.
  const [last, setLast] = useState<string | null>(null)

  const entry = open ? kitCatalog().find((kit) => kit.name === open) : undefined
  if (entry) {
    return (
      <KitDetail
        entry={entry}
        store={store}
        onBack={() => {
          setLast(entry.name)
          setOpen(null)
        }}
      />
    )
  }

  return (
    <SettingsPage title={t('kits.paneTitle')} description={t('kits.paneDescription')} testId="kits-settings">
      <Segmented<View>
        label={t('kits.paneTitle')}
        value={view}
        segments={[{ value: 'kits', label: t('kits.kitsTab') }, { value: 'files', label: t('kits.filesTab') }]}
        onChange={setView}
        testId="kits-view"
        className="mb-6"
      />
      {view === 'files'
        ? <SharedKitFiles onCleaned={store.refresh} />
        : <KitList store={store} query={query} onQueryChange={setQuery} onOpen={setOpen} focus={last} />}
    </SettingsPage>
  )
}

type KitListProps = {
  store: KitProgramsStore
  query: string
  onQueryChange: (query: string) => void
  onOpen: (kit: string) => void
  focus: string | null
}

function KitList({ store, query, onQueryChange, onOpen, focus }: KitListProps) {
  const { t } = useTranslation('settings')
  const { t: tWorkspace } = useTranslation('workspace')
  const [openFailed, setOpenFailed] = useState(false)
  const loading = useDelayedFlag(store.state === null && !store.failed, 200)

  const openFolder = async () => {
    try {
      await openRuntimePath('kits')
      setOpenFailed(false)
    } catch {
      setOpenFailed(true)
    }
  }

  if (!store.state) {
    if (!store.failed) return loading ? <p className="settings-pane-loading" role="status">{t('kits.loading')}</p> : null
    return (
      <div className="settings-page-note is-error flex items-center justify-between gap-3" role="alert">
        {t('kits.loadFailed')}
        <Button size="sm" variant="secondary" onClick={store.refresh}>{t('kits.retry')}</Button>
      </div>
    )
  }

  const { state } = store
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean)
  const rows = state.kits.flatMap((program) => {
    const entry = kitCatalog().find((kit) => kit.name === program.kit)
    if (!entry) return []
    const text = [entry.title, entry.name, entry.noun, ...entry.edits, ...entry.views].join(' ').toLowerCase()
    return words.every((word) => text.includes(word)) ? [{ entry, program }] : []
  })

  return (
    <>
      <div className="mb-3 flex flex-wrap items-center justify-between gap-3">
        <KitSearchField query={query} onQueryChange={onQueryChange} label={t('kits.filter')} width={260} testId="kits-filter" />
        <InstallAll state={state} store={store} />
      </div>
      <SettingsGroup>
        {rows.length ? rows.map(({ entry, program }) => (
          <div className="settings-row" key={entry.name} data-testid="kit-row" data-kit={entry.name} data-state={program.state}>
            <OpenKit entry={entry} focus={focus === entry.name} onOpen={onOpen} />
            <div className="settings-row-control">
              <KitProgramControl program={program} title={entry.title} store={store} />
            </div>
            <KitProgramProblem program={program} store={store} />
          </div>
        )) : <p className="settings-pane-empty">{t('kits.noMatch')}</p>}
      </SettingsGroup>
      <SettingsGroup title={t('kits.storage')}>
        <SettingsRow
          title={t('kits.storageSize', { size: formatUpdateBytes(state.storage.kits + state.storage.resources) })}
          description={t('kits.storageParts', { programs: formatUpdateBytes(state.storage.kits), files: formatUpdateBytes(state.storage.resources) })}
          note={<span className="break-all">{state.folder}</span>}
          error={openFailed ? tWorkspace('errors.openFolderFailed') : undefined}
        >
          {isDesktopRuntime() ? (
            <Button size="sm" variant="secondary" onClick={() => void openFolder()} data-testid="kits-open-folder">
              {t('kits.showFolder', fileManagerContext())}
            </Button>
          ) : null}
        </SettingsRow>
      </SettingsGroup>
    </>
  )
}

/** A kit's icon, name and files: opens its page. */
function OpenKit({ entry, focus, onOpen }: { entry: KitCatalogEntry; focus: boolean; onOpen: (kit: string) => void }) {
  const button = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    if (focus) button.current?.focus()
  }, [focus])
  const files = entry.edits.length ? entry.edits : entry.views
  return (
    <button type="button" ref={button} className="settings-kit-open" onClick={() => onOpen(entry.name)} data-testid="kit-open">
      <KitIcon kit={entry.name} small className="size-7" />
      <span className="min-w-0">
        <span className="flex items-center gap-1 text-sm font-medium text-foreground">
          {entry.title}
          <ChevronRight className="settings-kit-chevron size-3.5" aria-hidden="true" />
        </span>
        <span className="block truncate text-[13px] text-muted-foreground">{files.map((extension) => `.${extension}`).join('  ')}</span>
      </span>
    </button>
  )
}

/** Updates every program that is older than its editor; with none, downloads those that are not here. */
function InstallAll({ state, store }: { state: KitsPrograms; store: KitProgramsStore }) {
  const { t } = useTranslation('settings')
  const outdated = state.kits.filter((program) => program.state === 'outdated' && canInstall(program))
  const wanted = outdated.length ? outdated : state.kits.filter(canInstall)
  if (!wanted.length) return null
  const size = formatUpdateBytes(wanted.reduce((sum, program) => sum + (program.downloadSize ?? 0), 0))
  return (
    <Button
      size="sm"
      variant="secondary"
      onClick={() => void store.install(wanted.map((program) => program.kit))}
      data-testid="kits-install-all"
    >
      {t(outdated.length ? 'kits.updateAll' : 'kits.downloadAll', { size })}
    </Button>
  )
}
