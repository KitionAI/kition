import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true
// The shell mounts the star prompt and what's new, which read the build's version.
;(globalThis as { __APP_VERSION__?: string }).__APP_VERSION__ = 'test'

const mocks = vi.hoisted(() => ({
  showOpenWorkspace: vi.fn(async (_path: string) => false),
  WorkspaceLauncherScreen: vi.fn((_props: { variant: string; onSelectVault: (path: string) => Promise<void> }) => null),
  DesktopSettingsPage: vi.fn((_props: { initialSection: string }) => null),
  CommandPalette: vi.fn((_props: { onNewWorkspace?: () => void; checklist?: unknown }) => null),
  openExternalURL: vi.fn(async () => undefined),
  WorkspaceOpenModeDialog: vi.fn((_props: { open: boolean; onOpenCurrent: () => void }) => null),
  setActiveVault: vi.fn(async () => undefined),
}))

vi.mock('@/features/onboarding/maybeSeedOnboardingPack', () => ({ maybeSeedOnboardingPack: vi.fn(async () => '') }))
vi.mock('@/services/portalAccount', () => ({ restorePortalAccountSession: vi.fn(async () => null) }))
vi.mock('@/features/account/hooks/useKitionAccount', () => ({ useKitionAccount: () => ({ state: { status: 'signed_out', session: null } }) }))
vi.mock('@/features/history/public', () => ({ DocumentHistoryHost: () => null }))
vi.mock('@/services/desktop', () => ({
  getDesktopInfo: vi.fn(async () => ({ platform: 'darwin', app_version: '1.0.0' })),
  getDesktopBackendStatus: vi.fn(async () => ({ runtime_label: '' })),
  openWorkspaceWindow: vi.fn(),
  showOpenWorkspace: mocks.showOpenWorkspace,
  openExternalURL: mocks.openExternalURL,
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
    addSampleVault: vi.fn(),
    removeVault: vi.fn(),
    renameVault: vi.fn(),
    setActiveVault: mocks.setActiveVault,
  }),
}))
vi.mock('@/app/CommandPalette', () => ({ CommandPalette: mocks.CommandPalette }))
vi.mock('@/app/ConsoleCreditsExhaustedBanner', () => ({ ConsoleCreditsExhaustedBanner: () => null }))
vi.mock('@/features/settings/DesktopSettingsPage', () => ({ DesktopSettingsPage: mocks.DesktopSettingsPage }))
vi.mock('@/features/workspace/components/WorkspaceScreen', () => ({ WorkspaceScreen: () => null }))
vi.mock('@/features/workspace/components/WorkspaceLauncherScreen', () => ({ WorkspaceLauncherScreen: mocks.WorkspaceLauncherScreen }))
vi.mock('@/features/workspace/components/WorkspaceOpenModeDialog', () => ({ WorkspaceOpenModeDialog: mocks.WorkspaceOpenModeDialog }))

import { leaveDesktop, setDesktopLeaveGuard } from '@/services/desktopLeave'

let AppShell: typeof import('./Shell').AppShell

beforeAll(async () => {
  AppShell = (await import('./Shell')).AppShell
})

let container: HTMLDivElement
let root: Root | null = null
let menu: (payload: { action: string }) => void = () => undefined
const SetMenuLabels = vi.fn(async () => undefined)
const UpdatesCheck = vi.fn(async () => ({ phase: 'checking' }))

const settle = () => act(async () => new Promise((resolve) => setTimeout(resolve, 0)))
const lastProps = <P,>(mock: { mock: { calls: unknown[][] } }) => mock.mock.calls.at(-1)?.[0] as P | undefined

