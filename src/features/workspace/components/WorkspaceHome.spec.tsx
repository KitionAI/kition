import { act, createElement, type ReactElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { shortcutLabel } from '@/lib/shortcutLabel'

const openSettings = vi.hoisted(() => vi.fn())
// The person changed New document's keys; the other two keep their defaults.
vi.mock('@/features/settings/public', () => ({
  openSettings,
  useAppShortcuts: () => ({ commandPalette: 'Mod+K', newDocument: 'Mod+Alt+N', openWorkspace: 'Mod+Shift+O', closeTab: 'Mod+W', help: 'Mod+/' }),
}))

import { WorkspaceEmptyState } from './WorkspaceEmptyState'
import { WorkspaceRecentFiles } from './WorkspaceRecentFiles'
import { WorkspaceShortcutHints } from './WorkspaceShortcutHints'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root | null = null

async function render(element: ReactElement) {
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(element)
  })
}

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container.remove()
  vi.clearAllMocks()
})

describe("the workspace's home", () => {
  it('lists the recent files, newest first, and opens the one picked', async () => {
    const onOpen = vi.fn()
    await render(createElement(WorkspaceRecentFiles, {
      files: [{ path: 'Notes/Plan.md', name: 'Plan.md', folder: 'Notes' }, { path: 'Budget.xlsx', name: 'Budget.xlsx', folder: '' }],
      onOpen,
    }))
    expect(container.querySelector('h2')?.textContent).toBe('Recent files')
    const rows = Array.from(container.querySelectorAll<HTMLButtonElement>('[data-testid="workspace-recent-file"]'))
    expect(rows.map((each) => each.textContent)).toEqual(['Plan.mdNotes', 'Budget.xlsx'])
    await act(async () => rows[0].click())
    expect(onOpen).toHaveBeenCalledWith('Notes/Plan.md')
  })

  it('shows no recent files section when there are none', async () => {
    await render(createElement(WorkspaceRecentFiles, { files: [], onOpen: vi.fn() }))
    expect(container.querySelector('[data-testid="workspace-recent-files"]')).toBeNull()
  })

  it("teaches three shortcuts with the person's own keys, and links to where they are changed", async () => {
    await render(createElement(WorkspaceShortcutHints))
    const hints = Array.from(container.querySelectorAll<HTMLElement>('[data-shortcut]')).map((each) => [
      each.dataset.shortcut,
      each.querySelector('dt')?.textContent,
      each.querySelector('kbd')?.textContent,
    ])
    expect(hints).toEqual([
      ['commandPalette', 'Command palette', shortcutLabel('Mod+K')],
      ['newDocument', 'New document', shortcutLabel('Mod+Alt+N')],
      ['openWorkspace', 'Open workspace', shortcutLabel('Mod+Shift+O')],
    ])
    await act(async () => container.querySelector<HTMLButtonElement>('.workspace-empty-state__shortcuts-change')?.click())
    expect(openSettings).toHaveBeenCalledWith({ page: 'shortcuts' })
  })

  it('puts the recent files under the agent, before the checklist, and the shortcuts last', async () => {
    await render(createElement(WorkspaceEmptyState, {
      kitCreations: [],
      onCreateDocument: vi.fn(),
      onOpenAgent: vi.fn(),
      recent: createElement('div', { 'data-slot': 'recent' }),
      checklist: createElement('div', { 'data-slot': 'checklist' }),
      shortcuts: createElement('div', { 'data-slot': 'shortcuts' }),
    }))
    const order = Array.from(container.querySelectorAll<HTMLElement>('.workspace-empty-state__prompt, [data-slot]'))
      .map((each) => each.dataset.slot ?? 'agent')
    expect(order).toEqual(['agent', 'recent', 'checklist', 'shortcuts'])
  })
})
