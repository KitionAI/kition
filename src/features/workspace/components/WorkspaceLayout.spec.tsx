/**
 * AI Chat's edge from the keyboard: the resizer is a focusable separator that reports the pane's
 * width, and ← and → move the edge by 16px, within the pane's range.
 */
import { act, createElement, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { useWorkspaceChrome } from '@/features/workspace/hooks/useWorkspaceChrome'
import { WorkspaceLayout } from './WorkspaceLayout'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root | null = null

beforeEach(() => {
  localStorage.clear()
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  container.remove()
})

function Screen() {
  const chrome = useWorkspaceChrome()
  const [editor] = useState(() => createElement('div', null, 'Editor'))
  return createElement(WorkspaceLayout, {
    sidebar: null,
    sidebarWidth: 260,
    editor,
    rightPane: createElement('div', null, 'AI Chat'),
    rightPaneWidth: chrome.agentSidebarWidth,
    onResizeSidebar: vi.fn(),
    onResizeRightPane: chrome.handleAgentSidebarResize,
    onResizeRightPaneBy: chrome.resizeAgentSidebarBy,
  })
}

const resizer = () => container.querySelector<HTMLElement>('[data-testid="workspace-agent-resizer"]')!

function press(key: string, times = 1) {
  for (let index = 0; index < times; index += 1) {
    act(() => {
      resizer().dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }))
    })
  }
}

describe('AI Chat resizer', () => {
  it('is a focusable separator named Resize AI Chat that reports the width and its range', () => {
    act(() => root!.render(createElement(Screen)))
    const handle = resizer()
    expect(handle.getAttribute('role')).toBe('separator')
    expect(handle.tabIndex).toBe(0)
    expect(handle.getAttribute('aria-label')).toBe('Resize AI Chat')
    expect(handle.getAttribute('aria-orientation')).toBe('vertical')
    expect(handle.getAttribute('aria-valuenow')).toBe('408')
    expect(handle.getAttribute('aria-valuemin')).toBe('340')
    expect(handle.getAttribute('aria-valuemax')).toBe('720')
  })

  it('widens the pane by 16px on ← and narrows it on →, and keeps the width', () => {
    act(() => root!.render(createElement(Screen)))
    press('ArrowLeft')
    expect(resizer().getAttribute('aria-valuenow')).toBe('424')
    expect(container.querySelector<HTMLElement>('.document-workspace')?.style.getPropertyValue('--workspace-agent-sidebar-width')).toBe('424px')
    press('ArrowRight', 2)
    expect(resizer().getAttribute('aria-valuenow')).toBe('392')
    act(() => root!.unmount())
    root = createRoot(container)
    act(() => root!.render(createElement(Screen)))
    expect(resizer().getAttribute('aria-valuenow')).toBe('392')
  })

  it('stops at the narrowest and the widest pane', () => {
    act(() => root!.render(createElement(Screen)))
    press('ArrowRight', 10)
    expect(resizer().getAttribute('aria-valuenow')).toBe('340')
    press('ArrowLeft', 40)
    expect(resizer().getAttribute('aria-valuenow')).toBe('720')
  })

  it('leaves other keys to the page', () => {
    act(() => root!.render(createElement(Screen)))
    const event = new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true })
    act(() => { resizer().dispatchEvent(event) })
    expect(event.defaultPrevented).toBe(false)
    expect(resizer().getAttribute('aria-valuenow')).toBe('408')
  })
})
