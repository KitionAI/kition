import { useEffect, useId, useRef, useState, type ComponentType, type ReactNode } from 'react'
import {
  EllipsisIcon as MoreHorizontal,
  FolderOpenIcon as FolderOpen,
  FolderPlusIcon as FolderPlus,
  GlobeIcon as Globe,
  SparklesIcon as Sparkles,
  XIcon as X,
} from '@kition/tessera/icons/react'
import { useTranslation } from 'react-i18next'
import { KitionLogoMark } from '@/components/KitionLogoMark'
import { cn } from '@/lib/cn'
import { Button, Select, TextInput, useConfirm, useDismissableLayer } from '@kition/tessera/ui'
import { SkeletonRows } from '@/components/states'
import { getLocaleEndonym, setCurrentLocale, SUPPORTED_LOCALES } from '@/i18n'
import { resolveLocale } from '@/i18n/types'
import type { VaultEntry } from '@/services/desktop'
import { saveDesktopLanguage } from '@/services/desktopSettings'
import { WorkspaceCreateDialog } from './WorkspaceCreateDialog'

type WorkspaceLauncherScreenProps = {
  variant?: 'fullscreen' | 'dialog'
  vaults: VaultEntry[]
  activeVaultPath: string
  appVersion?: string
  loaded: boolean
  error?: string
  busy?: boolean
  onSelectVault: (path: string) => Promise<void> | void
  onOpenLocalVault: () => Promise<void> | void
  /** New workspace…: creates `location/name` and opens it. Absent where folders cannot be made (the web preview). */
  onCreateVault?: (location: string, name: string) => Promise<void>
  onChooseVaultLocation?: () => Promise<string>
  /** Try the sample workspace: adds `Kition Samples` in the home folder and opens it. */
  onOpenSampleVault?: () => Promise<void>
  onRenameVault: (path: string, name: string) => Promise<void> | void
  onRemoveVault: (path: string) => Promise<void> | void
  onClose?: () => void
}

function getVaultDirname(vaultPath: string) {
  const segments = String(vaultPath || '').split(/[\\/]+/).filter(Boolean)
  return segments[segments.length - 1] || vaultPath
}

/**
 * The workspace launcher: the first screen with no workspace open, and the workspace switcher.
 * Three ways in (open a folder, make a new workspace, try the samples), the recent workspaces when
 * there are any, and the app language, which applies at once.
 */
