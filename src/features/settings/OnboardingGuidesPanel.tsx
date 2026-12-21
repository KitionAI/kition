import { useCallback, useEffect, useState, type ReactNode } from 'react'
import i18next from 'i18next'
import { Button, Card, CardContent, useDialogFocus } from '@kition/tessera/ui'
import { listWorkspaceDocuments, type WorkspaceDocumentTreeItem } from '@/services/desktop'
import {
  onboardingGuideFolderExists,
  useImportOnboardingGuides,
  type OnboardingGuideManifest,
} from './useImportOnboardingGuides'
import { useImportOnboardingPacks, type OnboardingPackImportStatus } from './useImportOnboardingPacks'
import { DownloadIcon as Download, FolderCheckIcon as FolderCheck, LoaderCircleIcon as Loader2, RefreshCwIcon as RefreshCw, SparklesIcon as Sparkles, XIcon as X } from '@kition/tessera/icons/react'
import { useTranslation } from '@/i18n'
import { SettingsPaneHeader } from './ui/SettingsPage'
import {
  ONBOARDING_GUIDE_MANIFEST_URL,
  fetchOnboardingManifest,
  onboardingPackFolder,
  onboardingPackImported,
  type OnboardingManifest,
} from '@/features/onboarding/public'
import { readBundledAssetText } from '@/lib/bundledAssets'

type LoadState =
  | { kind: 'loading' }
  | { kind: 'error'; message: string }
  | {
    kind: 'ready'
    manifest: OnboardingGuideManifest
    packManifest: OnboardingManifest
    items: WorkspaceDocumentTreeItem[]
    rootPath: string
  }

export function OnboardingGuidesPanel({ onClose }: { onClose?: () => void } = {}) {
  const dialogRef = useDialogFocus<HTMLElement>()
  const { t } = useTranslation('settings')
  const [state, setState] = useState<LoadState>({ kind: 'loading' })

  const load = useCallback(async () => {
    setState({ kind: 'loading' })
    try {
      const [manifest, packManifest, ws] = await Promise.all([
        readBundledAssetText(ONBOARDING_GUIDE_MANIFEST_URL)
          .then((text) => JSON.parse(text) as OnboardingGuideManifest),
        fetchOnboardingManifest(),
        listWorkspaceDocuments(),
      ])
      setState({ kind: 'ready', manifest, packManifest, items: ws.items, rootPath: ws.root_path })
    } catch (err) {
      setState({ kind: 'error', message: (err as Error).message || i18next.t('onboardingGuides.noDetails', { ns: 'settings' }) })
    }
  }, [])

  useEffect(() => { void load() }, [load])

  useEffect(() => {
    if (!onClose) return
    const handler = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.stopPropagation()
        event.preventDefault()
        onClose()
      }
    }
    window.addEventListener('keydown', handler, true)
    return () => { window.removeEventListener('keydown', handler, true) }
  }, [onClose])

  const refreshWorkspace = useCallback(async () => {
    const ws = await listWorkspaceDocuments()
    setState((prev) => prev.kind === 'ready' ? { ...prev, items: ws.items, rootPath: ws.root_path } : prev)
  }, [])

  let content: ReactNode
  if (state.kind === 'loading') {
    content = (
      <div className="flex items-center gap-2 text-sm text-muted-foreground">
        <Loader2 className="h-4 w-4 animate-spin" /> {t('onboardingGuides.loadingManifest')}
      </div>
    )
  } else if (state.kind === 'error') {
    content = (
      <div className="space-y-3">
        <p className="text-sm text-red-600">{t('onboardingGuides.loadFailed', { message: state.message })}</p>
        <Button onClick={() => void load()} size="sm" variant="secondary">
          <RefreshCw className="mr-2 h-4 w-4" /> {t('onboardingGuides.retry')}
        </Button>
      </div>
    )
  } else {
    content = <OnboardingGuidesPanelReady state={state} refreshWorkspace={refreshWorkspace} reload={load} />
  }

  if (onClose) {
    return (
      <div className="settings-dialog-stage" role="presentation" onClick={onClose}>
        <section
          className="settings-dialog-window"
          onClick={(e) => e.stopPropagation()}
          ref={dialogRef}
          tabIndex={-1}
          role="dialog"
          aria-modal="true"
          aria-label={t('onboardingGuides.modalLabel')}
        >
          <button
            type="button"
            onClick={onClose}
            aria-label={t('onboardingGuides.close')}
            className="settings-dialog-close"
          >
            <X className="h-4 w-4" />
          </button>
          <div className="p-6">
            {content}
          </div>
        </section>
      </div>
    )
  }

  return <>{content}</>
}

