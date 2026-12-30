import { describe, expect, it } from 'vitest'

import { installKitCatalog } from '@/lib/kitCatalog'

import {
  buildPrivateSectionTreeNodes,
  EXPAND_ALL_MAX_ROWS,
  foldersToExpand,
  hasOpenFolder,
  insertWorkspaceTreeDocumentItem,
  renameWorkspaceTreeBranchMetadata,
  replaceWorkspaceTreeDocumentItem,
} from './workspaceTree'
import type { WorkspaceDocumentTreeItem, WorkspaceDocumentFormat } from '@/services/desktop'
import type { WorkspaceTreeMetadata } from './workspacePersistence'

const emptyMetadata: WorkspaceTreeMetadata = { order: {}, icons: {}, collapsed: [], expandedFolders: [] }

function file(path: string, name = path): WorkspaceDocumentTreeItem {
  return { type: 'file', path, name, format: 'md' as never, size: 0, updated_at: '' } as WorkspaceDocumentTreeItem
}

describe('buildPrivateSectionTreeNodes Board files', () => {
  it('lists a .kboard file as a Board, the Board kit opens it', () => {
    const nodes = buildPrivateSectionTreeNodes([{
      type: 'file',
      path: 'Planning.kboard',
      name: 'Planning.kboard',
    }], emptyMetadata)

    expect(nodes).toEqual([
      expect.objectContaining({
        path: 'Planning.kboard',
        title: 'Planning',
        format: 'board',
      }),
    ])
  })
})

describe('buildPrivateSectionTreeNodes files no Kition opens any more', () => {
  it('lists one beside the folder with its name, not as the page that folder belongs to', () => {
    const nodes = buildPrivateSectionTreeNodes([
      { type: 'file', path: 'Brand.ai', name: 'Brand.ai' },
      { type: 'folder', path: 'Brand', name: 'Brand', children: [file('Brand/Notes.md', 'Notes.md')] },
    ], emptyMetadata)

    expect(nodes.map(({ type, path, folderPath }) => ({ type, path, folderPath }))).toEqual([
      expect.objectContaining({ type: 'folder', path: 'Brand' }),
      { type: 'file', path: 'Brand.ai', folderPath: undefined },
    ])
  })
})

describe('insertWorkspaceTreeDocumentItem', () => {
  const doc = (path: string, name: string) => ({
    path,
    name,
    content: '',
    format: 'markdown' as WorkspaceDocumentFormat,
  })

  it('inserts a new file at the root', () => {
    const items = [file('inbox.md')]
    const next = insertWorkspaceTreeDocumentItem(items, doc('Untitled.md', 'Untitled.md'))
    expect(next.map((i) => i.path).sort()).toEqual(['Untitled.md', 'inbox.md'])
    // original array is not mutated
    expect(items).toHaveLength(1)
  })

  it('inserts into the matching parent folder without touching siblings', () => {
    const items: WorkspaceDocumentTreeItem[] = [
      file('inbox.md'),
      { type: 'folder', path: 'outputs', name: 'outputs', children: [file('outputs/a.md', 'a.md')] },
    ]
    const next = insertWorkspaceTreeDocumentItem(items, doc('outputs/b.md', 'b.md'))
    const outputs = next.find((i) => i.path === 'outputs')
    expect(outputs?.children?.map((c) => c.path).sort()).toEqual(['outputs/a.md', 'outputs/b.md'])
    // root-level siblings untouched
    expect(next.find((i) => i.path === 'inbox.md')).toBeTruthy()
  })

  it('inserts into a deeply nested folder', () => {
    const items: WorkspaceDocumentTreeItem[] = [
      {
        type: 'folder',
        path: 'a',
        name: 'a',
        children: [{ type: 'folder', path: 'a/b', name: 'b', children: [] }],
      },
    ]
    const next = insertWorkspaceTreeDocumentItem(items, doc('a/b/c.md', 'c.md'))
    const b = next[0].children?.find((i) => i.path === 'a/b')
    expect(b?.children?.map((c) => c.path)).toEqual(['a/b/c.md'])
  })

  it('replaces an existing entry with the same path (idempotent)', () => {
    const items = [file('outputs/a.md', 'a.md'), file('note.md', 'note.md')]
    const next = insertWorkspaceTreeDocumentItem(items, doc('note.md', 'note.md'))
    expect(next.filter((i) => i.path === 'note.md')).toHaveLength(1)
    expect(next).toHaveLength(2)
  })
})

describe('replaceWorkspaceTreeDocumentItem', () => {
  const document = (path: string, name: string) => ({
    path,
    name,
    content: 'Body',
    format: 'markdown' as WorkspaceDocumentFormat,
    size: 4,
    updated_at: '2026-08-14T00:00:00Z',
  })

  it('replaces the previous path and name after a document rename', () => {
    const items = [file('Untitled note 2.md')]
    const next = replaceWorkspaceTreeDocumentItem(
      items,
      'Untitled note 2.md',
      document('Untitled444 note 2.md', 'Untitled444 note 2.md'),
    )

    expect(next).toEqual([expect.objectContaining({
      path: 'Untitled444 note 2.md',
      name: 'Untitled444 note 2.md',
      size: 4,
    })])
    expect(items[0].path).toBe('Untitled note 2.md')
  })

  it('updates a nested document without disturbing sibling files', () => {
    const items: WorkspaceDocumentTreeItem[] = [
      {
        type: 'folder',
        path: 'notes',
        name: 'notes',
        children: [file('notes/a.md', 'a.md'), file('notes/b.md', 'b.md')],
      },
    ]
    const next = replaceWorkspaceTreeDocumentItem(
      items,
      'notes/a.md',
      document('notes/renamed.md', 'renamed.md'),
    )

    expect(next[0].children?.map((item) => item.path)).toEqual([
      'notes/renamed.md',
      'notes/b.md',
    ])
  })

  it('finalizes an optimistic rename when the tree already has the new path', () => {
    const items = [file('renamed.md', 'renamed.md')]
    const next = replaceWorkspaceTreeDocumentItem(
      items,
      'original.md',
      document('renamed.md', 'renamed.md'),
    )

    expect(next).toEqual([expect.objectContaining({
      path: 'renamed.md',
      name: 'renamed.md',
      size: 4,
      updated_at: '2026-08-14T00:00:00Z',
    })])
  })
})

