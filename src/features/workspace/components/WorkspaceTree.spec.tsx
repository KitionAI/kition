import { act, createElement, Fragment, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { useAppShortcut } from '@/features/settings/public'
import type { WorkspaceTreeNode } from '@/features/workspace/lib/workspace'
import { useMenuDismiss } from '@/lib/useMenuDismiss'
import { createDefaultDesktopSettings } from '@/services/desktopSettings'
import { WorkspaceTree } from './WorkspaceTree'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root | null = null

async function mount(node: ReturnType<typeof createElement>) {
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(node)
    await Promise.resolve()
  })
}

async function unmount() {
  await act(async () => {
    root?.unmount()
  })
  root = null
  container?.remove()
}

function makeFileNode(overrides: Partial<WorkspaceTreeNode> = {}): WorkspaceTreeNode {
  return {
    type: 'file',
    path: 'notes/a.md',
    name: 'a.md',
    title: 'a',
    format: 'markdown',
    parentPath: 'notes',
    children: [],
    ...overrides,
  }
}

function makeProps(overrides: Record<string, any> = {}) {
  return {
    nodes: [],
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
    ...overrides,
  }
}

function findRow(name: string): HTMLElement {
  const rows = Array.from(container.querySelectorAll('.document-tree-row')) as HTMLElement[]
  const match = rows.find((row) => row.textContent?.includes(name))
  if (!match) {
    throw new Error(`Could not find row with text "${name}"`)
  }
  return match
}

describe('WorkspaceTree click behavior', () => {
  beforeEach(async () => {
    await unmount()
  })

  it('clicking an inactive file calls onOpen, not startRename', async () => {
    const node = makeFileNode({ path: 'notes/a.md', name: 'a.md' })
    const onOpen = vi.fn()
    await mount(
      createElement(WorkspaceTree, makeProps({
        nodes: [node],
        activePath: 'notes/other.md',
        onOpen,
      })),
    )

    const row = findRow('a.md')
    await act(async () => {
      row.click()
    })

    expect(onOpen).toHaveBeenCalledTimes(1)
    expect(onOpen).toHaveBeenCalledWith('notes/a.md')
    expect(container.querySelector('input.document-tree-rename-input')).toBeNull()
  })

  it('clicking the active editable markdown file does NOT enter rename mode (rename only via context menu)', async () => {
    const node = makeFileNode({ path: 'notes/a.md', name: 'a.md', title: 'a', format: 'markdown' })
    const onOpen = vi.fn()
    await mount(
      createElement(WorkspaceTree, makeProps({
        nodes: [node],
        activePath: 'notes/a.md',
        onOpen,
      })),
    )

    const row = findRow('a.md')
    await act(async () => {
      row.click()
    })

    expect(onOpen).toHaveBeenCalledTimes(1)
    expect(onOpen).toHaveBeenCalledWith('notes/a.md')
    expect(container.querySelector('input.document-tree-rename-input')).toBeNull()
  })

  it('Escape closes a move menu that has nowhere to move to, and the row has the keyboard again', async () => {
    const node = makeFileNode({ path: 'a.md', name: 'a.md', parentPath: '' })
    await mount(createElement(WorkspaceTree, makeProps({ nodes: [node], onCreateInside: undefined })))
    const row = findRow('a.md')
    const button = (text: string) => Array.from(document.querySelectorAll('button'))
      .find((each) => [each.getAttribute('aria-label'), each.textContent].some((label) => label?.includes(text)))
    await act(async () => button('More actions')?.click())
    await act(async () => button('Move to')?.click())
    const menu = document.querySelector<HTMLElement>('.document-tree-move-menu')
    expect(menu?.querySelector('button')).toBeNull()
    expect(document.activeElement).toBe(menu)

    await act(async () => {
      document.activeElement?.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key: 'Escape' }))
    })
    expect(document.querySelector('.document-tree-move-menu')).toBeNull()
    expect(document.activeElement).toBe(row)
  })

  it('clicking an active virtual file does NOT enter rename mode (onOpen called instead)', async () => {
    const node = makeFileNode({ path: 'notes/a.md', name: 'a.md', format: 'markdown', virtual: true })
    const onOpen = vi.fn()
    await mount(
      createElement(WorkspaceTree, makeProps({
        nodes: [node],
        activePath: 'notes/a.md',
        onOpen,
      })),
    )

    const row = findRow('a.md')
    await act(async () => {
      row.click()
    })

    expect(onOpen).toHaveBeenCalledTimes(1)
    expect(onOpen).toHaveBeenCalledWith('notes/a.md')
    expect(container.querySelector('input.document-tree-rename-input')).toBeNull()
  })

  it('clicking an active non-editable file (pdf) does NOT enter rename mode', async () => {
    const node = makeFileNode({ path: 'notes/doc.pdf', name: 'doc.pdf', title: 'doc', format: 'pdf' })
    const onOpen = vi.fn()
    await mount(
      createElement(WorkspaceTree, makeProps({
        nodes: [node],
        activePath: 'notes/doc.pdf',
        onOpen,
      })),
    )

    const row = findRow('doc.pdf')
    await act(async () => {
      row.click()
    })

    expect(onOpen).toHaveBeenCalledTimes(1)
    expect(onOpen).toHaveBeenCalledWith('notes/doc.pdf')
    expect(container.querySelector('input.document-tree-rename-input')).toBeNull()
  })

  it('clicking an active file with undefined format does NOT enter rename mode (onOpen called instead)', async () => {
    const node = makeFileNode({ path: 'notes/unknown', name: 'unknown', title: 'unknown', format: undefined })
    const onOpen = vi.fn()
    await mount(
      createElement(WorkspaceTree, makeProps({
        nodes: [node],
        activePath: 'notes/unknown',
        onOpen,
      })),
    )

    const row = findRow('unknown')
    await act(async () => {
      row.click()
    })

    expect(onOpen).toHaveBeenCalledTimes(1)
    expect(onOpen).toHaveBeenCalledWith('notes/unknown')
    expect(container.querySelector('input.document-tree-rename-input')).toBeNull()
  })
})

