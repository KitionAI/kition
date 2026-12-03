import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { WorkspaceTreeNode } from '@/features/workspace/lib/workspace'

import { useKitFileActions, useNewDocumentRequest } from './useKitFileActions'

function treeNode(path: string, extra: Partial<WorkspaceTreeNode> = {}) {
  const name = path.split('/').pop() ?? path
  return { path, name, title: name.replace(/\.[^.]+$/, ''), type: 'file', format: 'kslide', parentPath: path.includes('/') ? path.slice(0, path.lastIndexOf('/')) : '', children: [], ...extra } as unknown as WorkspaceTreeNode
}

let container: HTMLDivElement
let root: Root | null = null

beforeEach(() => {
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container.remove()
})

describe('useNewDocumentRequest', () => {
  let request: ReturnType<typeof useNewDocumentRequest> | null = null
  function Probe({ menuOpen }: { menuOpen: boolean }) {
    request = useNewDocumentRequest(menuOpen)
    return null
  }
  const render = (menuOpen: boolean) => act(async () => { root!.render(createElement(Probe, { menuOpen })) })

  it('answers done when the person chose an item of the create menu', async () => {
    await render(false)
    const open = vi.fn()
    let answer: Promise<boolean> | null = null
    act(() => { answer = request!.request(open) })
    expect(open).toHaveBeenCalledOnce()
    await render(true)
    request!.chosen()
    await render(false)
    await expect(answer).resolves.toBe(true)
  })

  it('answers not done when the person dismissed the create menu', async () => {
    await render(false)
    let answer: Promise<boolean> | null = null
    act(() => { answer = request!.request(() => undefined) })
    await render(true)
    await render(false)
    await expect(answer).resolves.toBe(false)
  })
})

describe('useKitFileActions', () => {
  const deck = treeNode('Talks/Deck.kslide')
  const archive = treeNode('Archive', { type: 'folder' } as Partial<WorkspaceTreeNode>)
  const talks = treeNode('Talks', { type: 'folder' } as Partial<WorkspaceTreeNode>)
  let hook: ReturnType<typeof useKitFileActions> | null = null
  const flows = {
    newDocument: vi.fn(async () => true),
    rename: vi.fn(async (_node: WorkspaceTreeNode, title: string) => `Talks/${title}.kslide`),
    move: vi.fn(async () => true),
    remove: vi.fn(async () => true),
  }
  function Probe() {
    hook = useKitFileActions({ nodes: [talks, deck, archive], moveTargets: [talks, archive], ...flows })
    return null
  }

  it('asks for the new name in a dialog, prefilled with the kit\'s suggestion, then renames through the tree', async () => {
    await act(async () => { root!.render(createElement(Probe)) })
    let answer: Promise<string | null> | undefined
    await act(async () => { answer = hook!.actionsFor(deck.path).rename!('Keynote') })
    expect(hook!.renaming).toEqual({ node: deck, value: 'Keynote' })
    await act(async () => hook!.setRenameValue('Launch'))
    await act(async () => hook!.finishRename(hook!.renaming!.value))
    await expect(answer).resolves.toBe('Launch.kslide')
    expect(flows.rename).toHaveBeenCalledWith(deck, 'Launch')
    expect(hook!.renaming).toBeNull()
  })

  it('renames nothing when the dialog is cancelled', async () => {
    flows.rename.mockClear()
    await act(async () => { root!.render(createElement(Probe)) })
    let answer: Promise<string | null> | undefined
    await act(async () => { answer = hook!.actionsFor(deck.path).rename!() })
    expect(hook!.renaming?.value).toBe('Deck')
    await act(async () => hook!.finishRename(null))
    await expect(answer).resolves.toBeNull()
    expect(flows.rename).not.toHaveBeenCalled()
  })

  it('offers the tree\'s Move to destinations and moves to the chosen one', async () => {
    await act(async () => { root!.render(createElement(Probe)) })
    let answer: Promise<boolean> | undefined
    await act(async () => { answer = hook!.actionsFor(deck.path).move!() })
    // Not its own folder: the tree's Move to leaves out the parent.
    expect(hook!.moving?.destinations).toEqual([archive])
    await act(async () => hook!.finishMove({ target: archive }))
    await expect(answer).resolves.toBe(true)
    expect(flows.move).toHaveBeenCalledWith(deck, archive)
  })

  it('does not offer Show in Finder outside the desktop app', async () => {
    await act(async () => { root!.render(createElement(Probe)) })
    expect(hook!.actionsFor(deck.path).reveal).toBeUndefined()
  })
})
