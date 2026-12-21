import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  WorkspaceLauncherScreen: vi.fn((_props: { variant: string }) => null),
  DesktopSettingsPage: vi.fn((_props: { initialSection: string }) => null),
  CommandPalette: vi.fn(() => null),
}))

vi.mock('@/features/onboarding/maybeSeedOnboardingPack', () => ({ maybeSeedOnboardingPack: vi.fn(async () => '') }))
vi.mock('@/services/portalAccount', () => ({ restorePortalAccountSession: vi.fn(async () => null) }))
vi.mock('@/features/history/public', () => ({ DocumentHistoryHost: () => null }))
vi.mock('@/services/desktop', () => ({
  getDesktopInfo: vi.fn(async () => ({ platform: 'darwin', app_version: '1.0.0' })),
  getDesktopBackendStatus: vi.fn(async () => ({ runtime_label: '' })),
  openWorkspaceWindow: vi.fn(),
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
    setActiveVault: vi.fn(),
  }),
}))
vi.mock('@/app/CommandPalette', () => ({ CommandPalette: mocks.CommandPalette }))
vi.mock('@/app/ConsoleCreditsExhaustedBanner', () => ({ ConsoleCreditsExhaustedBanner: () => null }))
vi.mock('@/features/settings/DesktopSettingsPage', () => ({ DesktopSettingsPage: mocks.DesktopSettingsPage }))
vi.mock('@/features/workspace/components/WorkspaceScreen', () => ({ WorkspaceScreen: () => null }))
vi.mock('@/features/workspace/components/WorkspaceLauncherScreen', () => ({ WorkspaceLauncherScreen: mocks.WorkspaceLauncherScreen }))
vi.mock('@/features/workspace/components/WorkspaceOpenModeDialog', () => ({ WorkspaceOpenModeDialog: () => null }))

const STORAGE_KEY = 'kition.desktop.state.v1'
let AppShell: typeof import('./Shell').AppShell
let goToChecklistItem: typeof import('@/features/checklist/public').goToChecklistItem

beforeAll(async () => {
  AppShell = (await import('./Shell')).AppShell
  goToChecklistItem = (await import('@/features/checklist/public')).goToChecklistItem
})

let container: HTMLDivElement
let root: Root | null = null
let menu: (payload: { action: string }) => void = () => undefined
const SetHelpMenu = vi.fn(async () => undefined)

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
    SetHelpMenu,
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

describe('Getting Started in the window', () => {
  it("names the Help menu's Getting Started with the checklist's progress", async () => {
    await vi.waitFor(() => expect(SetHelpMenu).toHaveBeenLastCalledWith({ gettingStarted: 'Getting Started (1 of 6)', reopenOnboarding: 'Reopen Onboarding…' }))
  })

  it('opens Settings › Help & feedback, where the checklist is, from Help › Getting Started', async () => {
    await act(async () => menu({ action: 'help.gettingStarted' }))
    await settle()
    expect(lastProps<{ initialSection: string }>(mocks.DesktopSettingsPage)?.initialSection).toBe('help')
  })

  it("goes back to the launcher's sample entry and shows the checklist again from Help › Reopen Onboarding, keeping what is done", async () => {
    await act(async () => menu({ action: 'help.reopenOnboarding' }))
    await settle()
    expect(lastProps<{ variant: string }>(mocks.WorkspaceLauncherScreen)?.variant).toBe('dialog')
    await vi.waitFor(() => expect(JSON.parse(window.localStorage.getItem(STORAGE_KEY)!).onboarding.checklistHiddenAt).toBeUndefined())
    expect(JSON.parse(window.localStorage.getItem(STORAGE_KEY)!).onboarding.checklist).toEqual({ openFile: '2026-12-20T09:00:00.000Z' })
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
