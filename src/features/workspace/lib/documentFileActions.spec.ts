import { describe, expect, it, vi } from 'vitest'

import { documentFileActions, type DocumentFileFlows } from './documentFileActions'
import type { WorkspaceTreeNode } from './workspace'

function treeNode(path: string, extra: Partial<WorkspaceTreeNode> = {}) {
  const name = path.split('/').pop() ?? path
  return { path, name, title: name.replace(/\.[^.]+$/, ''), type: 'file', format: 'kslide', parentPath: path.includes('/') ? path.slice(0, path.lastIndexOf('/')) : '', children: [], ...extra } as unknown as WorkspaceTreeNode
}

const deck = treeNode('Talks/Deck.kslide')
const archive = treeNode('Archive', { type: 'folder' } as Partial<WorkspaceTreeNode>)

function flows(overrides: Partial<DocumentFileFlows> = {}): DocumentFileFlows {
  return {
    node: (path) => (path === deck.path ? deck : undefined),
    newDocument: vi.fn(async () => true),
    askName: vi.fn(async () => 'Keynote'),
    rename: vi.fn(async () => 'Talks/Keynote.kslide'),
    askFolder: vi.fn(async () => ({ target: archive })),
    move: vi.fn(async () => true),
    remove: vi.fn(async () => true),
    reveal: vi.fn(async () => ''),
    ...overrides,
  }
}

describe('documentFileActions', () => {
  it('renames through the tree\'s rename after asking, with the kit\'s name as the suggestion', async () => {
    const workspace = flows()
    await expect(documentFileActions(deck.path, workspace).rename!('Keynote')).resolves.toBe('Keynote.kslide')
    expect(workspace.askName).toHaveBeenCalledWith(deck, 'Keynote')
    expect(workspace.rename).toHaveBeenCalledWith(deck, 'Keynote')
  })

  it('renames nothing when the person cancels or the tree refuses', async () => {
    const cancelled = flows({ askName: vi.fn(async () => null) })
    await expect(documentFileActions(deck.path, cancelled).rename!()).resolves.toBeNull()
    expect(cancelled.rename).not.toHaveBeenCalled()
    const refused = flows({ rename: vi.fn(async () => null) })
    await expect(documentFileActions(deck.path, refused).rename!()).resolves.toBeNull()
  })

  it('moves to the folder the person chose, through the tree\'s Move to', async () => {
    const workspace = flows()
    await expect(documentFileActions(deck.path, workspace).move!()).resolves.toBe(true)
    expect(workspace.askFolder).toHaveBeenCalledWith(deck)
    expect(workspace.move).toHaveBeenCalledWith(deck, archive)
    const toRoot = flows({ askFolder: vi.fn(async () => ({ target: null })) })
    await documentFileActions(deck.path, toRoot).move!()
    expect(toRoot.move).toHaveBeenCalledWith(deck, null)
  })

  it('moves nothing when the person cancels the folder choice', async () => {
    const workspace = flows({ askFolder: vi.fn(async () => null) })
    await expect(documentFileActions(deck.path, workspace).move!()).resolves.toBe(false)
    expect(workspace.move).not.toHaveBeenCalled()
  })

  it('deletes through the tree\'s Delete, which asks first, and answers what it did', async () => {
    const workspace = flows()
    await expect(documentFileActions(deck.path, workspace).delete!()).resolves.toBe(true)
    expect(workspace.remove).toHaveBeenCalledWith(deck)
    const declined = flows({ remove: vi.fn(async () => false) })
    await expect(documentFileActions(deck.path, declined).delete!()).resolves.toBe(false)
  })

  it('shows the document in the file manager only where the desktop app can', async () => {
    const workspace = flows()
    await expect(documentFileActions(deck.path, workspace).reveal!()).resolves.toBe(true)
    expect(workspace.reveal).toHaveBeenCalledWith(deck.path)
    expect(documentFileActions(deck.path, flows({ reveal: undefined })).reveal).toBeUndefined()
  })

  it('starts the sidebar\'s New and answers whether the person chose something', async () => {
    const workspace = flows({ newDocument: vi.fn(async () => false) })
    await expect(documentFileActions(deck.path, workspace).newDocument!()).resolves.toBe(false)
    expect(workspace.newDocument).toHaveBeenCalledOnce()
  })

  it('does nothing for a document the tree does not list', async () => {
    const workspace = flows({ node: () => undefined })
    const actions = documentFileActions(deck.path, workspace)
    await expect(actions.rename!()).resolves.toBeNull()
    await expect(actions.move!()).resolves.toBe(false)
    await expect(actions.delete!()).resolves.toBe(false)
    await expect(actions.reveal!()).resolves.toBe(false)
    expect(workspace.askName).not.toHaveBeenCalled()
    expect(workspace.askFolder).not.toHaveBeenCalled()
    expect(workspace.remove).not.toHaveBeenCalled()
    expect(workspace.reveal).not.toHaveBeenCalled()
  })

  it('shows the document\'s version history for the kit\'s File > Version History, where the workspace offers it', async () => {
    const history = vi.fn(() => true)
    await expect(documentFileActions(deck.path, flows({ history })).history!()).resolves.toBe(true)
    expect(history).toHaveBeenCalledWith(deck.path)
    const none = vi.fn(() => false)
    await expect(documentFileActions(deck.path, flows({ history: none })).history!()).resolves.toBe(false)
    const unlisted = vi.fn(() => true)
    await expect(documentFileActions(deck.path, flows({ node: () => undefined, history: unlisted })).history!()).resolves.toBe(false)
    expect(unlisted).not.toHaveBeenCalled()
    expect(documentFileActions(deck.path, flows()).history).toBeUndefined()
  })

  it('does nothing for a part of a file\'s outline', async () => {
    const workspace = flows({ node: () => treeNode(deck.path, { virtual: true } as Partial<WorkspaceTreeNode>) })
    await expect(documentFileActions(deck.path, workspace).delete!()).resolves.toBe(false)
    expect(workspace.remove).not.toHaveBeenCalled()
  })
})