describe('WorkspaceTree drag feedback', () => {
  beforeEach(async () => {
    await unmount()
  })

  it('marks only the dragged row with is-dragging so the source is visually lifted', async () => {
    const dragged = makeFileNode({ path: 'notes/a.md', name: 'a.md', parentPath: 'notes' })
    const other = makeFileNode({ path: 'notes/b.md', name: 'b.md', title: 'b', parentPath: 'notes' })
    await mount(
      createElement(WorkspaceTree, makeProps({
        nodes: [dragged, other],
        draggingPath: 'notes/a.md',
        // Supplying drag callbacks makes this instance a controlled subtree that
        // reads draggingPath from props rather than local state.
        onDragNodeStart: vi.fn(),
        onDragNodeOver: vi.fn(),
        onDragNodeEnd: vi.fn(),
      })),
    )

    expect(findRow('a.md').classList.contains('is-dragging')).toBe(true)
    expect(findRow('b.md').classList.contains('is-dragging')).toBe(false)
  })

  it('opens an insertion slot at the drop position so the target gap is visible', async () => {
    const dragged = makeFileNode({ path: 'notes/a.md', name: 'a.md', parentPath: 'notes' })
    const other = makeFileNode({ path: 'notes/b.md', name: 'b.md', title: 'b', parentPath: 'notes' })
    await mount(
      createElement(WorkspaceTree, makeProps({
        nodes: [dragged, other],
        draggingPath: 'notes/a.md',
        dropIndicator: { path: 'notes/b.md', position: 'before' },
        onDragNodeStart: vi.fn(),
        onDragNodeOver: vi.fn(),
        onDragNodeEnd: vi.fn(),
      })),
    )

    const slots = container.querySelectorAll('.document-tree-drop-slot')
    expect(slots.length).toBe(1)
    const bWrap = findRow('b.md').closest('.document-tree-row-wrap')!
    // The slot renders as the first child of b.md's wrap (a 'before' gap).
    expect(bWrap.firstElementChild?.classList.contains('document-tree-drop-slot')).toBe(true)
  })
})

