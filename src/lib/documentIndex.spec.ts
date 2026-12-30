// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'

import { DELETED_KEPT_MS, duplicateDocumentIdentity, forgetDocument, pruneDocumentStore, renameDocument } from './documentIndex'

const NOW = 1_800_000_000_000
const DAY = 24 * 60 * 60 * 1000

/** A desktop shell whose workspace tree lists `listed`, where `present` exist besides, with the index `entries`. */
function desktop({ listed, present = [], entries }: { listed: string[]; present?: string[]; entries: Record<string, string> }) {
  const state = { entries: { ...entries }, version: 'i0', deleted: [] as string[], asked: [] as string[][] }
  window.kitionDesktop = {
    ListWorkspaceDocuments: async () => ({ root_path: '/ws', items: listed.map((path) => ({ type: 'file', path, name: path })) }),
    ReadDocumentIndex: async () => ({ entries: { ...state.entries }, version: state.version }),
    WriteDocumentIndex: async (request: { entries: Record<string, string>; expected_version: string | null }) => {
      if (request.expected_version !== state.version) throw new Error('DOCUMENT_INDEX_CONFLICT')
      state.entries = { ...request.entries }
      state.version = `${state.version}+`
      return { version: state.version }
    },
    DocumentPathsExist: async ({ paths }: { paths: string[] }) => {
      state.asked.push(paths)
      return { existing: paths.filter((path) => present.includes(path)) }
    },
    DeleteDocumentStore: async ({ file_id }: { file_id: string }) => {
      state.deleted.push(file_id)
      return null
    },
  } as unknown as typeof window.kitionDesktop
  return state
}

afterEach(() => {
  delete (window as { kitionDesktop?: unknown }).kitionDesktop
  vi.restoreAllMocks()
})

describe('pruning the document store when a workspace opens', () => {
  it('keeps the documents of files the tree does not list but that are there: hidden, links, other formats', async () => {
    vi.spyOn(Date, 'now').mockReturnValue(NOW)
    const state = desktop({
      listed: ['a.md'],
      present: ['.notes/b.md', 'link.md', 'data.bin'],
      entries: { 'a.md': 'd-a', '.notes/b.md': 'd-b', 'link.md': 'd-l', 'data.bin': 'd-d', 'gone.md': 'd-g' },
    })
    await pruneDocumentStore()
    expect(state.asked).toEqual([['.notes/b.md', 'link.md', 'data.bin', 'gone.md']])
    expect(state.entries).toEqual({
      'a.md': 'd-a',
      '.notes/b.md': 'd-b',
      'link.md': 'd-l',
      'data.bin': 'd-d',
      [`.kition/data/deleted/d-g/${NOW}`]: 'd-g',
    })
    expect(state.deleted).toEqual([])
  })

  it('keeps the data of a document whose file went for 30 days, however often the workspace opens', async () => {
    const now = vi.spyOn(Date, 'now').mockReturnValue(NOW)
    const state = desktop({
      listed: ['a.md'],
      entries: {
        'a.md': 'd-a',
        [`.kition/data/deleted/d-old/${NOW - DELETED_KEPT_MS - 1}`]: 'd-old',
        [`.kition/data/deleted/d-new/${NOW - DAY}`]: 'd-new',
        // As the migration from an older Kition leaves it: no time, counted from now.
        '.kition/data/deleted/d-moved': 'd-moved',
      },
    })
    await pruneDocumentStore()
    await pruneDocumentStore()
    await pruneDocumentStore()
    expect(state.entries).toEqual({
      'a.md': 'd-a',
      [`.kition/data/deleted/d-new/${NOW - DAY}`]: 'd-new',
      [`.kition/data/deleted/d-moved/${NOW}`]: 'd-moved',
    })
    expect(state.deleted).toEqual(['d-old'])
    // Past its 30 days, the next prune deletes it.
    now.mockReturnValue(NOW + DELETED_KEPT_MS)
    await pruneDocumentStore()
    expect(state.entries).toEqual({ 'a.md': 'd-a', [`.kition/data/deleted/d-moved/${NOW}`]: 'd-moved' })
    expect(state.deleted).toEqual(['d-old', 'd-new'])
  })
})

describe('copying a file', () => {
  it('gives the copy an id of its own, so its content does not bring back a deleted document', async () => {
    const deletedPath = `.kition/data/deleted/d-gone/${NOW}`
    const state = desktop({ listed: ['a.md', 'a copy.md'], entries: { 'a.md': 'd-a', [deletedPath]: 'd-gone' } })
    await duplicateDocumentIdentity('a.md', 'a copy.md')
    const { 'a copy.md': copy, ...others } = state.entries
    expect(copy).toMatch(/^[0-9a-f-]{36}$/)
    expect(others).toEqual({ 'a.md': 'd-a', [deletedPath]: 'd-gone' })
    expect(state.deleted).toEqual([])
  })

  it('forgets the document an entry left at the path of the copy named', async () => {
    const state = desktop({ listed: ['a.md'], entries: { 'a.md': 'd-a', 'a copy.md': 'd-stale' } })
    await duplicateDocumentIdentity('a.md', 'a copy.md')
    expect(state.entries['a copy.md']).not.toBe('d-stale')
    expect(state.deleted).toEqual(['d-stale'])
  })

  it('does so for a document whose file went away outside Kition too', async () => {
    const state = desktop({ listed: ['a.md'], present: ['a.md'], entries: { 'a.md': 'd-a', 'moved.md': 'd-moved' } })
    await duplicateDocumentIdentity('a.md', 'a copy.md')
    expect(Object.keys(state.entries)).toEqual(['a.md', 'moved.md', 'a copy.md'])
  })

  it('leaves the copy without an entry while every document has its file', async () => {
    const state = desktop({ listed: ['a.md'], present: ['a.md'], entries: { 'a.md': 'd-a' } })
    await duplicateDocumentIdentity('a.md', 'a copy.md')
    expect(state.version).toBe('i0')
  })
})

describe('a file no Kition opens any more, beside a folder with its name', () => {
  const entries = { 'Brand.ai': 'd-file', 'Brand/Notes.md': 'd-notes' }

  it('is renamed alone: the folder is not its child pages', async () => {
    const state = desktop({ listed: ['Brand.ai', 'Brand/Notes.md'], entries })
    await renameDocument('Brand.ai', 'Logo.ai')
    expect(state.entries).toEqual({ 'Logo.ai': 'd-file', 'Brand/Notes.md': 'd-notes' })
  })

  it('is deleted alone: the documents in the folder keep theirs', async () => {
    vi.spyOn(Date, 'now').mockReturnValue(NOW)
    const state = desktop({ listed: ['Brand.ai', 'Brand/Notes.md'], entries })
    await forgetDocument('Brand.ai')
    expect(state.entries).toEqual({ [`.kition/data/deleted/d-file/${NOW}`]: 'd-file', 'Brand/Notes.md': 'd-notes' })
  })
})
