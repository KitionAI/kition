import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { WorkspaceSidebar } from './WorkspaceSidebar'
import { WorkspaceTree } from './WorkspaceTree'

let container: HTMLDivElement
let root: Root | null = null

function defaultProps(overrides: Partial<Parameters<typeof WorkspaceSidebar>[0]> = {}): Parameters<typeof WorkspaceSidebar>[0] {
  return {
    loading: false,
    rootPath: '/tmp/test',
    workspaceDisplayName: 'test',
    privateExpanded: true,
    createMenuOpen: false,
    createMenuTriggerPath: '',
    treeContent: createElement('div', null, 'Tree'),
    onTogglePrivate: vi.fn(),
    onOpenCreateMenu: vi.fn(),
    onCloseCreateMenu: vi.fn(),
    onCreateFolder: vi.fn(),
    ...overrides,
  }
}

async function mount(props: Parameters<typeof WorkspaceSidebar>[0]) {
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(WorkspaceSidebar, props))
    await Promise.resolve()
  })
}

beforeEach(() => {
  container = document.createElement('div')
  document.body.appendChild(container)
})

afterEach(() => {
  root?.unmount()
  container.remove()
  vi.restoreAllMocks()
})

describe('WorkspaceSidebar', () => {
  it('keeps only the community marks and the collapse action in the header', async () => {
    const onToggleSidebar = vi.fn()
    await mount(defaultProps({ onToggleSidebar }))

    const buttons = Array.from(container.querySelectorAll<HTMLButtonElement>('.workspace-sidebar-header button'))
    expect(buttons.map((button) => button.getAttribute('aria-label'))).toEqual(['Star Kition on GitHub', 'Join the Discord', 'Kition on Reddit', 'Sponsor Kition', 'Collapse sidebar'])
    act(() => buttons[4].click())
    expect(onToggleSidebar).toHaveBeenCalledTimes(1)
  })

  it('keeps the header create action available when the workspace tree is empty', async () => {
    const onOpenCreateMenu = vi.fn()
    await mount(defaultProps({
      treeContent: null,
      onOpenCreateMenu,
    }))

    expect(container.textContent).not.toContain('No documents yet')

    const createButton = container.querySelector('.document-private-create') as HTMLButtonElement
    expect(createButton).not.toBeNull()
    await act(async () => {
      createButton.click()
      await Promise.resolve()
    })

    expect(onOpenCreateMenu).toHaveBeenCalledTimes(1)
  })

  it('omits file import from the header create menu', async () => {
    await mount(defaultProps({
      createMenuOpen: true,
      createMenuTriggerPath: '',
    }))

    const options = Array.from(document.body.querySelectorAll('.document-create-option'))
      .map((option) => option.textContent?.trim())
    expect(options).toEqual(['Folder'])
    expect(document.body.textContent).not.toContain('Import file')
  })

  it('imports OS files dropped on the tree area into the workspace root', async () => {
    const onPasteFiles = vi.fn()
    await mount(defaultProps({ onPasteFiles }))
    const zone = container.querySelector<HTMLElement>('[data-testid="document-tree-drop-zone"]')!
    const file = new File(['8BPS'], 'Poster.psd', { type: 'image/vnd.adobe.photoshop' })
    const transfer = { types: ['Files'], files: [file], items: [], dropEffect: 'none' }
    const dragEvent = (type: string) => {
      const event = new Event(type, { bubbles: true, cancelable: true })
      Object.defineProperty(event, 'dataTransfer', { value: transfer })
      return event
    }

    const over = dragEvent('dragover')
    await act(async () => { zone.dispatchEvent(over) })
    expect(over.defaultPrevented).toBe(true)
    expect(transfer.dropEffect).toBe('copy')
    expect(zone.className).toContain('ring-primary/40')

    const drop = dragEvent('drop')
    await act(async () => { zone.dispatchEvent(drop); await Promise.resolve() })
    expect(drop.defaultPrevented).toBe(true)
    expect(onPasteFiles).toHaveBeenCalledWith([{ file, relativePath: 'Poster.psd' }])
    expect(zone.className).not.toContain('ring-primary/40')
  })

  it('lets go of the drop highlight when a row of the tree takes the files', async () => {
    const onPasteFiles = vi.fn()
    const onImportFiles = vi.fn()
    await mount(defaultProps({
      onPasteFiles,
      treeContent: createElement(WorkspaceTree, {
        nodes: [{ type: 'folder', path: 'notes', name: 'notes', title: 'notes', parentPath: '', children: [] }],
        activePath: '',
        onOpen: vi.fn(),
        expandedPaths: new Set<string>(),
        modifiedPaths: new Set<string>(),
        icons: {},
        moveTargets: [],
        onToggleFolder: vi.fn(),
        onCreateInside: vi.fn(),
        onDelete: vi.fn(),
        onDuplicate: vi.fn(),
        onRename: vi.fn(),
        onMoveToFolder: vi.fn(),
        onSetIcon: vi.fn(),
        onDropNode: vi.fn(),
        onImportFiles,
      }),
    }))
    const zone = container.querySelector<HTMLElement>('[data-testid="document-tree-drop-zone"]')!
    const row = zone.querySelector<HTMLElement>('.document-tree-row')!
    const file = new File(['PK'], 'Letter.docx')
    const dragOnRow = async (type: string) => {
      const event = new Event(type, { bubbles: true, cancelable: true })
      Object.defineProperty(event, 'dataTransfer', {
        value: { types: ['Files'], files: [file], items: [], dropEffect: 'none', getData: () => '' },
      })
      await act(async () => { row.dispatchEvent(event); await Promise.resolve() })
    }

    await dragOnRow('dragover')
    expect(zone.className).toContain('ring-primary/40')

    await dragOnRow('drop')
    expect(onImportFiles).toHaveBeenCalledWith([file], 'notes')
    expect(onPasteFiles).not.toHaveBeenCalled()
    expect(zone.className).not.toContain('ring-primary/40')
  })

  it('opens and closes every folder with one button, named after what it does', async () => {
    const onToggleAllFolders = vi.fn()
    const named = () => container.querySelector<HTMLButtonElement>('[data-testid="toggle-all-folders"]')
    await mount(defaultProps({ foldersOpen: false, onToggleAllFolders }))
    expect(named()?.getAttribute('aria-label')).toBe('Expand all folders')
    act(() => named()!.click())
    expect(onToggleAllFolders).toHaveBeenCalledTimes(1)

    await act(async () => root!.render(createElement(WorkspaceSidebar, defaultProps({ foldersOpen: true, onToggleAllFolders }))))
    expect(named()?.getAttribute('aria-label')).toBe('Collapse all folders')
    // A closed tree shows no folder: the button opens it.
    await act(async () => root!.render(createElement(WorkspaceSidebar, defaultProps({ foldersOpen: true, privateExpanded: false, onToggleAllFolders }))))
    expect(named()?.getAttribute('aria-label')).toBe('Expand all folders')
    await act(async () => root!.render(createElement(WorkspaceSidebar, defaultProps())))
    expect(named()).toBeNull()
  })

  it('ignores drags that carry no files', async () => {
    const onPasteFiles = vi.fn()
    await mount(defaultProps({ onPasteFiles }))
    const zone = container.querySelector<HTMLElement>('[data-testid="document-tree-drop-zone"]')!
    const event = new Event('dragover', { bubbles: true, cancelable: true })
    Object.defineProperty(event, 'dataTransfer', { value: { types: ['text/plain'], files: [], items: [] } })
    await act(async () => { zone.dispatchEvent(event) })
    expect(event.defaultPrevented).toBe(false)
  })
})
