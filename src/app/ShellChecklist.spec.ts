import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true
// The shell mounts the star prompt, which reads the build's version.
;(globalThis as { __APP_VERSION__?: string }).__APP_VERSION__ = 'test'

const mocks = vi.hoisted(() => ({
  WorkspaceLauncherScreen: vi.fn((_props: { variant?: string; onOpenSampleVault?: () => Promise<void> }) => undefined),
  addSampleVault: vi.fn(async () => null),
  DesktopSettingsPage: vi.fn((_props: { initialSection: string }) => null),
  CommandPalette: vi.fn(() => null),
}))
/**
 * Settings with a typed API key not saved: leaving waits for the person's Discard (`discard`). Off
 * (`hold` false), Settings lets the person leave at once.
 */
const unsaved = vi.hoisted(() => ({ hold: false, leaves: [] as Array<() => void>, discard() { this.leaves.splice(0).forEach((leave) => leave()) } }))

vi.mock('@/features/onboarding/maybeSeedOnboardingPack', () => ({ maybeSeedOnboardingPack: vi.fn(async () => '') }))
vi.mock('@/services/portalAccount', () => ({ restorePortalAccountSession: vi.fn(async () => null) }))
vi.mock('@/features/history/public', () => ({ DocumentHistoryHost: () => null }))
vi.mock('@/services/desktop', () => ({
  getDesktopInfo: vi.fn(async () => ({ platform: 'darwin', app_version: '1.0.0' })),
  getDesktopBackendStatus: vi.fn(async () => ({ runtime_label: '' })),
  openWorkspaceWindow: vi.fn(),
  showOpenWorkspace: vi.fn(async () => false),
  getApiBaseURL: () => 'http://localhost:3000',
  resolveApiURL: (path: string) => `http://localhost:3000${path}`,
}))
vi.mock('@/features/workspace/hooks/useWorkspaceVaults', () => ({
  useWorkspaceVaults: () => ({
    vaults: [],
    activeVaultPath: '/tmp/kition-vault',
    loaded: true,
    error: '',
    refresh: vi.fn(),
    chooseParentDirectory: vi.fn(),
    addVault: vi.fn(),
    addSampleVault: mocks.addSampleVault,
    removeVault: vi.fn(),
    renameVault: vi.fn(),
    setActiveVault: vi.fn(),
  }),
}))
vi.mock('@/app/CommandPalette', () => ({ CommandPalette: mocks.CommandPalette }))
vi.mock('@/app/ConsoleCreditsExhaustedBanner', () => ({ ConsoleCreditsExhaustedBanner: () => null }))
vi.mock('@/features/settings/DesktopSettingsPage', async () => {
  const { useEffect } = await import('react')
  const { setSettingsLeaveGuard } = await import('@/features/settings/openSettings')
  return {
    DesktopSettingsPage: (props: { initialSection: string }) => {
      mocks.DesktopSettingsPage(props)
      useEffect(() => setSettingsLeaveGuard((leave) => (unsaved.hold ? void unsaved.leaves.push(leave) : leave())), [])
      return null
    },
  }
})
// The workspace with no tab open: its real home (the empty state with the checklist in it).
vi.mock('@/features/workspace/components/WorkspaceScreen', async () => {
  const { createElement } = await import('react')
  const { WorkspaceEditorContent } = await import('@/features/workspace/components/WorkspaceEditorContent')
  return {
    WorkspaceScreen: () => createElement(WorkspaceEditorContent, {
      activeWorkspaceTab: undefined,
      activeWorkspaceTabId: '',
      galleryPanelProps: null,
      kitCreations: [],
      onCreateDocument: () => undefined,
      onOpenAgent: () => undefined,
      workspaceTabs: [],
    }),
  }
})
// The real launcher, whose props each test can read.
vi.mock('@/features/workspace/components/WorkspaceLauncherScreen', async (importOriginal) => {
  const { createElement } = await import('react')
  const { WorkspaceLauncherScreen } = await importOriginal<typeof import('@/features/workspace/components/WorkspaceLauncherScreen')>()
  return {
    WorkspaceLauncherScreen: (props: Parameters<typeof WorkspaceLauncherScreen>[0]) => {
      mocks.WorkspaceLauncherScreen(props)
      return createElement(WorkspaceLauncherScreen, props)
    },
  }
})
vi.mock('@/features/workspace/components/WorkspaceOpenModeDialog', () => ({ WorkspaceOpenModeDialog: () => null }))

const STORAGE_KEY = 'kition.desktop.state.v1'
let AppShell: typeof import('./Shell').AppShell
let goToChecklistItem: typeof import('@/features/checklist/public').goToChecklistItem
let openSettingsAt: (page: 'models') => void

beforeAll(async () => {
  AppShell = (await import('./Shell')).AppShell
  goToChecklistItem = (await import('@/features/checklist/public')).goToChecklistItem
  const { openSettings } = await import('@/features/settings/public')
  openSettingsAt = (page) => openSettings({ page })
})

let container: HTMLDivElement
let root: Root | null = null
let menu: (payload: { action: string }) => void = () => undefined
const SetMenuLabels = vi.fn(async () => undefined)

const settle = () => act(async () => new Promise((resolve) => setTimeout(resolve, 0)))
const lastProps = <P,>(mock: { mock: { calls: unknown[][] } }) => mock.mock.calls.at(-1)?.[0] as P | undefined

