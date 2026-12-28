import { describe, expect, it, vi } from 'vitest'

vi.mock('@/services/desktop', () => ({
  openExternalURL: vi.fn(),
  revealWorkspaceFolder: vi.fn(),
}))
vi.mock('@/features/account/hooks/useKitionAccount', () => ({ useKitionAccount: () => ({ state: { status: 'idle', session: null } }) }))
vi.mock('@/features/updates/UpdateBanner', () => ({ UpdateBanner: () => null }))
vi.mock('@/services/desktopSettings', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/services/desktopSettings')>()
  return { ...actual, loadDesktopSettings: vi.fn(async () => ({ ...actual.createDefaultDesktopSettings(), shortcuts: { openWorkspace: 'Mod+Alt+J' } })) }
})
vi.mock('./WorkspaceSidebarPanel', () => ({ WorkspaceSidebarPanel: () => null }))

import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'

import { shortcutLabel } from '@/lib/shortcutLabel'
import { revealWorkspaceFolder } from '@/services/desktop'

import { buildWorkspaceSidebarPanelProps, WorkspaceScreenSidebarFooter, type WorkspaceScreenSidebarInput } from './WorkspaceScreenSidebar'

function buildInput(overrides: Partial<WorkspaceScreenSidebarInput> = {}) {
  const treeActions = {
    dropWorkspaceNode: vi.fn(async () => undefined),
    duplicateDocumentNode: vi.fn(async () => undefined),
    importBrowserFiles: vi.fn(async () => undefined),
    moveWorkspaceNodeToFolder: vi.fn(async () => undefined),
    refreshWorkspaceDocuments: vi.fn(async () => true),
  }
  const input: WorkspaceScreenSidebarInput = {
    tree: {
      collapseAllFolders: vi.fn(),
      createMenuOpen: false,
      createMenuTriggerPath: '',
      expandAllFolders: vi.fn(() => true),
      expandedPaths: new Set(['docs']),
      foldersOpen: true,
      hasFolders: true,
      loading: false,
      rootPath: '/vault',
      setWorkspaceItemIcon: vi.fn(),
      toggleFolder: vi.fn(),
      treeMetadata: { icons: { 'docs/a.md': 'star' } } as never,
      workspaceDisplayName: 'Vault',
    },
    treeNodes: [],
    moveTargets: [],
    activePath: 'docs/a.md',
    modifiedPaths: new Set(),
    createMenuActions: {} as never,
    treeActions: treeActions as never,
    rowActions: { handleTreeNodeDelete: vi.fn(), handleTreeNodeRename: vi.fn() } as never,
    chat: { addNodeToChat: vi.fn(async () => undefined), addNodeToNewChat: vi.fn(async () => undefined) } as never,
    chrome: { privateExpanded: true, onTogglePrivate: vi.fn(), onToggleSidebar: vi.fn() },
    desktop: true,
    onOpen: vi.fn(),
    onRefreshed: vi.fn(),
    onFoldersLeftClosed: vi.fn(),
    ...overrides,
  }
  return { input, treeActions }
}

