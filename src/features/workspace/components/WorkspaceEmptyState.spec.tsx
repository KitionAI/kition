import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { describe, expect, it, vi } from 'vitest'

import enWorkspace from '@/i18n/locales/en-US/workspace.json'
import menu from '../../../../kits/menu.json'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

async function renderEmptyState(props: Record<string, unknown>) {
  const { WorkspaceEmptyState } = await import('./WorkspaceEmptyState')
  const container = document.createElement('div')
  document.body.appendChild(container)
  let root: Root | null = null
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(WorkspaceEmptyState, props as any))
  })
  return {
    container,
    unmount: async () => {
      await act(async () => root?.unmount())
      container.remove()
    },
  }
}

describe('WorkspaceEmptyState', () => {
  it('offers the agent, a note from a template, and a tile for every kit in its create menu group', async () => {
    const onCreateBoard = vi.fn()
    const onCreateDocument = vi.fn()
    const onOpenAgent = vi.fn()
    const { container, unmount } = await renderEmptyState({
      onCreateDocument,
      onOpenAgent,
      kitCreations: [
        { id: 'note', label: 'createMenu.format.note', kit: 'note', group: 'office', extension: 'md', onCreate: vi.fn() },
        { id: 'board', label: 'createMenu.format.board', kit: 'board', group: 'office', extension: 'kboard', onCreate: onCreateBoard },
        { id: 'doc', label: 'createMenu.format.doc', kit: 'doc', group: 'office', extension: 'docx', onCreate: vi.fn() },
        { id: 'photo', label: 'createMenu.format.photo', kit: 'photo', group: 'design', extension: 'psd', onCreate: vi.fn() },
        { id: 'film', label: 'createMenu.format.film', kit: 'film', group: 'media', extension: 'kfilm', onCreate: vi.fn() },
        { id: 'scene', label: 'createMenu.format.scene', kit: 'scene', group: 'engineering', extension: 'kscene', onCreate: vi.fn() },
      ],
    })

    expect(container.querySelector('h1')?.textContent).toBe('What will you make?')
    const groups = Array.from(container.querySelectorAll('[role="group"]')).map((group) => ({
      label: group.querySelector('.workspace-empty-state__group-label')?.textContent,
      span: group.getAttribute('data-span'),
      kits: Array.from(group.querySelectorAll('button')).map((button) => ({
        kit: button.querySelector('[data-kit-icon]')?.getAttribute('data-kit-icon'),
        name: button.querySelector('strong')?.textContent,
        format: button.querySelector('.workspace-empty-state__kit-format')?.textContent,
      })),
    }))
    expect(groups).toEqual([
      {
        label: 'Office',
        span: 'full',
        kits: [
          { kit: 'note', name: 'Note', format: '.md' },
          { kit: 'board', name: 'Board', format: '.kboard' },
          { kit: 'doc', name: 'Doc', format: '.docx' },
        ],
      },
      { label: 'Design', span: 'half', kits: [{ kit: 'photo', name: 'Photo', format: '.psd' }] },
      { label: 'Media', span: 'half', kits: [{ kit: 'film', name: 'Film', format: '.kfilm' }] },
      { label: 'Engineering', span: 'half', kits: [{ kit: 'scene', name: 'Scene', format: '.kscene' }] },
    ])
    // Every tile says what the kit makes.
    expect(container.querySelector('[data-testid="workspace-empty-state-create-board"] .workspace-empty-state__kit-summary')?.textContent)
      .toBe(enWorkspace.emptyState.kits.board)

    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="workspace-empty-state-create-board"]')?.click())
    expect(onCreateBoard).toHaveBeenCalledOnce()
    const buttons = Array.from(container.querySelectorAll('button'))
    await act(async () => buttons.find((button) => button.textContent?.includes('Note from a template'))?.click())
    expect(onCreateDocument).toHaveBeenCalledOnce()
    await act(async () => buttons.find((button) => button.textContent?.includes('Ask the agent'))?.click())
    expect(onOpenAgent).toHaveBeenCalledOnce()

    await unmount()
  })

  it('opens Getting Started\'s welcome guide directly when the workspace has it, and offers none otherwise', async () => {
    const onOpenWelcomeGuide = vi.fn()
    const withGuide = await renderEmptyState({ kitCreations: [], onCreateDocument: vi.fn(), onOpenAgent: vi.fn(), onOpenWelcomeGuide })
    const guide = withGuide.container.querySelector<HTMLButtonElement>('[data-testid="workspace-empty-state-welcome-guide"]')
    expect(guide?.tagName).toBe('BUTTON')
    expect(guide?.textContent).toBe('Open the welcome guide')
    await act(async () => guide?.click())
    expect(onOpenWelcomeGuide).toHaveBeenCalledTimes(1)
    await withGuide.unmount()

    const withoutGuide = await renderEmptyState({ kitCreations: [], onCreateDocument: vi.fn(), onOpenAgent: vi.fn() })
    expect(withoutGuide.container.querySelector('[data-testid="workspace-empty-state-welcome-guide"]')).toBeNull()
    await withoutGuide.unmount()
  })

  it('shows no create section when this build has no kit that makes files', async () => {
    const { container, unmount } = await renderEmptyState({ kitCreations: [], onCreateDocument: vi.fn(), onOpenAgent: vi.fn() })
    expect(container.querySelector('.workspace-empty-state__create')).toBeNull()
    expect(container.textContent).toContain('Ask the agent')
    await unmount()
  })

  it('has a line for every kit the create menu lists, in every locale', () => {
    const locales = import.meta.glob<{ default: { emptyState: { kits: Record<string, string> } } }>('@/i18n/locales/*/workspace.json', { eager: true })
    // A kit's create item id is its name (kit.json `creates[0].id`).
    const ids = menu.create.flatMap((group) => group.kits)
    expect(ids).toHaveLength(16)
    expect(Object.keys(locales).length).toBeGreaterThan(1)
    for (const [path, locale] of Object.entries(locales)) {
      for (const id of ids) expect(locale.default.emptyState.kits[id], `${path} emptyState.kits.${id}`).toBeTruthy()
    }
  })
})
