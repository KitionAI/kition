import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { WorkspaceTab } from '@/features/workspace/lib/workspace'
import { WorkspaceTabStrip } from './WorkspaceTabStrip'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const tabs: WorkspaceTab[] = [
  { id: 'doc-a', type: 'file-viewer', title: 'A', path: 'a.md', format: 'markdown' },
  { id: 'doc-b', type: 'file-viewer', title: 'B', path: 'b.md', format: 'markdown' },
]

let container: HTMLDivElement
let root: Root | null = null

beforeEach(() => {
  container = document.createElement('div')
  document.body.append(container)
  act(() => {
    root = createRoot(container)
    root.render(createElement(WorkspaceTabStrip, { tabs, activeTabId: 'doc-a', onActivate: vi.fn(), onClose: vi.fn() }))
  })
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  container.remove()
})

/** The Close row of the context menu of the tab titled `title`. */
function closeRow(title: string) {
  const tab = container.querySelector<HTMLElement>(`.document-tab[data-tab-title="${title}"]`)
  act(() => tab?.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 10, clientY: 10 })))
  const row = [...document.querySelectorAll<HTMLButtonElement>('.workspace-tab-context-menu-item')].find((item) => item.querySelector('span')?.textContent === 'Close')
  act(() => window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' })))
  return row
}

describe('WorkspaceTabStrip', () => {
  it('shows the close shortcut beside Close only for the tab in front, which the shortcut closes', () => {
    const active = closeRow('A')
    expect(active?.querySelector('kbd')?.textContent).toMatch(/W$/)
    const inactive = closeRow('B')
    expect(inactive).toBeDefined()
    expect(inactive?.querySelector('kbd')).toBeNull()
  })

  // A press in a kit's editor (an iframe) never reaches this window by itself.
  describe('a press in an open editor', () => {
    const contextMenu = () => document.querySelector('.workspace-tab-context-menu')
    const overflowMenu = () => container.querySelector('.document-tab-overflow-menu')
    const openContextMenu = () => {
      const tab = container.querySelector<HTMLElement>('.document-tab[data-tab-title="A"]')
      act(() => void tab?.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 10, clientY: 10 })))
      expect(contextMenu()).not.toBeNull()
    }
    /** No tab but the one in front has room (nothing has a size here), so the other is in the list. */
    const openOverflow = async () => {
      await act(() => new Promise<void>((resolve) => { window.requestAnimationFrame(() => resolve()) }))
      act(() => container.querySelector<HTMLButtonElement>('.document-tab-overflow-trigger')?.click())
      expect(overflowMenu()).not.toBeNull()
    }

    it('reaches this window while the tab menu is open, which closes when the editor takes the focus', () => {
      expect(document.documentElement.dataset.menuOpen).toBeUndefined()
      openContextMenu()
      expect(document.documentElement.dataset.menuOpen).toBe('true')
      act(() => void window.dispatchEvent(new Event('blur')))
      expect(contextMenu()).toBeNull()
      expect(document.documentElement.dataset.menuOpen).toBeUndefined()
    })

    it('reaches this window while the list of the other tabs is open, which closes when the editor takes the focus', async () => {
      await openOverflow()
      expect(document.documentElement.dataset.menuOpen).toBe('true')
      act(() => void window.dispatchEvent(new Event('blur')))
      expect(overflowMenu()).toBeNull()
      expect(document.documentElement.dataset.menuOpen).toBeUndefined()
    })
  })
})