describe('buildWorkspaceSidebarPanelProps', () => {
  it('offers desktop-only actions only on the desktop runtime', () => {
    const desktop = buildWorkspaceSidebarPanelProps(buildInput().input)
    expect(desktop.onRevealInOS).toBeDefined()
    expect(desktop.onImportFiles).toBeDefined()
    expect(desktop.onPasteFiles).toBeDefined()
    desktop.onRevealInOS!({ path: 'docs/a.md' } as never)
    expect(revealWorkspaceFolder).toHaveBeenCalledWith('docs/a.md')

    const web = buildWorkspaceSidebarPanelProps(buildInput({ desktop: false }).input)
    expect(web.onRevealInOS).toBeUndefined()
    expect(web.onImportFiles).toBeUndefined()
    expect(web.onPasteFiles).toBeUndefined()
  })

  it('reports a manual refresh only when it succeeded', async () => {
    const ok = buildInput()
    buildWorkspaceSidebarPanelProps(ok.input).onRefresh()
    await Promise.resolve()
    expect(ok.treeActions.refreshWorkspaceDocuments).toHaveBeenCalledWith(undefined, { silent: true, treeOnly: true })
    expect(ok.input.onRefreshed).toHaveBeenCalledTimes(1)

    const failed = buildInput()
    failed.treeActions.refreshWorkspaceDocuments.mockResolvedValue(false)
    buildWorkspaceSidebarPanelProps(failed.input).onRefresh()
    await Promise.resolve()
    expect(failed.input.onRefreshed).not.toHaveBeenCalled()
  })

  it('maps tree state and chrome onto the panel', () => {
    const { input } = buildInput()
    const props = buildWorkspaceSidebarPanelProps(input)
    expect(props.treeIcons).toEqual({ 'docs/a.md': 'star' })
    expect(props.treeExpandedPaths).toEqual(new Set(['docs']))
    expect(props.privateExpanded).toBe(true)
    expect(props.workspaceDisplayName).toBe('Vault')
    props.onTogglePrivate()
    expect(input.chrome.onTogglePrivate).toHaveBeenCalled()
  })

  it('closes every folder while one is open, else opens them all, and says when some stayed closed', () => {
    const { input } = buildInput()
    buildWorkspaceSidebarPanelProps(input).onToggleAllFolders!()
    expect(input.tree.collapseAllFolders).toHaveBeenCalledTimes(1)
    expect(input.tree.expandAllFolders).not.toHaveBeenCalled()

    const closed = buildInput({ tree: { ...input.tree, foldersOpen: false } }).input
    buildWorkspaceSidebarPanelProps(closed).onToggleAllFolders!()
    expect(closed.tree.expandAllFolders).toHaveBeenCalledTimes(1)
    expect(closed.chrome.onTogglePrivate).not.toHaveBeenCalled()
    expect(closed.onFoldersLeftClosed).not.toHaveBeenCalled()

    const large = buildInput({ tree: { ...input.tree, foldersOpen: false, expandAllFolders: vi.fn(() => false) } }).input
    buildWorkspaceSidebarPanelProps(large).onToggleAllFolders!()
    expect(large.onFoldersLeftClosed).toHaveBeenCalledTimes(1)

    expect(buildWorkspaceSidebarPanelProps(buildInput({ tree: { ...input.tree, hasFolders: false } }).input).onToggleAllFolders).toBeUndefined()
  })

  it('shows the tree itself when its folders are opened while it is closed', () => {
    const { input } = buildInput({ chrome: { privateExpanded: false, onTogglePrivate: vi.fn(), onToggleSidebar: vi.fn() } })
    buildWorkspaceSidebarPanelProps(input).onToggleAllFolders!()
    expect(input.chrome.onTogglePrivate).toHaveBeenCalledTimes(1)
    expect(input.tree.expandAllFolders).toHaveBeenCalledTimes(1)
  })

  it('shows the sidebar loading while the first-run setup of the workspace runs', () => {
    expect(buildWorkspaceSidebarPanelProps(buildInput().input).loading).toBe(false)
    expect(buildWorkspaceSidebarPanelProps(buildInput({ preparing: true }).input).loading).toBe(true)
    expect(buildWorkspaceSidebarPanelProps(buildInput({ preparing: false }).input).loading).toBe(false)
  })
})

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

describe('WorkspaceScreenSidebarFooter', () => {
  it('is [workspace][profile] at the start and Settings at the end, with no community button', async () => {
    const container = document.createElement('div')
    document.body.appendChild(container)
    const root = createRoot(container)
    await act(async () => root.render(createElement(WorkspaceScreenSidebarFooter, { onOpenSettings: vi.fn(), onOpenProfile: vi.fn(), onOpenVaultLauncher: vi.fn() })))
    const groups = [...container.querySelectorAll('.document-agent-nav-group')].map((group) => [...group.querySelectorAll('button')].map((button) => button.getAttribute('aria-label')))
    expect(groups).toEqual([['Switch workspace', 'Profile'], ['Settings']])
    expect(container.querySelector('[data-testid="portal-credit-summary"]')).toBeNull()
    await act(async () => root.unmount())
    container.remove()
  })

  it("names the shortcut the person gave Switch workspace, not its default (regressions/issue-106)", async () => {
    const container = document.createElement('div')
    document.body.appendChild(container)
    const root = createRoot(container)
    await act(async () => {
      root.render(createElement(WorkspaceScreenSidebarFooter, { onOpenSettings: vi.fn(), onOpenVaultLauncher: vi.fn() }))
      for (let i = 0; i < 5; i += 1) await Promise.resolve()
    })
    expect(container.querySelector('[data-testid="workspace-launcher-nav-button"]')?.getAttribute('title')).toBe(`Switch workspace (${shortcutLabel('Mod+Alt+J')})`)
    await act(async () => root.unmount())
    container.remove()
  })
})
