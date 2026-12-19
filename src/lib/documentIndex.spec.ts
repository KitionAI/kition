// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'

import { DELETED_KEPT_MS, pruneDocumentStore } from './documentIndex'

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
