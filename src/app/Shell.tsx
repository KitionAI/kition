import { lazy, Suspense, useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { MenuIcon as Menu, XIcon as X } from '@kition/tessera/icons/react'
import { cn } from '@/lib/cn'
import { ConfirmProvider, toast, Toaster, useMediaQuery } from '@kition/tessera/ui'
import { ConsoleCreditsExhaustedBanner } from '@/app/ConsoleCreditsExhaustedBanner'
import { leaveSettings, setSettingsOpener, type SettingsTarget } from '@/features/settings/openSettings'
import { appLocationPathname, leaveAppView, readAppLocation, type AppLocation } from '@/app/appLocation'
import { useShortcut } from '@/lib/useShortcut'
import { useAppShortcut } from '@/features/settings/public'
import { fixedAppShortcuts } from '@/services/appShortcuts'
import { WorkspaceScreen } from '@/features/workspace/components/WorkspaceScreen'
import { WorkspaceLauncherScreen } from '@/features/workspace/components/WorkspaceLauncherScreen'
import { WorkspaceOpenModeDialog } from '@/features/workspace/components/WorkspaceOpenModeDialog'
import { useWorkspaceVaults } from '@/features/workspace/hooks/useWorkspaceVaults'
import { getWorkspaceDisplayName } from '@/features/workspace/lib/workspacePersistence'
import { isWebPreviewMode } from '@/lib/runtimeMode'
import { handleDesktopChromeDoubleClick } from '@/lib/windowChrome'
import { reloadWindow, toggleWindowFullscreen } from '@/lib/windowActions'
import { mayLeaveDesktop } from '@/services/desktopLeave'
import {
  getDesktopBackendStatus,
  getDesktopInfo,
  openWorkspaceWindow,
} from '@/services/desktop'
import { registerDesktopMenuHandler } from '@/services/desktopClient/runtime'
import { restorePortalAccountSession } from '@/services/portalAccount'
import { embeddedKitFor } from '@/features/workspace/components/kits/kitEditors'
import { DocumentHistoryHost } from '@/features/history/public'
import { maybeSeedOnboardingPack } from '@/features/onboarding/maybeSeedOnboardingPack'
import { isWorkspaceSeeded } from '@/features/onboarding/seedMarker'
import { FirstRunActivationPanel } from '@/features/onboarding/components/FirstRunActivationPanel'
import {
  completeWorkspaceOnboarding,
  markWorkspaceOnboardingPending,
  readWorkspaceOnboardingState,
  shouldShowWorkspaceOnboarding,
  skipWorkspaceOnboarding,
  type OnboardingProviderChoice,
} from '@/features/onboarding/onboardingState'
import { ONBOARDING_WELCOME_PATH } from '@/features/onboarding/onboardingManifest'
import { firstRunFolders } from '@/features/onboarding/onboardingPacks'
import { ExtensionDialogs, startInstalledExtensions } from '@/features/extensions/public'
import { CommunityLinks } from '@/features/community/public'
import { FeedbackDialogHost } from '@/features/support/components/FeedbackDialog'
import { runHelpAction } from '@/features/support/helpActions'
import { useProactiveBusy } from '@/features/proactive/public'
import { onChecklistGo, useChecklistHelpMenu } from '@/features/checklist/public'
import { StarPrompt } from '@/features/starPrompt/public'
import { Tips, WhatsNew } from '@/features/tips/public'
import { recordDesktopActivity, recordFeatureUsed, setChecklistHidden, watchDesktopState } from '@/services/desktopState'

const CommandPalette = lazy(() =>
  import('@/app/CommandPalette').then((module) => ({ default: module.CommandPalette })),
)
const DesktopSettingsPage = lazy(() =>
  import('@/features/settings/DesktopSettingsPage').then((module) => ({ default: module.DesktopSettingsPage })),
)
/** Where toasts start: below the workspace's tab strip (36px) with a gap. */
const TOAST_TOP_OFFSET = 48

export function AppShell() {
  const { t } = useTranslation('common')
  const { t: tLauncher } = useTranslation('workspaceLauncher')
  const [settingsOpen, setSettingsOpen] = useState(false)
  // Where Settings shows, and a count of the requests, so asking again while open goes there again.
  const [settingsTarget, setSettingsTarget] = useState<SettingsTarget & { request: number }>({ page: 'general', request: 0 })
  const [commandOpen, setCommandOpen] = useState(false)
  const [desktopPlatform, setDesktopPlatform] = useState<string | null>(null)
  const [appVersion, setAppVersion] = useState<string | undefined>(undefined)
  const [runtimeLabel, setRuntimeLabel] = useState<'local-runtime' | 'dev-runtime' | ''>('')
  const [hostOs, setHostOs] = useState<'mac' | 'windows' | 'linux' | 'ios' | 'android' | null>(null)
  const [topbarActionsPortal, setTopbarActionsPortal] = useState<HTMLElement | null>(null)
  const [topbarLeadingPortal, setTopbarLeadingPortal] = useState<HTMLElement | null>(null)
  const [launcherVariant, setLauncherVariant] = useState<'fullscreen' | 'dialog' | null>(null)
  const [pendingWorkspaceOpen, setPendingWorkspaceOpen] = useState<{ path: string; name: string } | null>(null)
  const [workspaceOpenError, setWorkspaceOpenError] = useState('')
  const [onboardingOpen, setOnboardingOpen] = useState(false)
  // The first-run setup of a workspace not set up before (Getting Started, then the activation
  // dialog), by workspace path: running, then settled.
  const [firstRuns, setFirstRuns] = useState<Readonly<Record<string, 'running' | 'settled'>>>({})

  const isNarrowShell = useMediaQuery('(max-width: 1023px)')
  const isTinyShell = useMediaQuery('(max-width: 479px)')
  const [sidebarDrawerOpen, setSidebarDrawerOpen] = useState(false)

  // Installed, enabled extensions may activate when a kit document opens: start their host.
  useEffect(() => {
    void startInstalledExtensions()
  }, [])

  // A launch is activity: it sets the first launch and counts the day (kept on this computer only).
  // The usage state is read again when this window comes back, as another window may have changed it.
  useEffect(() => {
    void recordDesktopActivity()
    return watchDesktopState()
  }, [])

  // The command palette opened: the tip that shows its shortcut is skipped from now on.
  useEffect(() => {
    if (commandOpen) void recordFeatureUsed('commandPalette')
  }, [commandOpen])

  useEffect(() => {
    if (!isNarrowShell && sidebarDrawerOpen) {
      setSidebarDrawerOpen(false)
    }
  }, [isNarrowShell, sidebarDrawerOpen])

  useEffect(() => {
    if (!sidebarDrawerOpen) return
    function onKeyDown(e: KeyboardEvent) {
      if (e.key === 'Escape') setSidebarDrawerOpen(false)
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [sidebarDrawerOpen])
  const [launcherBusy, setLauncherBusy] = useState(false)
  // No proactive surface (tips, the star prompt) over Settings, the launcher, or a first run.
  useProactiveBusy('settings', settingsOpen)
  useProactiveBusy('onboarding', onboardingOpen || launcherVariant !== null || Object.values(firstRuns).includes('running'))

  useEffect(() => {
    if (isWebPreviewMode()) {
      return
    }
    void restorePortalAccountSession().catch(() => {})
  }, [])

  const vaultRegistry = useWorkspaceVaults()
  const {
    vaults,
    activeVaultPath,
    loaded: vaultsLoaded,
    error: vaultsError,
    refresh: refreshVaults,
    addVault,
    addSampleVault,
    removeVault,
    renameVault,
    setActiveVault,
    chooseParentDirectory,
  } = vaultRegistry

  useEffect(() => {
    if (!vaultsLoaded) {
      return
    }
    if (!activeVaultPath && launcherVariant === null) {
      setLauncherVariant('fullscreen')
    }
    if (activeVaultPath && launcherVariant === 'fullscreen') {
      setLauncherVariant(null)
    }
  }, [vaultsLoaded, activeVaultPath, launcherVariant])

  useEffect(() => {
    if (launcherVariant) {
      void refreshVaults()
    }
  }, [launcherVariant, refreshVaults])

  const openVaultLauncherDialog = useCallback(() => {
    setLauncherVariant((current) => (current === 'fullscreen' ? current : 'dialog'))
  }, [])

  const closeVaultLauncherDialog = useCallback(() => {
    setPendingWorkspaceOpen(null)
    setWorkspaceOpenError('')
    setLauncherVariant((current) => (current === 'dialog' ? null : current))
  }, [])

  const notifyWorkspaceReload = useCallback((preferredPath?: string, onlyWhenEmpty = false, expandFolders: string[] = []) => {
    if (typeof window !== 'undefined') {
      window.dispatchEvent(
        new CustomEvent('kition:workspace-reload', { detail: { preferredPath, onlyWhenEmpty, expandFolders } }),
      )
    }
  }, [])

  // The internal error goes to the log, not the toast: the person gets plain words and a Retry
  // that runs the first-run setup of that workspace again.
  const retryFirstRunRef = useRef<(path: string) => void>(() => undefined)
  const reportFirstRunError = useCallback((err: unknown, path: string) => {
    console.error('[first-run] setting up Getting Started failed', err)
    toast.error(tLauncher('firstRun.seedError'), {
      action: { label: tLauncher('firstRun.seedRetry'), onClick: () => retryFirstRunRef.current(path) },
    })
  }, [tLauncher])

  const seedFirstRun = useCallback(async (path: string): Promise<string> => {
    try {
      return await maybeSeedOnboardingPack(path)
    } catch (err) {
      reportFirstRunError(err, path)
      return ''
    }
  }, [reportFirstRunError])

  const runFirstRun = useCallback(async (path: string) => {
    const welcomePath = await seedFirstRun(path)
    if (welcomePath) {
      markWorkspaceOnboardingPending(path)
      // The file tree shows folders closed: open the ones the setup just wrote, so the sample
      // files are in sight next to the welcome note.
      const folders = await firstRunFolders().catch(() => [])
      notifyWorkspaceReload(welcomePath, true, folders)
      setOnboardingOpen(true)
    }
  }, [seedFirstRun, notifyWorkspaceReload])

  useEffect(() => {
    retryFirstRunRef.current = (path) => void runFirstRun(path)
  }, [runFirstRun])

  const seedAttemptedRef = useRef<Set<string>>(new Set())
  useEffect(() => {
    if (!vaultsLoaded || !activeVaultPath) return
    if (seedAttemptedRef.current.has(activeVaultPath)) return
    seedAttemptedRef.current.add(activeVaultPath)
    const path = activeVaultPath
    if (isWorkspaceSeeded(path)) {
      void runFirstRun(path)
      return
    }
    setFirstRuns((runs) => ({ ...runs, [path]: 'running' }))
    void runFirstRun(path).finally(() => setFirstRuns((runs) => ({ ...runs, [path]: 'settled' })))
  }, [vaultsLoaded, activeVaultPath, runFirstRun])

  // Until a new workspace's first-run setup settles, the workspace shows loading instead of its
  // tree and its empty home: the setup ends by reloading the tree and opening the activation
  // dialog, which would otherwise close a create menu (or cover a dialog) the person had just
  // opened. A workspace set up before (its seed marker) is never held.
  const firstRun = activeVaultPath ? firstRuns[activeVaultPath] : undefined
  const workspacePreparing = !vaultsLoaded || (Boolean(activeVaultPath) && firstRun !== 'settled' && (firstRun === 'running' || !isWorkspaceSeeded(activeVaultPath)))

  useEffect(() => {
    if (!vaultsLoaded || !activeVaultPath) {
      setOnboardingOpen(false)
      return
    }
    setOnboardingOpen(shouldShowWorkspaceOnboarding(activeVaultPath))
  }, [activeVaultPath, vaultsLoaded])

  const openWorkspaceInCurrentWindow = useCallback(async (path: string) => {
    // Another workspace in this window closes the open tabs: their unsaved edits are asked about
    // first, as a reload does (the launcher, the palette's New workspace and its shortcut lead here).
    if (path !== activeVaultPath && !(await mayLeaveDesktop('reload'))) return
    setLauncherBusy(true)
    setWorkspaceOpenError('')
    try {
      await setActiveVault(path)
      notifyWorkspaceReload()
      setPendingWorkspaceOpen(null)
      setLauncherVariant(null)
    } finally {
      setLauncherBusy(false)
    }
  }, [activeVaultPath, setActiveVault, notifyWorkspaceReload])

  const requestWorkspaceOpen = useCallback(async (path: string) => {
    if (launcherVariant === 'dialog' && activeVaultPath && desktopPlatform) {
      const vault = vaults.find((candidate) => candidate.path === path)
      setWorkspaceOpenError('')
      setPendingWorkspaceOpen({
        path,
        name: vault?.name || getWorkspaceDisplayName(path),
      })
      return
    }
    await openWorkspaceInCurrentWindow(path)
  }, [activeVaultPath, desktopPlatform, launcherVariant, openWorkspaceInCurrentWindow, vaults])

  const handleSelectVault = useCallback(
    async (path: string) => requestWorkspaceOpen(path),
    [requestWorkspaceOpen],
  )

  // Adds a workspace to the list (an existing folder, a new one, or the samples), then opens it.
  const addAndOpenVault = useCallback(async (add: () => Promise<{ path: string } | null>) => {
    let workspacePath = ''
    setLauncherBusy(true)
    try {
      workspacePath = (await add())?.path || ''
    } finally {
      setLauncherBusy(false)
    }
    if (workspacePath) {
      await requestWorkspaceOpen(workspacePath)
    }
  }, [requestWorkspaceOpen])

  const handleOpenLocalVault = useCallback(() => addAndOpenVault(async () => {
    const folder = await chooseParentDirectory(tLauncher('actions.open.dialogTitle'))
    return folder ? addVault({ path: folder }) : null
  }), [addAndOpenVault, addVault, chooseParentDirectory, tLauncher])

  const handleCreateVault = useCallback(
    (parentPath: string, name: string) => addAndOpenVault(() => addVault({ parent_path: parentPath, name })),
    [addAndOpenVault, addVault],
  )

  const handleOpenSampleVault = useCallback(() => addAndOpenVault(addSampleVault), [addAndOpenVault, addSampleVault])

  const chooseVaultLocation = useCallback(
    () => chooseParentDirectory(tLauncher('create.locationDialogTitle')),
    [chooseParentDirectory, tLauncher],
  )

  const handleOpenWorkspaceInNewWindow = useCallback(async () => {
    if (!pendingWorkspaceOpen) {
      return
    }
    setLauncherBusy(true)
    setWorkspaceOpenError('')
    try {
      await openWorkspaceWindow(pendingWorkspaceOpen.path)
      setPendingWorkspaceOpen(null)
      setLauncherVariant(null)
    } catch (requestError) {
      setWorkspaceOpenError(
        requestError instanceof Error ? requestError.message : tLauncher('errors.newWindow'),
      )
    } finally {
      setLauncherBusy(false)
    }
  }, [pendingWorkspaceOpen, tLauncher])

  const handleOpenWorkspaceInCurrentWindow = useCallback(async () => {
    if (!pendingWorkspaceOpen) {
      return
    }
    try {
      await openWorkspaceInCurrentWindow(pendingWorkspaceOpen.path)
    } catch (requestError) {
      setWorkspaceOpenError(
        requestError instanceof Error ? requestError.message : tLauncher('errors.switch'),
      )
    }
  }, [openWorkspaceInCurrentWindow, pendingWorkspaceOpen, tLauncher])

  const handleRenameVault = useCallback(
    async (path: string, name: string) => {
      await renameVault(path, name)
    },
    [renameVault],
  )

  const handleRemoveVault = useCallback(
    async (path: string) => {
      await removeVault(path)
    },
    [removeVault],
  )

  const topbarActionsPortalRef = useCallback((node: HTMLDivElement | null) => {
    setTopbarActionsPortal(node)
  }, [])
  const topbarLeadingPortalRef = useCallback((node: HTMLDivElement | null) => {
    setTopbarLeadingPortal(node)
  }, [])

  // Back (or Esc) returns the keyboard to what opened Settings; the window behind is inert until then.
  const settingsOpener = useRef<HTMLElement | null>(null)
  const openSettings = useCallback((target: SettingsTarget) => {
    if (!document.querySelector('.settings-page') && document.activeElement instanceof HTMLElement) {
      settingsOpener.current = document.activeElement
    }
    setSettingsTarget((current) => ({ ...target, request: current.request + 1 }))
    setSettingsOpen(true)
  }, [])

  // Every other place opens Settings through `openSettings` (`@/features/settings/public`).
  useEffect(() => setSettingsOpener(openSettings), [openSettings])

  useEffect(() => {
    if (settingsOpen) return
    const opener = settingsOpener.current
    settingsOpener.current = null
    if (opener?.isConnected) opener.focus()
  }, [settingsOpen])

  useEffect(() => {
    function openOnboarding() {
      if (!activeVaultPath) return
      setSettingsOpen(false)
      setOnboardingOpen(true)
    }
    window.addEventListener('kition:onboarding:open', openOnboarding)
    return () => window.removeEventListener('kition:onboarding:open', openOnboarding)
  }, [activeVaultPath])

  const completeOnboarding = useCallback((choice: OnboardingProviderChoice) => {
    if (activeVaultPath) {
      completeWorkspaceOnboarding(activeVaultPath, choice)
    }
    setOnboardingOpen(false)
  }, [activeVaultPath])

  const startCloudOnboarding = useCallback(() => {
    completeOnboarding('cloud')
    notifyWorkspaceReload(ONBOARDING_WELCOME_PATH)
    window.setTimeout(() => {
      window.dispatchEvent(new CustomEvent('kition:onboarding:start-agent', {
        detail: {
          documentPath: ONBOARDING_WELCOME_PATH,
          prompt: tLauncher('firstRun.agentPrompt'),
        },
      }))
    }, 0)
  }, [completeOnboarding, notifyWorkspaceReload, tLauncher])

  const configureModelsOnboarding = useCallback(() => {
    completeOnboarding('byo')
    openSettings({ page: 'models', row: 'providers.apiKey' })
  }, [completeOnboarding, openSettings])

  const startLocalOnboarding = useCallback(() => {
    completeOnboarding('local')
    notifyWorkspaceReload(ONBOARDING_WELCOME_PATH)
  }, [completeOnboarding, notifyWorkspaceReload])

  const skipOnboarding = useCallback(() => {
    if (activeVaultPath && readWorkspaceOnboardingState(activeVaultPath)?.status === 'pending') {
      skipWorkspaceOnboarding(activeVaultPath)
    }
    setOnboardingOpen(false)
  }, [activeVaultPath])

  const closeSettings = useCallback(() => {
    setSettingsOpen(false)
    leaveAppView('settings')
  }, [])

  // The sidebar's profile button opens Settings › Account & credits, the one account surface.
  const openProfile = useCallback(() => openSettings({ page: 'account' }), [openSettings])

  // The URL is the source of truth for the full-screen views. Applying a
  // parsed location keeps the four view states consistent with each other.
  const applyAppLocation = useCallback((location: AppLocation) => {
    if (location.view === 'settings') {
      openSettings({ page: location.section, row: location.row, intent: location.intent })
    } else {
      setSettingsOpen(false)
    }
  }, [openSettings])

  useEffect(() => {
    function syncAppLocation() {
      const location = readAppLocation()
      const pathname = appLocationPathname(location)
      if (pathname !== window.location.pathname) {
        window.history.replaceState(window.history.state, '', pathname)
      }
      applyAppLocation(location)
    }

    syncAppLocation()
    window.addEventListener('popstate', syncAppLocation)
    return () => window.removeEventListener('popstate', syncAppLocation)
  }, [applyAppLocation])

  // Help › Reopen Onboarding: back to the launcher's sample entry, and the checklist on the
  // workspace's home again; what the person did stays checked off. Settings, when open, is left as
  // Back leaves it (asking first when a typed secret is not saved).
  const reopenOnboarding = useCallback(() => {
    leaveSettings(() => {
      setChecklistHidden(false).catch((error: unknown) => console.warn('[checklist] could not show the checklist again', error))
      closeSettings()
      openVaultLauncherDialog()
    })
  }, [closeSettings, openVaultLauncherDialog])

  // A row of the Help menu, from the menu or the command palette: the Getting Started rows here,
  // the others (shortcuts, feedback, documentation, changelog, updates, community) through
  // `runHelpAction`.
  const runHelpMenuRow = useCallback((action: string) => {
    if (action === 'help.gettingStarted') leaveSettings(() => openSettings({ page: 'help' }))
    else if (action === 'help.reopenOnboarding') reopenOnboarding()
    else runHelpAction(action)
  }, [openSettings, reopenOnboarding])

  // The macOS app menu's Settings… (⌘,), and the Help menu.
  useEffect(() => registerDesktopMenuHandler(({ action }) => {
    if (action === 'settings.open') openSettings({ page: 'general' })
    else if (action) runHelpMenuRow(action)
  }), [openSettings, runHelpMenuRow])
  // The command palette opens Settings over a Settings page as Back leaves it.
  const openSettingsFromPalette = useCallback((target: SettingsTarget) => leaveSettings(() => openSettings(target)), [openSettings])
  const checklist = useChecklistHelpMenu()

  // A checklist item picked in Settings leaves it (Help & feedback asked first, `leaveSettings`);
  // the command palette's item opens the palette (the workspace takes the others,
  // `useChecklistDestinations`).
  useEffect(() => onChecklistGo((item) => {
    leaveSettings(() => {
      closeSettings()
      if (item === 'commandPalette') setCommandOpen(true)
    })
    return item === 'commandPalette'
  }), [closeSettings])

  // Settings › Keyboard shortcuts lists these; New document and Close tab are the workspace's.
  useShortcut(fixedAppShortcuts.openSettings, () => openSettings({ page: 'general' }))
  useAppShortcut('commandPalette', () => setCommandOpen(true))
  // Inside a kit editor Cmd+K is the kit's own; the kit forwards Cmd+. (KitFrame's HOST_SHORTCUTS).
  useShortcut(fixedAppShortcuts.editorCommandPalette, () => setCommandOpen(true))
  useAppShortcut('openWorkspace', openVaultLauncherDialog)
  useAppShortcut('help', () => openSettings({ page: 'help' }))
  useAppShortcut('toggleFullscreen', toggleWindowFullscreen)
  useAppShortcut('reloadWindow', () => void reloadWindow())

  useEffect(() => {
    let mounted = true

    Promise.all([
      getDesktopInfo(),
      getDesktopBackendStatus().catch(() => null),
    ])
      .then(([info, backendStatus]) => {
        if (mounted) {
          setDesktopPlatform(info?.platform || null)
          setAppVersion(info?.app_version || undefined)
          setRuntimeLabel(backendStatus?.runtime_label || '')
        }
      })
      .catch(() => {
        if (mounted) {
          setDesktopPlatform(null)
          setAppVersion(undefined)
          setRuntimeLabel('')
        }
      })

    return () => {
      mounted = false
    }
  }, [])

  useEffect(() => {
    if (typeof navigator === 'undefined') {
      return
    }
    const ua = navigator.userAgent || ''
    const platform = navigator.platform || ''
    const maxTouchPoints = (navigator as { maxTouchPoints?: number }).maxTouchPoints ?? 0
    if (/iPhone|iPad|iPod/.test(ua) || (platform === 'MacIntel' && maxTouchPoints > 1)) {
      setHostOs('ios')
    } else if (/Android/i.test(ua)) {
      setHostOs('android')
    } else if (/Mac|Darwin/i.test(platform) || /Mac OS X/i.test(ua)) {
      setHostOs('mac')
    } else if (/Win/i.test(platform)) {
      setHostOs('windows')
    } else if (/Linux/i.test(platform)) {
      setHostOs('linux')
    } else {
      setHostOs(null)
    }
  }, [])

  const showFullscreenLauncher = launcherVariant === 'fullscreen'
  // Settings and the workspace launcher each cover the window: what is behind them is inert.
  const windowBehindInert = settingsOpen || launcherVariant !== null

  return (
    <ConfirmProvider>
    <div
      className={cn(
        'app-shell',
        'is-document-route',
        isNarrowShell && 'is-narrow',
        isTinyShell && 'is-tiny',
        sidebarDrawerOpen && 'is-sidebar-drawer-open',
      )}
      data-desktop-platform={desktopPlatform || undefined}
      data-host-os={hostOs || undefined}
    >
      <header className="app-topbar" onDoubleClick={handleDesktopChromeDoubleClick} inert={windowBehindInert || undefined}>
        {isNarrowShell ? (
          <button
            type="button"
            data-testid="shell-sidebar-drawer-toggle"
            onClick={() => setSidebarDrawerOpen((open) => !open)}
            aria-label={sidebarDrawerOpen ? t('shell.closeSidebar') : t('shell.openSidebar')}
            aria-expanded={sidebarDrawerOpen}
            className="mr-2 inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md border border-transparent text-muted-foreground hover:bg-muted hover:text-foreground"
          >
            {sidebarDrawerOpen ? <X className="size-4" /> : <Menu className="size-4" />}
          </button>
        ) : null}
        <CommunityLinks placement="topbar" />
        <div className="flex h-full min-w-0 flex-1 items-center">
          <div className="document-top-nav document-top-nav--tabs">
            <div ref={topbarLeadingPortalRef} className="document-topbar-tabs" data-testid="document-topbar-tabs" />
          </div>
        </div>
        {runtimeLabel ? (
          <span
            className="mr-1 shrink-0 rounded border border-border/80 bg-muted/70 px-1.5 py-0.5 font-mono text-[10px] leading-none text-muted-foreground"
            data-testid="runtime-source-label"
          >
            {runtimeLabel}
          </span>
        ) : null}
        <div className="app-topbar-chat">
          <div ref={topbarActionsPortalRef} className="flex h-full min-w-0 flex-1 items-center gap-2" data-testid="document-topbar-actions" />
        </div>
      </header>
      {isNarrowShell && sidebarDrawerOpen ? (
        <div
          data-testid="shell-sidebar-drawer-backdrop"
          onClick={() => setSidebarDrawerOpen(false)}
          className="fixed inset-0 z-30 bg-foreground/20 backdrop-blur-[1px]"
          aria-hidden="true"
        />
      ) : null}

      {isTinyShell ? (
        <div
          data-testid="shell-tiny-viewport-hint"
          className="fixed inset-x-0 bottom-3 z-[55] mx-3 rounded-lg border border-border bg-popover px-3 py-2 text-xs text-popover-foreground shadow-soft"
        >
          {t('viewport.tooNarrow')}
        </div>
      ) : null}

      <main className="app-content app-content--wide" aria-hidden={windowBehindInert || undefined} inert={windowBehindInert || undefined}>
        {showFullscreenLauncher ? null : (
          <WorkspaceScreen
            onOpenSettings={openSettings}
            onOpenProfile={desktopPlatform ? openProfile : undefined}
            topbarActionsPortal={topbarActionsPortal}
            topbarLeadingPortal={topbarLeadingPortal}
            desktopPlatform={Boolean(desktopPlatform)}
            onOpenVaultLauncher={openVaultLauncherDialog}
            preparing={workspacePreparing}
          />
        )}
      </main>
      {launcherVariant ? (
        <WorkspaceLauncherScreen
          variant={launcherVariant}
          vaults={vaults}
          activeVaultPath={activeVaultPath}
          appVersion={appVersion}
          loaded={vaultsLoaded}
          error={vaultsError}
          busy={launcherBusy}
          onSelectVault={handleSelectVault}
          onOpenLocalVault={handleOpenLocalVault}
          onCreateVault={desktopPlatform ? handleCreateVault : undefined}
          onChooseVaultLocation={chooseVaultLocation}
          onOpenSampleVault={desktopPlatform ? handleOpenSampleVault : undefined}
          onRenameVault={handleRenameVault}
          onRemoveVault={handleRemoveVault}
          onClose={launcherVariant === 'dialog' ? closeVaultLauncherDialog : undefined}
        />
      ) : null}
      <WorkspaceOpenModeDialog
        open={Boolean(pendingWorkspaceOpen)}
        workspaceName={pendingWorkspaceOpen?.name || ''}
        workspacePath={pendingWorkspaceOpen?.path || ''}
        busy={launcherBusy}
        errorMessage={workspaceOpenError}
        onOpenChange={(open) => {
          if (!open) {
            setPendingWorkspaceOpen(null)
            setWorkspaceOpenError('')
          }
        }}
        onOpenCurrent={() => {
          void handleOpenWorkspaceInCurrentWindow()
        }}
        onOpenNew={() => {
          void handleOpenWorkspaceInNewWindow()
        }}
      />
      {onboardingOpen && activeVaultPath ? (
        <FirstRunActivationPanel
          key={activeVaultPath}
          workspaceName={vaults.find((vault) => vault.path === activeVaultPath)?.name || activeVaultPath.split(/[\\/]/).filter(Boolean).pop() || 'Kition'}
          onStartCloud={startCloudOnboarding}
          onConfigureModels={configureModelsOnboarding}
          onStartLocal={startLocalOnboarding}
          onSkip={skipOnboarding}
        />
      ) : null}
      {settingsOpen ? (
        <Suspense fallback={null}>
          <DesktopSettingsPage
            initialSection={settingsTarget.page}
            initialRow={settingsTarget.row}
            intent={settingsTarget.intent}
            request={settingsTarget.request}
            onClose={closeSettings}
          />
        </Suspense>
      ) : null}
      {commandOpen ? (
        <Suspense fallback={null}>
          <CommandPalette
            onClose={() => setCommandOpen(false)}
            onOpenSettings={openSettingsFromPalette}
            onHelpAction={runHelpMenuRow}
            checklist={checklist}
            onNewWorkspace={openVaultLauncherDialog}
          />
        </Suspense>
      ) : null}
      <DocumentHistoryHost kitFor={embeddedKitFor} />
      <ExtensionDialogs />
      <FeedbackDialogHost />
      <ConsoleCreditsExhaustedBanner />
      <StarPrompt appVersion={__APP_VERSION__} />
      <Tips />
      <WhatsNew appVersion={__APP_VERSION__} />
      {/* Below the tab strip: a toast must never cover the tab chrome (docs/design.md). */}
      <Toaster offset={TOAST_TOP_OFFSET} />
    </div>
    </ConfirmProvider>
  )
}