beforeEach(async () => {
  window.history.replaceState(null, '', '/documents')
  window.kitionDesktop = {
    EventsOn: (_event: string, handler: (payload: { action: string }) => void) => {
      menu = handler
      return () => undefined
    },
    SetMenuLabels,
    UpdatesCheck,
  } as never
  vi.clearAllMocks()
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

describe('the Help menu in the window', () => {
  it('names its new rows in the interface language', async () => {
    await vi.waitFor(() => expect(SetMenuLabels).toHaveBeenLastCalledWith(expect.objectContaining({
      'help.keyboardShortcuts': 'Keyboard Shortcuts',
      'help.sendFeedback': 'Send Feedback…',
      'help.documentation': 'Documentation',
      'help.changelog': 'Changelog',
      'help.checkForUpdates': 'Check for Updates…',
    })))
  })

  it('opens Settings › Keyboard shortcuts from Keyboard Shortcuts', async () => {
    await act(async () => menu({ action: 'help.keyboardShortcuts' }))
    await settle()
    expect(lastProps<{ initialSection: string }>(mocks.DesktopSettingsPage)?.initialSection).toBe('shortcuts')
  })

  it('opens the feedback dialog from Send Feedback…', async () => {
    expect(document.querySelector('[data-testid="feedback-dialog"]')).toBeNull()
    await act(async () => menu({ action: 'help.sendFeedback' }))
    await settle()
    expect(document.querySelector('[data-testid="feedback-dialog"]')).not.toBeNull()
  })

  it('opens the documentation and the changelog in the browser', async () => {
    await act(async () => menu({ action: 'help.documentation' }))
    await act(async () => menu({ action: 'help.changelog' }))
    expect(mocks.openExternalURL.mock.calls).toEqual([
      ['https://github.com/KitionAI/kition#readme'],
      ['https://github.com/KitionAI/kition/releases'],
    ])
  })

  it('checks for updates and shows Settings › Updates from Check for Updates…', async () => {
    await act(async () => menu({ action: 'help.checkForUpdates' }))
    await settle()
    expect(UpdatesCheck).toHaveBeenCalledOnce()
    expect(lastProps<{ initialSection: string }>(mocks.DesktopSettingsPage)?.initialSection).toBe('updates')
  })

  it('says why Kition does not quit while a file is still being saved, and is in use again', async () => {
    await leaveDesktop('quit', () => undefined)
    expect(document.body.hasAttribute('inert')).toBe(true)
    await act(async () => menu({ action: 'quit.stillSaving' }))
    await settle()
    expect(document.body.hasAttribute('inert')).toBe(false)
    expect(document.body.textContent).toContain('a file is still being saved')
  })

  it("gives the command palette the checklist and New workspace, which opens the workspace launcher", async () => {
    await act(async () => menu({ action: 'help.gettingStarted' }))
    await settle()
    const { goToChecklistItem } = await import('@/features/checklist/public')
    await act(async () => goToChecklistItem('commandPalette'))
    await settle()
    const props = lastProps<{ onNewWorkspace?: () => void; checklist?: unknown }>(mocks.CommandPalette)
    expect(props?.checklist).toMatchObject({ total: 6 })
    await act(async () => props?.onNewWorkspace?.())
    await settle()
    expect(lastProps<{ variant: string }>(mocks.WorkspaceLauncherScreen)?.variant).toBe('dialog')
  })

  /** New workspace's launcher, with the workspace chosen there: it asks which window opens it. */
  async function chooseWorkspace(path: string) {
    await act(async () => menu({ action: 'help.gettingStarted' }))
    await settle()
    const { goToChecklistItem } = await import('@/features/checklist/public')
    await act(async () => goToChecklistItem('commandPalette'))
    await settle()
    await act(async () => lastProps<{ onNewWorkspace?: () => void }>(mocks.CommandPalette)?.onNewWorkspace?.())
    await settle()
    await act(async () => lastProps<{ onSelectVault: (path: string) => Promise<void> }>(mocks.WorkspaceLauncherScreen)?.onSelectVault(path))
    await settle()
  }

  it('shows the window that has the workspace open already, and asks neither which window nor about unsaved edits', async () => {
    const guard = vi.fn(async () => false)
    const stop = setDesktopLeaveGuard(guard)
    mocks.WorkspaceOpenModeDialog.mockClear()
    mocks.showOpenWorkspace.mockResolvedValueOnce(true)
    try {
      await chooseWorkspace('/tmp/other-vault')
      expect(mocks.showOpenWorkspace.mock.calls).toEqual([['/tmp/other-vault']])
      expect(mocks.WorkspaceOpenModeDialog.mock.calls.every(([props]) => !props.open)).toBe(true)
      expect(guard).not.toHaveBeenCalled()
      expect(mocks.setActiveVault).not.toHaveBeenCalled()
    } finally {
      stop()
    }
  })

  it('shows the window that opened the workspace while the question which window was open', async () => {
    const guard = vi.fn(async () => false)
    const stop = setDesktopLeaveGuard(guard)
    try {
      await chooseWorkspace('/tmp/other-vault')
      expect(lastProps<{ open: boolean }>(mocks.WorkspaceOpenModeDialog)?.open).toBe(true)
      mocks.showOpenWorkspace.mockResolvedValueOnce(true)
      await act(async () => lastProps<{ onOpenCurrent: () => void }>(mocks.WorkspaceOpenModeDialog)?.onOpenCurrent())
      await settle()
      expect(guard).not.toHaveBeenCalled()
      expect(mocks.setActiveVault).not.toHaveBeenCalled()
      expect(lastProps<{ open: boolean }>(mocks.WorkspaceOpenModeDialog)?.open).toBe(false)
    } finally {
      stop()
    }
  })

  it("asks about unsaved edits before New workspace's launcher opens another workspace in this window", async () => {
    const guard = vi.fn(async () => false)
    const stop = setDesktopLeaveGuard(guard)
    try {
      await chooseWorkspace('/tmp/other-vault')
      expect(lastProps<{ open: boolean }>(mocks.WorkspaceOpenModeDialog)?.open).toBe(true)
      await act(async () => lastProps<{ onOpenCurrent: () => void }>(mocks.WorkspaceOpenModeDialog)?.onOpenCurrent())
      await settle()
      expect(guard).toHaveBeenCalledOnce()
      expect(mocks.setActiveVault).not.toHaveBeenCalled()

      guard.mockResolvedValue(true)
      await act(async () => lastProps<{ onOpenCurrent: () => void }>(mocks.WorkspaceOpenModeDialog)?.onOpenCurrent())
      await settle()
      expect(mocks.setActiveVault).toHaveBeenCalledWith('/tmp/other-vault')
    } finally {
      stop()
    }
  })
})