export function WorkspaceLauncherScreen({
  variant = 'fullscreen',
  vaults,
  activeVaultPath,
  appVersion,
  loaded,
  error,
  busy,
  onSelectVault,
  onOpenLocalVault,
  onCreateVault,
  onChooseVaultLocation,
  onOpenSampleVault,
  onRenameVault,
  onRemoveVault,
  onClose,
}: WorkspaceLauncherScreenProps) {
  const { t } = useTranslation('workspaceLauncher')
  const { t: tCommon } = useTranslation('common')
  const confirm = useConfirm()
  const [openMenuPath, setOpenMenuPath] = useState<string | null>(null)
  const [renameTarget, setRenameTarget] = useState<VaultEntry | null>(null)
  const [renameDraft, setRenameDraft] = useState('')
  const [createOpen, setCreateOpen] = useState(false)
  const [actionError, setActionError] = useState('')
  const [working, setWorking] = useState(false)

  const closeMenu = () => setOpenMenuPath(null)
  const menuRef = useRef<HTMLDivElement | null>(null)
  useDismissableLayer(menuRef, Boolean(openMenuPath), closeMenu)

  const renameRef = useRef<HTMLDivElement | null>(null)
  useDismissableLayer(renameRef, Boolean(renameTarget), () => setRenameTarget(null))

  useEffect(() => {
    if (renameTarget) {
      setRenameDraft(renameTarget.name || getVaultDirname(renameTarget.path))
    }
  }, [renameTarget])

  const runAction = async (factory: () => Promise<void> | void) => {
    setWorking(true)
    setActionError('')
    try {
      await factory()
    } catch (requestError: unknown) {
      setActionError(requestError instanceof Error && requestError.message ? requestError.message : t('errors.failed'))
    } finally {
      setWorking(false)
    }
  }

  const handleRenameSubmit = () =>
    runAction(async () => {
      if (!renameTarget) {
        return
      }
      const next = renameDraft.trim()
      if (!next) {
        throw new Error(t('errors.missingName'))
      }
      await onRenameVault(renameTarget.path, next)
      setRenameTarget(null)
    })

  const handleRemove = (vaultPath: string) =>
    runAction(async () => {
      if (!(await confirm({ message: t('vault.removeConfirm'), variant: 'danger' }))) {
        return
      }
      await onRemoveVault(vaultPath)
      closeMenu()
    })

  const wrapperClass = variant === 'fullscreen'
    ? 'fixed inset-0 z-40 flex bg-background'
    : 'fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-6'

  const cardClass = variant === 'fullscreen'
    ? 'relative flex h-full w-full overflow-hidden'
    : 'relative flex h-[min(720px,90vh)] w-[min(960px,92vw)] overflow-hidden rounded-xl border border-border bg-background shadow-soft'

  const isBusy = Boolean(busy || working)
  const showRecent = loaded ? vaults.length > 0 : variant === 'dialog'

  return (
    <div className={wrapperClass} data-testid="workspace-launcher">
      <div className={cardClass}>
        {showRecent ? (
          <aside
            className="flex w-[240px] shrink-0 flex-col border-r border-border bg-sidebar p-4 text-sidebar-foreground lg:w-[300px]"
            aria-labelledby="workspace-launcher-recent"
            data-testid="workspace-launcher-recent"
          >
            <h2 id="workspace-launcher-recent" className="pb-3 text-sm font-medium text-foreground">{t('recent.title')}</h2>
            <div className="-mx-1 flex-1 overflow-y-auto">
              {!loaded ? (
                <SkeletonRows className="px-2 py-3" label={tCommon('actions.loading')} />
              ) : (
                <ul className="flex flex-col gap-1">
                  {vaults.map((vault) => {
                    const isActive = vault.path === activeVaultPath
                    return (
                      <li key={vault.path} className="group relative">
                        <button
                          type="button"
                          onClick={() => runAction(() => onSelectVault(vault.path))}
                          disabled={isBusy}
                          className={cn(
                            'flex w-full items-start gap-2 rounded-lg py-2 pl-2 pr-9 text-left text-sm transition hover:bg-sidebar-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
                            isActive ? 'bg-sidebar-accent text-foreground' : 'text-sidebar-foreground',
                          )}
                        >
                          <span className="min-w-0 flex-1">
                            <span className="block truncate font-medium">{vault.name || getVaultDirname(vault.path)}</span>
                            <span className="block truncate text-xs text-muted-foreground">{vault.path}</span>
                          </span>
                        </button>
                        <button
                          type="button"
                          onClick={(event) => {
                            event.stopPropagation()
                            setOpenMenuPath(openMenuPath === vault.path ? null : vault.path)
                          }}
                          className="absolute right-1 top-1.5 inline-flex rounded-lg p-1 text-muted-foreground opacity-0 hover:bg-accent hover:text-foreground focus-visible:opacity-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring group-hover:opacity-100 max-lg:opacity-100"
                          aria-label={t('vault.more')}
                          aria-haspopup="menu"
                          aria-expanded={openMenuPath === vault.path}
                        >
                          <MoreHorizontal className="size-4" />
                        </button>
                        {openMenuPath === vault.path ? (
                          <div
                            ref={menuRef}
                            role="menu"
                            className="absolute right-1 top-9 z-10 min-w-[160px] rounded-xl border border-border bg-popover py-1 text-popover-foreground shadow-floating"
                          >
                            <button
                              type="button"
                              role="menuitem"
                              className="block w-full px-3 py-1.5 text-left text-sm hover:bg-accent focus-visible:bg-accent focus-visible:outline-none"
                              onClick={() => {
                                setOpenMenuPath(null)
                                setRenameTarget(vault)
                              }}
                            >
                              {t('vault.menu.rename')}
                            </button>
                            <button
                              type="button"
                              role="menuitem"
                              className="block w-full px-3 py-1.5 text-left text-sm hover:bg-accent focus-visible:bg-accent focus-visible:outline-none"
                              onClick={() => handleRemove(vault.path)}
                            >
                              {t('vault.menu.remove')}
                            </button>
                          </div>
                        ) : null}
                      </li>
                    )
                  })}
                </ul>
              )}
            </div>
          </aside>
        ) : null}

        <section className="flex min-w-0 flex-1 flex-col bg-background text-foreground">
          <div className="flex items-center justify-end gap-2 px-4 pt-4">
            <LauncherLanguagePicker />
            {variant === 'dialog' && onClose ? (
              <Button variant="ghost" size="md" iconOnly onClick={onClose} aria-label={tCommon('actions.close')}>
                <X className="size-4" />
              </Button>
            ) : null}
          </div>

          <div className="flex flex-1 flex-col items-center justify-center overflow-y-auto px-6 py-6 lg:px-12">
            <div className="flex flex-col items-center pb-8 text-center">
              <KitionLogoMark className="size-16" />
              <h1 className="mt-4 text-2xl font-semibold text-foreground">Kition</h1>
              {appVersion ? (
                <p className="mt-1 text-xs text-muted-foreground">{t('subtitle', { version: appVersion })}</p>
              ) : null}
            </div>

            <div
              className="flex w-full max-w-[480px] flex-col gap-1 rounded-xl border border-border bg-card p-1.5 text-card-foreground shadow-soft"
              role="group"
              aria-label={t('actions.label')}
            >
              <LauncherAction
                icon={FolderOpen}
                title={t('actions.open.title')}
                description={t('actions.open.description')}
                disabled={isBusy}
                onClick={() => runAction(onOpenLocalVault)}
                testId="workspace-launcher-open"
              />
              {onCreateVault && onChooseVaultLocation ? (
                <LauncherAction
                  icon={FolderPlus}
                  title={t('actions.new.title')}
                  description={t('actions.new.description')}
                  disabled={isBusy}
                  onClick={() => {
                    setActionError('')
                    setCreateOpen(true)
                  }}
                  testId="workspace-launcher-new"
                />
              ) : null}
              {onOpenSampleVault ? (
                <LauncherAction
                  icon={Sparkles}
                  tone="accent"
                  title={t('actions.sample.title')}
                  description={t('actions.sample.description')}
                  disabled={isBusy}
                  onClick={() => runAction(onOpenSampleVault)}
                  testId="workspace-launcher-sample"
                />
              ) : null}
            </div>

            {actionError || error ? (
              <p className="mt-4 max-w-[480px] text-center text-xs text-destructive" role="alert">{actionError || error}</p>
            ) : null}
          </div>

          <p className="px-6 pb-6 text-center text-xs text-muted-foreground" data-testid="workspace-launcher-note">
            {t('note')}
          </p>
        </section>

        {onCreateVault && onChooseVaultLocation ? (
          <WorkspaceCreateDialog
            open={createOpen}
            onOpenChange={setCreateOpen}
            onChooseLocation={onChooseVaultLocation}
            onCreate={onCreateVault}
          />
        ) : null}

        {renameTarget ? (
          <div className="absolute inset-0 z-20 flex items-center justify-center bg-black/60 p-6" role="dialog">
            <div
              ref={renameRef}
              className="w-full max-w-[400px] rounded-xl border border-border bg-card p-5 text-card-foreground shadow-floating"
            >
              <h2 className="text-base font-medium text-foreground">{t('vault.renameTitle')}</h2>
              <p className="mt-1 truncate text-xs text-muted-foreground">{renameTarget.path}</p>
              <TextInput size="lg"
                autoFocus
                className="mt-3"
                placeholder={t('vault.renamePlaceholder')}
                value={renameDraft}
                onChange={(event) => setRenameDraft(event.target.value)}
              />
              {actionError ? (
                <p className="mt-3 text-xs text-destructive">{actionError}</p>
              ) : null}
              <div className="mt-5 flex justify-end gap-2">
                <Button size="md" variant="ghost" type="button" onClick={() => setRenameTarget(null)} disabled={isBusy}>
                  {t('actions.create.cancel')}
                </Button>
                <Button size="md" variant="primary"
                  type="button"
                  onClick={handleRenameSubmit}
                  disabled={isBusy}
                >
                  {t('vault.menu.rename')}
                </Button>
              </div>
            </div>
          </div>
        ) : null}
      </div>
    </div>
  )
}