describe('renameWorkspaceTreeBranchMetadata', () => {
  const renamedDocument = {
    path: 'aardvark.md',
    name: 'aardvark.md',
    content: 'Renamed',
    format: 'markdown' as WorkspaceDocumentFormat,
    size: 7,
    updated_at: '2026-08-15T00:00:00Z',
  }

  it('keeps a renamed document at its current visible sibling position', () => {
    const items = [file('alpha.md'), file('middle.md'), file('zulu.md')]
    const initialNodes = buildPrivateSectionTreeNodes(items, emptyMetadata)
    const middleNode = initialNodes.find((node) => node.path === 'middle.md')!
    const metadata = renameWorkspaceTreeBranchMetadata(
      emptyMetadata,
      initialNodes,
      middleNode,
      renamedDocument.path,
    )
    const renamedItems = replaceWorkspaceTreeDocumentItem(items, middleNode.path, renamedDocument)
    const nextNodes = buildPrivateSectionTreeNodes(renamedItems, metadata)

    expect(nextNodes.map((node) => node.path)).toEqual([
      'alpha.md',
      'aardvark.md',
      'zulu.md',
    ])
    expect(metadata.order['']).toEqual(['alpha.md', 'aardvark.md', 'zulu.md'])
  })

  it('preserves an existing custom sibling order while replacing the renamed path', () => {
    const metadata: WorkspaceTreeMetadata = {
      ...emptyMetadata,
      order: { '': ['zulu.md', 'middle.md', 'alpha.md'] },
    }
    const items = [file('alpha.md'), file('middle.md'), file('zulu.md')]
    const initialNodes = buildPrivateSectionTreeNodes(items, metadata)
    const middleNode = initialNodes.find((node) => node.path === 'middle.md')!
    const nextMetadata = renameWorkspaceTreeBranchMetadata(
      metadata,
      initialNodes,
      middleNode,
      renamedDocument.path,
    )

    expect(nextMetadata.order['']).toEqual(['zulu.md', 'aardvark.md', 'alpha.md'])
  })
})

describe('foldersToExpand', () => {
  const folder = (path: string, children: WorkspaceDocumentTreeItem[]): WorkspaceDocumentTreeItem =>
    ({ type: 'folder', path, name: path.split('/').pop()!, children } as WorkspaceDocumentTreeItem)
  const files = (parent: string, count: number) =>
    Array.from({ length: count }, (_, index) => file(`${parent}/${index}.md`, `${index}.md`))
  const nodesOf = (items: WorkspaceDocumentTreeItem[]) => buildPrivateSectionTreeNodes(items, emptyMetadata)

  it('names every folder at every depth, also one a note took its child pages from', () => {
    const nodes = nodesOf([
      folder('a', [folder('a/b', [folder('a/b/c', [file('a/b/c/x.md', 'x.md')])])]),
      file('Trip.md'),
      folder('Trip', [file('Trip/Packing.md', 'Packing.md')]),
      folder('empty', []),
    ])
    expect(foldersToExpand(nodes)).toEqual({ folders: ['a', 'empty', 'Trip', 'a/b', 'a/b/c'], complete: true })
    expect(hasOpenFolder(nodes, new Set(['Trip']))).toBe(true)
    expect(hasOpenFolder(nodes, new Set(['a/b']))).toBe(false)
  })

  it('opens the upper levels first and stops at the rows the tree can show', () => {
    // Two folders of 40 files and one of 500 that does not fit; the small one after it still opens.
    const nodes = nodesOf([
      folder('a', [...files('a', 40), folder('a/deep', files('a/deep', 40))]),
      folder('big', files('big', 500)),
      folder('small', files('small', 5)),
    ])
    expect(foldersToExpand(nodes, 100)).toEqual({ folders: ['a', 'small', 'a/deep'], complete: false })
  })

  it('keeps a workspace of a hundred thousand files within the limit', () => {
    const nodes = nodesOf(Array.from({ length: 1_000 }, (_, index) => folder(`f${index}`, files(`f${index}`, 100))))
    const { folders, complete } = foldersToExpand(nodes)
    expect(complete).toBe(false)
    expect(nodes.length + folders.length * 100).toBeLessThanOrEqual(EXPAND_ALL_MAX_ROWS)
  })

  it('leaves a file closed that its kit would have to read', () => {
    installKitCatalog([{
      id: 'kit.ink', name: 'Ink', engine: { module: 'ink_engine', class: 'InkFile' },
      formats: [{ id: 'ink', extensions: ['kink'], role: 'edit' }], outline: { command: 'ink.outline.get' },
    } as never])
    const nodes = nodesOf([file('Plan.kink'), folder('Plan', [file('Plan/Notes.md', 'Notes.md')]), folder('a', [])])
    expect(foldersToExpand(nodes)).toEqual({ folders: ['a'], complete: true })
  })
})