describe('WorkspaceTree context menu', () => {
  beforeEach(async () => {
    await unmount()
    document.querySelectorAll('.document-tree-menu').forEach((menu) => menu.remove())
  })

  it.each(['F10', 'ContextMenu'])('opens the menu on the row from %s without a native contextmenu event', async (key) => {
    const onOpen = vi.fn()
    await mount(createElement(WorkspaceTree, makeProps({ nodes: [makeFileNode()], onOpen })))
    const row = findRow('a.md')
    row.focus()
    const event = new KeyboardEvent('keydown', { key, shiftKey: key === 'F10', bubbles: true, cancelable: true })
    await act(async () => {
      row.dispatchEvent(event)
    })
    expect(event.defaultPrevented).toBe(true)
    expect(document.querySelector('.document-tree-menu button')).toBe(document.activeElement)
    expect(onOpen).not.toHaveBeenCalled()
  })

  it('leaves Shift+F10 to the app when the person made it a shortcut, and otherwise closes a menu that is open', async () => {
    // The New menu, which the shortcut opens and closes again.
    function NewMenu() {
      const [open, setOpen] = useState(false)
      useMenuDismiss(open, (target) => Boolean(target.closest('#new-menu')), () => setOpen(false))
      useAppShortcut('newDocument', () => setOpen((shown) => !shown))
      return open ? createElement('div', { id: 'new-menu' }) : null
    }
    const newMenu = () => document.querySelector('#new-menu')
    const saved = (shortcuts: Record<string, string>) => act(async () => {
      window.dispatchEvent(new CustomEvent('desktop-settings-updated', { detail: { ...createDefaultDesktopSettings(), shortcuts } }))
    })
    await mount(createElement(Fragment, null, createElement(WorkspaceTree, makeProps({ nodes: [makeFileNode()] })), createElement(NewMenu)))
    const press = () => act(async () => {
      findRow('a.md').dispatchEvent(new KeyboardEvent('keydown', { key: 'F10', shiftKey: true, bubbles: true, cancelable: true }))
    })
    await saved({ newDocument: 'Shift+F10' })
    await press()
    expect(newMenu()).not.toBeNull()
    await press()
    expect(newMenu()).toBeNull()
    await press()
    expect(newMenu()).not.toBeNull()
    expect(document.querySelector('.document-tree-menu')).toBeNull()
    await saved({})
    await press()
    expect(newMenu()).toBeNull()
    expect(document.querySelector('.document-tree-menu')).not.toBeNull()
  })

  it('leaves other shortcuts and child controls alone', async () => {
    await mount(createElement(WorkspaceTree, makeProps({ nodes: [makeFileNode()] })))
    const row = findRow('a.md')
    const more = row.querySelector<HTMLElement>('[data-tree-more-trigger]')!
    await act(async () => {
      row.dispatchEvent(new KeyboardEvent('keydown', { key: 'F10', bubbles: true }))
      row.dispatchEvent(new KeyboardEvent('keydown', { key: 'F10', shiftKey: true, ctrlKey: true, bubbles: true }))
      more.dispatchEvent(new KeyboardEvent('keydown', { key: 'F10', shiftKey: true, bubbles: true }))
    })
    expect(document.querySelector('.document-tree-menu')).toBeNull()
  })

  it('right-clicking a file row opens the same menu as the more button', async () => {
    const node = makeFileNode({ path: 'notes/a.md', name: 'a.md' })
    await mount(createElement(WorkspaceTree, makeProps({ nodes: [node] })))

    const row = findRow('a.md')
    const event = new MouseEvent('contextmenu', { bubbles: true, cancelable: true })
    await act(async () => {
      row.dispatchEvent(event)
    })

    expect(event.defaultPrevented).toBe(true)
    const menu = document.body.querySelector('.document-tree-menu')
    expect(menu).not.toBeNull()
    expect(menu?.textContent).toContain('Rename')
    expect(row.querySelector('[data-tree-more-trigger]')?.getAttribute('aria-expanded')).toBe('true')
  })

  // A press in a kit's editor (an iframe) never reaches this window by itself.
  describe('a press in an open editor', () => {
    const openMenu = async () => {
      const node = makeFileNode({ path: 'a.md', name: 'a.md', parentPath: '' })
      const folder = makeFileNode({ type: 'folder', path: 'archive', name: 'archive', title: 'archive', format: undefined, parentPath: '' })
      await mount(createElement(WorkspaceTree, makeProps({ nodes: [node], moveTargets: [folder] })))
      await act(async () => {
        findRow('a.md').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }))
      })
      expect(document.body.querySelector('.document-tree-menu')).not.toBeNull()
    }
    const blurWindow = () => act(async () => void window.dispatchEvent(new Event('blur')))

    it('reaches this window while the menu is open, and only then', async () => {
      expect(document.documentElement.dataset.menuOpen).toBeUndefined()
      await openMenu()
      expect(document.documentElement.dataset.menuOpen).toBe('true')
      await act(async () => void document.body.dispatchEvent(new MouseEvent('mousedown', { bubbles: true })))
      expect(document.body.querySelector('.document-tree-menu')).toBeNull()
      expect(document.documentElement.dataset.menuOpen).toBeUndefined()
    })

    it('closes the menu when the editor takes the focus', async () => {
      await openMenu()
      await blurWindow()
      expect(document.body.querySelector('.document-tree-menu')).toBeNull()
    })

    it('closes Move to as well', async () => {
      await openMenu()
      const move = Array.from(document.querySelectorAll('button')).find((button) => button.textContent?.includes('Move to'))
      await act(async () => move?.click())
      expect(document.body.querySelector('.document-tree-move-menu')).not.toBeNull()
      expect(document.documentElement.dataset.menuOpen).toBe('true')
      await blurWindow()
      expect(document.body.querySelector('.document-tree-move-menu')).toBeNull()
    })
  })

  it('the icon picker closes too when an open editor takes the focus', async () => {
    const node = makeFileNode({ path: 'a.md', name: 'a.md', parentPath: '' })
    await mount(createElement(WorkspaceTree, makeProps({ nodes: [node] })))
    await act(async () => {
      findRow('a.md').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }))
    })
    const change = Array.from(document.querySelectorAll('button')).find((button) => button.textContent?.includes('Change icon'))
    await act(async () => change?.click())
    expect(document.querySelector('.document-emoji-popover')).not.toBeNull()
    expect(document.documentElement.dataset.menuOpen).toBe('true')
    await act(async () => void window.dispatchEvent(new Event('blur')))
    expect(document.querySelector('.document-emoji-popover')).toBeNull()
  })

  describe('its place', () => {
    const rect = (left: number, top: number, width: number, height: number) => new DOMRect(left, top, width, height)
    const menuCorner = () => {
      const menu = document.body.querySelector<HTMLElement>('.document-tree-menu')
      return menu && [menu.style.left, menu.style.top]
    }
    const press = (target: Element, clientX: number, clientY: number) => act(async () => {
      target.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX, clientY }))
    })

    async function mountRow(top: number) {
      const node = makeFileNode({ path: 'a.md', name: 'a.md', parentPath: '' })
      await mount(createElement(WorkspaceTree, makeProps({ nodes: [node], onCreateInside: undefined })))
      const row = findRow('a.md')
      const more = row.querySelector<HTMLElement>('[data-tree-more-trigger]')!
      row.getBoundingClientRect = () => rect(10, top, 240, 28)
      more.getBoundingClientRect = () => rect(222, top + 4, 20, 20)
      return { row, more }
    }

    it('a right-click opens the menu where it was pressed, the more button beside itself', async () => {
      const { row, more } = await mountRow(100)
      await press(row, 64, 112)
      expect(menuCorner()).toEqual(['64px', '112px'])

      // Pressed again elsewhere on the row, the menu goes there.
      await press(row, 150, 120)
      expect(menuCorner()).toEqual(['150px', '120px'])

      await act(async () => more.click())
      await act(async () => more.click())
      expect(menuCorner()).toEqual(['250px', '128px'])
    })

    it('Move to opens where the right-click menu was', async () => {
      const { row } = await mountRow(100)
      await press(row, 64, 112)
      const move = Array.from(document.querySelectorAll('button')).find((button) => button.textContent?.includes('Move to'))
      await act(async () => move?.click())
      expect(document.body.querySelector('.document-tree-move-menu')).not.toBeNull()
      expect(menuCorner()).toEqual(['64px', '112px'])
    })

    it('near the bottom of the window the menu goes up as far as it needs to be whole', async () => {
      const { row } = await mountRow(window.innerHeight - 40)
      await press(row, 64, window.innerHeight - 30)
      expect(menuCorner()).toEqual(['64px', `${window.innerHeight - 308}px`])
    })

    it('a right-click in the open menu leaves it where it is', async () => {
      const { row } = await mountRow(100)
      await press(row, 64, 112)
      await press(document.body.querySelector('.document-tree-menu button')!, 90, 180)
      expect(menuCorner()).toEqual(['64px', '112px'])
    })
  })

  it.each([
    ['Budget.xlsx', 'xlsx'],
    ['Deck.kslide', 'slide'],
    ['Report.pdf', 'pdf'],
    ['Leads.ktable', 'table'],
  ] as const)('offers Rename and Move for a kit file (%s)', async (name, format) => {
    const node = makeFileNode({ path: name, name, title: name.replace(/\.\w+$/, ''), format, parentPath: '' })
    const folder = makeFileNode({ type: 'folder', path: 'archive', name: 'archive', title: 'archive', format: undefined, parentPath: '' })
    await mount(createElement(WorkspaceTree, makeProps({ nodes: [node], moveTargets: [folder] })))

    await act(async () => {
      findRow(name).dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }))
    })

    const menu = document.body.querySelector('.document-tree-menu')
    expect(menu?.textContent).toContain('Rename')
    expect(menu?.textContent).toContain('Move')
  })
})

describe('WorkspaceTree names the file manager of the system', () => {
  beforeEach(async () => {
    await unmount()
    document.querySelectorAll('.document-tree-menu').forEach((menu) => menu.remove())
  })
  afterEach(() => {
    delete (window as any).__KITION_DESKTOP__
  })

  it.each([
    ['darwin', 'Show in Finder'],
    ['win32', 'Show in File Explorer'],
    ['linux', 'Show in File Manager'],
  ])('on %s the row menu says %s', async (platform, label) => {
    Object.assign(window, { __KITION_DESKTOP__: { platform } })
    await mount(createElement(WorkspaceTree, makeProps({ nodes: [makeFileNode()], onRevealInOS: vi.fn() })))

    await act(async () => {
      findRow('a.md').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }))
    })

    const items = Array.from(document.body.querySelectorAll('.document-tree-menu button')).map((item) => item.textContent)
    expect(items).toContain(label)
  })
})
