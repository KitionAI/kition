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
})