function OnboardingGuidesPanelReady(props: {
  state: Extract<LoadState, { kind: 'ready' }>
  refreshWorkspace: () => Promise<void>
  reload: () => Promise<void>
}) {
  const { state, refreshWorkspace } = props
  const { t } = useTranslation('settings')
  const { status, importSingle, importAll } = useImportOnboardingGuides(
    state.manifest, state.items, refreshWorkspace,
  )
  const { status: packStatus, importPack } = useImportOnboardingPacks(state.packManifest, refreshWorkspace)

  const noWorkspace = !state.rootPath
  const busy = status.kind === 'running' || packStatus.kind === 'running'

  return (
    <div className="settings-pane">
      <SettingsPaneHeader
        title={t('onboardingGuides.paneTitle')}
        description={t('onboardingGuides.paneDescription')}
      />

      {noWorkspace ? (
        <div className="mb-4 rounded-md border border-amber-300 bg-amber-50 px-3 py-2 text-sm text-amber-900">
          {t('onboardingGuides.needWorkspace')}
        </div>
      ) : null}

      <div className="mb-3 text-[13px] font-semibold uppercase text-muted-foreground">
        {t('onboardingGuides.packs')}
      </div>
      <PackImportNotice status={packStatus} manifest={state.packManifest} />
      <div className="mb-6 grid gap-3">
        {state.packManifest.packs.map((pack) => {
          const imported = onboardingPackImported(state.items, state.packManifest, pack)
          const running = packStatus.kind === 'running' && packStatus.packId === pack.id
          return (
            <Card key={pack.id} data-testid={`onboarding-pack-${pack.id}`}>
              <CardContent className="flex items-start justify-between gap-3 p-5">
                <div className="space-y-1 min-w-0">
                  <div className="flex items-center gap-2">
                    <span className="font-medium">{pack.name}</span>
                    {imported ? (
                      <span className="inline-flex items-center gap-1 rounded-full bg-emerald-100 px-2 py-0.5 text-xs text-emerald-700">
                        <FolderCheck className="h-3 w-3" /> {t('onboardingGuides.imported')}
                      </span>
                    ) : (
                      <span className="rounded-full bg-muted px-2 py-0.5 text-xs text-muted-foreground">
                        {t('onboardingGuides.notImported')}
                      </span>
                    )}
                  </div>
                  <p className="text-xs text-muted-foreground line-clamp-2">{pack.summary}</p>
                  <p className="text-xs text-muted-foreground">
                    {t('onboardingGuides.fileCount', { count: pack.files.length })}
                  </p>
                </div>
                <Button
                  onClick={() => void importPack(pack.id)}
                  disabled={noWorkspace || busy}
                  size="sm"
                  variant={imported ? 'secondary' : 'primary'}
                >
                  {running
                    ? <><Loader2 className="mr-2 h-4 w-4 animate-spin" /> {t('onboardingGuides.importing')}</>
                    : imported
                      ? t('onboardingGuides.addMissing')
                      : <><Download className="mr-2 h-4 w-4" /> {t('onboardingGuides.import')}</>}
                </Button>
              </CardContent>
            </Card>
          )
        })}
      </div>

      {status.kind === 'running' ? (
        <div className="mb-3 text-xs text-muted-foreground">
          {status.finished} / {status.total} · {status.current}
        </div>
      ) : null}
      {status.kind === 'error' ? (
        <div className="mb-3 text-sm text-red-600">{t('onboardingGuides.importFailed', { message: status.message })}</div>
      ) : null}
      {status.kind === 'partial' ? (
        <div className="mb-3 text-sm text-amber-700">
          {t('onboardingGuides.importPartial', {
            done: status.finishedSlugs.length,
            total: status.finishedSlugs.length + status.failedSlugs.length,
            failed: status.failedSlugs.join(', '),
          })}
        </div>
      ) : null}

      <div className="mb-3 flex items-center justify-between gap-3">
        <span className="text-[13px] font-semibold uppercase text-muted-foreground">
          {t('onboardingGuides.guides')}
        </span>
        <Button variant="primary"
          onClick={() => void importAll()}
          disabled={noWorkspace || busy}
          size="sm"
        >
          {busy
            ? <><Loader2 className="mr-2 h-4 w-4 animate-spin" /> {t('onboardingGuides.importing')}</>
            : <><Sparkles className="mr-2 h-4 w-4" /> {t('onboardingGuides.importAll')}</>}
        </Button>
      </div>

      <div className="grid gap-3">
        {state.manifest.guides.map((guide) => {
          const installed = onboardingGuideFolderExists(state.items, guide.displayName)
          const disabled = noWorkspace || busy
          return (
            <Card key={guide.slug}>
              <CardContent className="flex items-start justify-between gap-3 p-5">
                <div className="space-y-1 min-w-0">
                  <div className="flex items-center gap-2">
                    <span className="font-medium">{guide.displayName}</span>
                    {installed ? (
                      <span className="inline-flex items-center gap-1 rounded-full bg-emerald-100 px-2 py-0.5 text-xs text-emerald-700">
                        <FolderCheck className="h-3 w-3" /> {t('onboardingGuides.imported')}
                      </span>
                    ) : (
                      <span className="rounded-full bg-muted px-2 py-0.5 text-xs text-muted-foreground">
                        {t('onboardingGuides.notImported')}
                      </span>
                    )}
                  </div>
                  <p className="text-xs text-muted-foreground line-clamp-2">{guide.summary}</p>
                </div>
                <Button
                  onClick={() => void importSingle(guide.slug)}
                  disabled={disabled || installed}
                  size="sm"
                  variant={installed ? 'secondary' : 'primary'}
                >
                  {installed
                    ? t('onboardingGuides.imported')
                    : <><Download className="mr-2 h-4 w-4" /> {t('onboardingGuides.import')}</>}
                </Button>
              </CardContent>
            </Card>
          )
        })}
      </div>
    </div>
  )
}

function PackImportNotice({ status, manifest }: { status: OnboardingPackImportStatus; manifest: OnboardingManifest }) {
  const { t } = useTranslation('settings')
  if (status.kind !== 'done' && status.kind !== 'error') return null
  const pack = manifest.packs.find((each) => each.id === status.packId)
  if (!pack) return null
  if (status.kind === 'error') {
    return <div className="mb-3 text-sm text-red-600">{t('onboardingGuides.importFailed', { message: status.message })}</div>
  }
  const folder = onboardingPackFolder(manifest, pack)
  const message = status.added === 0
    ? t('onboardingGuides.packComplete', { name: pack.name, folder })
    : [
      t('onboardingGuides.packAdded', { count: status.added, folder }),
      status.kept > 0 ? t('onboardingGuides.packKept', { count: status.kept }) : '',
    ].filter(Boolean).join(' ')
  return <div className="mb-3 text-sm text-muted-foreground" role="status">{message}</div>
}