beforeEach(async () => {
  window.history.replaceState(null, '', '/documents')
  window.localStorage.setItem(STORAGE_KEY, JSON.stringify({
    onboarding: { checklist: { openFile: '2026-12-20T09:00:00.000Z' }, checklistHiddenAt: '2026-12-20T09:05:00.000Z' },
  }))
  window.kitionDesktop = {
    EventsOn: (_event: string, handler: (payload: { action: string }) => void) => {
      menu = handler
      return () => undefined
    },
    SetMenuLabels,
  } as never
  vi.clearAllMocks()
  unsaved.hold = false
  unsaved.leaves.length = 0
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(AppShell))
  })
  await settle()
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container.remove()
  delete (window as { kitionDesktop?: unknown }).kitionDesktop
  window.localStorage.clear()
})

describe('Getting Started in the window', () => {
  it("names the Help menu's Getting Started with the checklist's progress", async () => {
    await vi.waitFor(() => expect(SetMenuLabels).toHaveBeenLastCalledWith(expect.objectContaining({ 'help.gettingStarted': 'Getting Started (1 of 6)', 'help.reopenOnboarding': 'Reopen Onboarding…' })))
  })

  it('opens Settings › Help & feedback, where the checklist is, from Help › Getting Started', async () => {
    await act(async () => menu({ action: 'help.gettingStarted' }))
    await settle()
    expect(lastProps<{ initialSection: string }>(mocks.DesktopSettingsPage)?.initialSection).toBe('help')
  })

  it("goes back to the launcher's sample entry and shows the checklist again from Help › Reopen Onboarding, keeping what is done", async () => {
    const homeChecklist = () => container.querySelector('[data-testid="getting-started-checklist"]')
    expect(homeChecklist()).toBeNull()
    await act(async () => menu({ action: 'help.reopenOnboarding' }))
    await settle()
    const launcher = lastProps<{ variant: string; onOpenSampleVault?: () => Promise<void> }>(mocks.WorkspaceLauncherScreen)
    expect(launcher?.variant).toBe('dialog')
    // The launcher offers its sample workspace, and its button adds it.
    const sample = document.body.querySelector<HTMLButtonElement>('[data-testid="workspace-launcher-sample"]')
    expect(sample).not.toBeNull()
    await act(async () => sample!.click())
    await settle()
    expect(mocks.addSampleVault).toHaveBeenCalledTimes(1)
    await vi.waitFor(() => expect(JSON.parse(window.localStorage.getItem(STORAGE_KEY)!).onboarding.checklistHiddenAt).toBeUndefined())
    expect(JSON.parse(window.localStorage.getItem(STORAGE_KEY)!).onboarding.checklist).toEqual({ openFile: '2026-12-20T09:00:00.000Z' })
    // The workspace's home shows the checklist again, with what is done checked off.
    await vi.waitFor(() => expect(homeChecklist()).not.toBeNull())
    expect(homeChecklist()?.textContent).toContain('1 of 6 done')
    expect(homeChecklist()?.querySelector('[data-testid="getting-started-item-openFile"]')).toBeNull()
  })

  it('asks before Help › Reopen Onboarding or Getting Started leaves Settings with a typed secret not saved', async () => {
    await act(async () => openSettingsAt('models'))
    await settle()
    unsaved.hold = true
    await act(async () => menu({ action: 'help.reopenOnboarding' }))
    await act(async () => menu({ action: 'help.gettingStarted' }))
    await settle()
    // Nothing happened yet: Settings is still on its page, and the launcher is closed.
    expect(lastProps<{ initialSection: string }>(mocks.DesktopSettingsPage)?.initialSection).toBe('models')
    expect(mocks.WorkspaceLauncherScreen).not.toHaveBeenCalled()
    expect(JSON.parse(window.localStorage.getItem(STORAGE_KEY)!).onboarding.checklistHiddenAt).toEqual(expect.any(String))
    // Discard: each goes on.
    await act(async () => unsaved.discard())
    await settle()
    expect(lastProps<{ variant: string }>(mocks.WorkspaceLauncherScreen)?.variant).toBe('dialog')
    expect(lastProps<{ initialSection: string }>(mocks.DesktopSettingsPage)?.initialSection).toBe('help')
  })

  it("asks before the checklist's command palette item leaves Settings with a typed secret not saved", async () => {
    await act(async () => openSettingsAt('models'))
    await settle()
    unsaved.hold = true
    await act(async () => goToChecklistItem('commandPalette'))
    await settle()
    expect(container.ownerDocument.querySelector('main[inert]')).not.toBeNull()
    expect(mocks.CommandPalette).not.toHaveBeenCalled()
    await act(async () => unsaved.discard())
    await settle()
    expect(container.ownerDocument.querySelector('main[inert]')).toBeNull()
    expect(mocks.CommandPalette).toHaveBeenCalled()
  })

  it('leaves Settings and opens the command palette for the checklist\'s command palette item', async () => {
    await act(async () => menu({ action: 'help.gettingStarted' }))
    await settle()
    expect(container.ownerDocument.querySelector('main[inert]')).not.toBeNull()
    await act(async () => goToChecklistItem('commandPalette'))
    await settle()
    expect(mocks.CommandPalette).toHaveBeenCalled()
    expect(container.ownerDocument.querySelector('main[inert]')).toBeNull()
  })

  it('takes only the command palette item itself, so that the others need a workspace to take them (else a notice)', async () => {
    let taken: boolean[] = []
    await act(async () => {
      taken = [goToChecklistItem('commandPalette'), goToChecklistItem('history')]
    })
    expect(taken).toEqual([true, false])
  })
})
