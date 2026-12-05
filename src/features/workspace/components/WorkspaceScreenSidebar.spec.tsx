import { describe, expect, it, vi } from 'vitest'

vi.mock('@/services/desktop', () => ({
  openExternalURL: vi.fn(),
  revealWorkspaceFolder: vi.fn(),
}))
vi.mock('@/features/account/hooks/useKitionAccount', () => ({ useKitionAccount: () => ({ state: { status: 'idle', session: null } }) }))
vi.mock('@/features/updates/UpdateBanner', () => ({ UpdateBanner: () => null }))
vi.mock('./WorkspaceSidebarPanel', () => ({ WorkspaceSidebarPanel: () => null }))

import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'

import { COMMUNITY_LINKS } from '@/features/community/communityLinks'
import { openExternalURL, revealWorkspaceFolder } from '@/services/desktop'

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
      createMenuOpen: false,
      createMenuTriggerPath: '',
      expandedPaths: new Set(['docs']),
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

  it('shows the sidebar loading while the first-run setup of the workspace runs', () => {
    expect(buildWorkspaceSidebarPanelProps(buildInput().input).loading).toBe(false)
    expect(buildWorkspaceSidebarPanelProps(buildInput({ preparing: true }).input).loading).toBe(true)
    expect(buildWorkspaceSidebarPanelProps(buildInput({ preparing: false }).input).loading).toBe(false)
  })
})

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

describe('WorkspaceScreenSidebarFooter', () => {
  it('lists the community under Community, each opened in the system browser at its address', async () => {
    expect(COMMUNITY_LINKS).toEqual([
      { id: 'discord', url: 'https://discord.gg/bFSjRDjVY' },
      { id: 'reddit', url: 'https://www.reddit.com/r/Kition' },
      { id: 'github', url: 'https://github.com/KitionAI/kition' },
    ])
    const container = document.createElement('div')
    document.body.appendChild(container)
    const root = createRoot(container)
    await act(async () => root.render(createElement(WorkspaceScreenSidebarFooter, { onOpenSettings: vi.fn() })))
    const button = container.querySelector<HTMLButtonElement>('[data-testid="community-nav-button"]')!
    expect(button.getAttribute('aria-label')).toBe('Community')
    await act(async () => button.click())
    const menu = document.querySelector('[data-testid="community-menu"]')!
    expect(menu.textContent).toContain('Community')
    const rows = ['discord', 'reddit', 'github'].map((id) => document.querySelector<HTMLButtonElement>(`[data-testid="community-link-${id}"]`)!)
    expect(rows.map((row) => row.textContent?.trim())).toEqual(['Join the Discord', 'Kition on Reddit', 'Star Kition on GitHub'])
    for (const [index, row] of rows.entries()) {
      await act(async () => row.click())
      expect(vi.mocked(openExternalURL)).toHaveBeenLastCalledWith(COMMUNITY_LINKS[index].url)
      if (index < rows.length - 1) {
        await act(async () => button.click())
        rows[index + 1] = document.querySelector<HTMLButtonElement>(`[data-testid="community-link-${COMMUNITY_LINKS[index + 1].id}"]`)!
      }
    }
    expect(vi.mocked(openExternalURL)).toHaveBeenCalledTimes(3)
    await act(async () => root.unmount())
    container.remove()
  })
})