/**
 * The app language, at the top right: it starts at the system's language (or the one chosen
 * before), applies at once, and is saved as Settings › General › Language.
 */
function LauncherLanguagePicker() {
  const { t, i18n } = useTranslation('workspaceLauncher')
  const current = resolveLocale(i18n.language)
  return (
    <Select
      size="sm"
      prefix={<Globe className="size-4" aria-hidden />}
      aria-label={t('language')}
      value={current}
      onChange={(event) => {
        const next = resolveLocale(event.target.value)
        void setCurrentLocale(next)
        void saveDesktopLanguage(next).catch((saveError: unknown) => {
          console.error('[launcher] saving the language failed', saveError)
        })
      }}
      data-testid="workspace-launcher-language"
    >
      {SUPPORTED_LOCALES.map((locale) => (
        <option key={locale} value={locale}>{getLocaleEndonym(locale)}</option>
      ))}
    </Select>
  )
}

function LauncherAction({
  icon: Icon,
  title,
  description,
  disabled,
  onClick,
  tone = 'neutral',
  testId,
}: {
  icon: ComponentType<{ className?: string; 'aria-hidden'?: boolean }>
  title: string
  description: ReactNode
  disabled?: boolean
  onClick: () => void
  tone?: 'neutral' | 'accent'
  testId: string
}) {
  const id = useId()
  return (
    <button
      type="button"
      className="flex w-full items-center gap-3 rounded-lg px-3 py-3 text-left transition hover:bg-secondary focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-default disabled:text-muted-foreground disabled:hover:bg-transparent"
      disabled={disabled}
      onClick={onClick}
      aria-labelledby={`${id}-title`}
      aria-describedby={`${id}-description`}
      data-testid={testId}
    >
      <span
        className={cn(
          'flex size-9 shrink-0 items-center justify-center rounded-lg',
          tone === 'accent' ? 'bg-accent text-accent-foreground' : 'bg-secondary text-secondary-foreground',
        )}
      >
        <Icon className="size-4" aria-hidden />
      </span>
      <span className="min-w-0 flex-1">
        <span id={`${id}-title`} className="block text-sm font-medium text-foreground">{title}</span>
        <span id={`${id}-description`} className="mt-0.5 block text-xs text-muted-foreground">{description}</span>
      </span>
    </button>
  )
}
