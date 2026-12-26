// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { createHmac } from 'node:crypto'

import { i18nReady } from '@/i18n'
import { renameDocument } from '@/lib/documentIndex'
import { forgetSessionDocumentData, readDocumentIndex } from '@/services/desktop'
import { setRuntimeTokenForTests } from '@/services/runtimeAuth'
import { KITION_KIT_HOST, readKitFile, readKitKdmState, stampKitFile, writeKitKdmState, type HeldDocumentData, type KitKdmStateRead } from './kitionHost'

const bytes = (...values: number[]) => new Uint8Array(values).buffer

/** The KDM state a read answered, not the comments part alone. */
const held = (read: KitKdmStateRead | null) => (read && 'snapshot' in read ? read : null)

afterEach(() => {
  forgetSessionDocumentData()
  vi.unstubAllGlobals()
})

describe('the files kits read in Kition (rule LR2)', () => {
  it("reads kits' files and lends their engines the workspace through the kit file service, never Kition's own", async () => {
    const fetched: Array<{ url: string; method: string }> = []
    vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
      fetched.push({ url, method: init?.method ?? 'GET' })
      return new Response('abc', { headers: { etag: '"1"' } })
    })
    await expect(readKitFile('Clips/intro.mp4')).resolves.toMatchObject({ stamp: '"1"' })
    await expect(stampKitFile('Shared/a b.png')).resolves.toBe('"1"')
    expect(fetched).toEqual([
      { url: '/kit-files/Clips/intro.mp4', method: 'GET' },
      { url: '/kit-files/Shared/a%20b.png', method: 'HEAD' },
    ])
    // Engines read lent files under this root; the runtime refuses hidden paths and `.kition/` there.
    expect(KITION_KIT_HOST.lend?.('Shared/Poster.psd')).toEqual({ root: new URL('/kit-files/', window.location.href).href, folder: 'Shared' })
    // Kition itself still reads its own files, and the document a kit opens, through the workspace file service.
    await KITION_KIT_HOST.read('Shared/Poster.psd')
    expect(fetched.at(-1)).toEqual({ url: '/workspace-files/Shared/Poster.psd', method: 'GET' })
  })
})

describe('a document whose name begins or ends with a space', () => {
  it('is refused with the reason, before a save could reach the file without it', async () => {
    await i18nReady
    const fetched = vi.fn(async () => new Response('abc', { headers: { etag: '"1"' } }))
    vi.stubGlobal('fetch', fetched)
    await expect(KITION_KIT_HOST.read('Plan.md ')).rejects.toThrow('begins or ends with a space')
    expect(fetched).not.toHaveBeenCalled()
    await expect(KITION_KIT_HOST.read('Notes/My plan.md')).resolves.toMatchObject({ stamp: '"1"' })
  })
})

describe("the URLs a kit is given in the desktop app (kit frame isolation, phase 1)", () => {
  afterEach(() => {
    setRuntimeTokenForTests('')
    delete (window as { kitionDesktop?: unknown }).kitionDesktop
  })

  it.each(['Untitled table 2.ktable', 'Untitled board 3.kboard'])('authenticates reads and stamps of %s with a valid file signature', async (path) => {
    window.kitionDesktop = { shell: 'tauri', backendOrigin: 'http://127.0.0.1:18101' } as typeof window.kitionDesktop
    const token = 'k'.repeat(64)
    setRuntimeTokenForTests(token)
    const methods: string[] = []
    vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
      methods.push(init?.method ?? 'GET')
      const parsed = new URL(url)
      const match = /^\/_signed\/(\d+)\.(\d+)\.([0-9a-f]+)(\/.*)$/.exec(parsed.pathname)
      if (!match) return new Response(null, { status: 401 })
      const [, expires, length, signature, target] = match
      const expected = createHmac('sha256', token).update(`${expires}\n${target.slice(0, Number(length))}`).digest('hex')
      const valid = signature === expected && Number(expires) > Date.now() / 1000 && target === `/workspace-files/${encodeURIComponent(path)}`
      return new Response(null, { status: valid ? 200 : 401, headers: { etag: '"created"' } })
    })
    await expect(KITION_KIT_HOST.read(path)).resolves.toMatchObject({ stamp: '"created"' })
    await expect(KITION_KIT_HOST.stamp(path)).resolves.toBe('"created"')
    expect(methods).toEqual(['GET', 'HEAD'])
  })

  it('lends a root signed for the kit file service only, never the API token', () => {
    window.kitionDesktop = { shell: 'tauri', backendOrigin: 'http://127.0.0.1:18101' } as typeof window.kitionDesktop
    setRuntimeTokenForTests('launch-token')
    const lent = KITION_KIT_HOST.lend?.('Shared/Poster.psd')
    expect(lent?.folder).toBe('Shared')
    expect(lent?.root).toMatch(/^http:\/\/127\.0\.0\.1:18101\/_signed\/\d+\.11\.[0-9a-f]{64}\/kit-files\/$/)
    expect(lent?.root).not.toContain('launch-token')
  })
})

describe('kit KDM states in Kition', () => {
  it('keeps a kit KDM state under the file’s identity, through renames', async () => {
    await expect(readKitKdmState('art/a.psd', 'kit.photo')).resolves.toBeNull()
    await writeKitKdmState('art/a.psd', 'kit.photo', { snapshot: bytes(1, 2), blobs: bytes(3), fileStamp: 'v1', version: bytes(1) })
    const fileId = (await readDocumentIndex()).entries['art/a.psd']
    expect(fileId).toBeTruthy()

    const read = held(await readKitKdmState('art/a.psd', 'kit.photo'))
    expect(read?.fileStamp).toBe('v1')
    expect(Array.from(new Uint8Array(read!.snapshot))).toEqual([1, 2])
    expect(Array.from(new Uint8Array(read!.blobs))).toEqual([3])
    // Another kit's editor never takes it.
    await expect(readKitKdmState('art/a.psd', 'kit.layout')).resolves.toBeNull()

    // A later save replaces it under the same identity; a rename keeps it.
    await writeKitKdmState('art/a.psd', 'kit.photo', { snapshot: bytes(9), blobs: bytes(), fileStamp: 'v2', version: bytes(2) })
    expect((await readDocumentIndex()).entries['art/a.psd']).toBe(fileId)
    await renameDocument('art/a.psd', 'art/b.psd')
    await expect(readKitKdmState('art/a.psd', 'kit.photo')).resolves.toBeNull()
    const renamed = held(await readKitKdmState('art/b.psd', 'kit.photo'))
    expect(renamed?.fileStamp).toBe('v2')
    expect(Array.from(new Uint8Array(renamed!.snapshot))).toEqual([9])
  })

  it('takes no other kit’s entry for a kit KDM state', async () => {
    const { writeDocumentStore, writeDocumentIndex } = await import('@/services/desktop')
    await writeDocumentIndex({ 'notes/a.md': 'doc-1' }, null)
    await writeDocumentStore('doc-1', {
      meta: { fileId: 'doc-1', kit: 'kit.note', path: 'notes/a.md', fileStamp: 'v1' },
      snapshot: new Uint8Array([1]),
      version: '',
    })
    await expect(readKitKdmState('notes/a.md', 'kit.photo')).resolves.toBeNull()
  })
})

describe('the comments part kept with the KDM state (Kit UI protocol UI-R8)', () => {
  const comments = {
    format: 'kition-comments/1' as const,
    role: 'home' as const,
    file: { sha256: 'a'.repeat(64) },
    threads: [{ id: 'thread:t1', anchor: { page: 'p1' }, resolved: false, comments: [{ id: 'comment:c1', author: 'u1', body: 'Why?' }] }],
  }
  const kdmState = (n: number) => ({ snapshot: bytes(n), blobs: bytes(), fileStamp: `v${n}`, version: bytes(n) })

  it('answers the part stored with the state, and deletes it with a write that has none', async () => {
    await writeKitKdmState('notes/a.md', 'kit.note', { ...kdmState(1), comments })
    expect((await readKitKdmState('notes/a.md', 'kit.note'))?.comments).toEqual(comments)
    // A commenter's write carries the part like a save does.
    const replied = { ...comments, threads: [{ ...comments.threads[0], comments: [...comments.threads[0].comments, { id: 'comment:c2', author: 'u2', body: 'Because.' }] }] }
    await writeKitKdmState('notes/a.md', 'kit.note', { ...kdmState(2), comments: replied })
    expect((await readKitKdmState('notes/a.md', 'kit.note'))?.comments).toEqual(replied)
    await writeKitKdmState('notes/a.md', 'kit.note', { ...kdmState(3), comments: null })
    const read = held(await readKitKdmState('notes/a.md', 'kit.note'))
    expect(read?.fileStamp).toBe('v3')
    expect(read).not.toHaveProperty('comments')
  })

  it('hands over the part alone when the stored state is another kit’s or has no blobs, and keeps it on a write that leaves it out', async () => {
    const { writeDocumentStore, writeDocumentIndex } = await import('@/services/desktop')
    await writeKitKdmState('notes/a.md', 'kit.note', { ...kdmState(1), comments })
    // Another kit opens the document: no KDM state it can take, but the comments come along.
    await expect(readKitKdmState('notes/a.md', 'kit.doc')).resolves.toEqual({ comments })
    // Its first save did not read a part: the stored one stays; `null` still deletes it.
    await writeKitKdmState('notes/a.md', 'kit.doc', kdmState(2))
    expect(held(await readKitKdmState('notes/a.md', 'kit.doc'))?.comments).toEqual(comments)
    await writeKitKdmState('notes/a.md', 'kit.doc', { ...kdmState(3), comments: null })
    await expect(readKitKdmState('notes/a.md', 'kit.note')).resolves.toBeNull()
    // A stored state without blobs (another writer's) still answers its part.
    const index = await readDocumentIndex()
    await writeDocumentIndex({ ...index.entries, 'notes/b.md': 'doc-b' }, index.version)
    await writeDocumentStore('doc-b', { meta: { fileId: 'doc-b', kit: 'kit.note', path: 'notes/b.md', fileStamp: 'v1' }, snapshot: new Uint8Array([1]), version: '', comments })
    await expect(readKitKdmState('notes/b.md', 'kit.note')).resolves.toEqual({ comments })
  })

  it('refuses a part that does not check, storing nothing, and never reads a damaged one as none', async () => {
    await writeKitKdmState('notes/a.md', 'kit.note', { ...kdmState(1), comments })
    const notAPart = { ...comments, format: 'kition-comments/2' } as unknown as typeof comments
    await expect(writeKitKdmState('notes/a.md', 'kit.note', { ...kdmState(2), comments: notAPart })).rejects.toThrow(/kition-comments\/1/)
    const read = held(await readKitKdmState('notes/a.md', 'kit.note'))
    expect([read?.fileStamp, read?.comments]).toEqual(['v1', comments])

    // The desktop shell answers a stored part that does not check: the read fails.
    window.kitionDesktop = {
      ReadDocumentIndex: async () => ({ entries: { 'notes/a.md': 'doc-1' }, version: 'i1' }),
      ReadDocumentStore: async () => ({
        meta: { fileId: 'doc-1', kit: 'kit.note', path: 'notes/a.md', fileStamp: 'v1' },
        snapshot_base64: 'AQ==',
        version: '',
        blobs_base64: '',
        comments_json: '{"format":"kition-comments/1"}',
      }),
    } as unknown as typeof window.kitionDesktop
    try {
      await expect(readKitKdmState('notes/a.md', 'kit.note')).rejects.toThrow(/DOCUMENT_STORE_DAMAGED/)
    } finally {
      delete (window as { kitionDesktop?: unknown }).kitionDesktop
    }
  })

  it('hands over the part alone when the stored state does not read (standard D5), and fails when the part does not either', async () => {
    const damaged = new Error('DOCUMENT_STORE_DAMAGED: the stored data of doc-1: the state is missing; it is left as it is')
    const ReadDocumentComments = vi.fn(async () => ({ comments_json: JSON.stringify(comments) as string | null }))
    window.kitionDesktop = {
      ReadDocumentIndex: async () => ({ entries: { 'notes/a.md': 'doc-1' }, version: 'i1' }),
      ReadDocumentStore: async () => {
        throw damaged
      },
      ReadDocumentComments,
    } as unknown as typeof window.kitionDesktop
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
    try {
      await expect(readKitKdmState('notes/a.md', 'kit.note')).resolves.toEqual({ comments })
      expect(ReadDocumentComments).toHaveBeenCalledWith({ file_id: 'doc-1' })
      // No part kept: the damage is the answer, never "no data".
      ReadDocumentComments.mockResolvedValueOnce({ comments_json: null })
      await expect(readKitKdmState('notes/a.md', 'kit.note')).rejects.toThrow(/DOCUMENT_STORE_DAMAGED/)
      ReadDocumentComments.mockResolvedValueOnce({ comments_json: '{"format":"kition-comments/1"}' })
      await expect(readKitKdmState('notes/a.md', 'kit.note')).rejects.toThrow(/DOCUMENT_STORE_DAMAGED/)
    } finally {
      warn.mockRestore()
      delete (window as { kitionDesktop?: unknown }).kitionDesktop
    }
  })

  it('hands over a comments part stored alone when no KDM state is stored (standard D5), and keeps it on the first state write that leaves it out', async () => {
    const ReadDocumentComments = vi.fn(async () => ({ comments_json: JSON.stringify(comments) as string | null }))
    const WriteDocumentStore = vi.fn(async (_request: Record<string, unknown>) => ({ version: '' }))
    window.kitionDesktop = {
      ReadDocumentIndex: async () => ({ entries: { 'notes/a.md': 'doc-1' }, version: 'i1' }),
      ReadDocumentStore: async () => null,
      ReadDocumentComments,
      WriteDocumentStore,
    } as unknown as typeof window.kitionDesktop
    try {
      await expect(readKitKdmState('notes/a.md', 'kit.note')).resolves.toEqual({ comments })
      expect(ReadDocumentComments).toHaveBeenCalledWith({ file_id: 'doc-1' })
      await writeKitKdmState('notes/a.md', 'kit.note', kdmState(1))
      expect(JSON.parse(String(WriteDocumentStore.mock.calls[0]?.[0].comments_json))).toEqual(comments)
      // Neither a state nor a part: nothing to hand over.
      ReadDocumentComments.mockResolvedValueOnce({ comments_json: null })
      await expect(readKitKdmState('notes/a.md', 'kit.note')).resolves.toBeNull()
    } finally {
      delete (window as { kitionDesktop?: unknown }).kitionDesktop
    }
  })
})

describe('files renamed or moved outside Kition', () => {
  afterEach(() => {
    delete (window as { kitionDesktop?: unknown }).kitionDesktop
  })

  it('asks the desktop shell to recognise a path the index does not name, and opens the document it answers', async () => {
    const RecognizeDocument = vi.fn(async () => ({ file_id: 'doc-1' }))
    const ReadDocumentStore = vi.fn(async () => ({ meta: { fileId: 'doc-1', kit: 'kit.note', path: 'old.md', fileStamp: 'v1' }, snapshot_base64: 'AQ==', version: '', blobs_base64: '' }))
    window.kitionDesktop = {
      ReadDocumentIndex: async () => ({ entries: {}, version: 'i1' }),
      RecognizeDocument,
      ReadDocumentStore,
    } as unknown as typeof window.kitionDesktop
    const read = held(await readKitKdmState('new.md', 'kit.note'))
    expect(RecognizeDocument).toHaveBeenCalledWith({ path: 'new.md' })
    expect(ReadDocumentStore).toHaveBeenCalledWith({ file_id: 'doc-1' })
    expect(read?.fileStamp).toBe('v1')
  })

  it('binds a new id when the desktop shell recognises nothing, and never asks for an indexed path', async () => {
    let entries: Record<string, string> = { 'kept.md': 'doc-kept' }
    const RecognizeDocument = vi.fn(async ({ path }: { path: string }) => ({ file_id: entries[path] ?? null }))
    window.kitionDesktop = {
      ReadDocumentIndex: async () => ({ entries: { ...entries }, version: 'i1' }),
      WriteDocumentIndex: async (request: { entries: Record<string, string> }) => {
        entries = { ...request.entries }
        return { version: 'i2' }
      },
      RecognizeDocument,
      ReadDocumentStore: async () => null,
      WriteDocumentStore: async () => ({ version: '' }),
    } as unknown as typeof window.kitionDesktop
    await expect(readKitKdmState('kept.md', 'kit.note')).resolves.toBeNull()
    expect(RecognizeDocument).not.toHaveBeenCalled()
    await writeKitKdmState('copy.md', 'kit.note', { snapshot: bytes(1), blobs: bytes(), fileStamp: 'v1', version: bytes(1) })
    expect(RecognizeDocument).toHaveBeenCalledWith({ path: 'copy.md' })
    expect(entries['copy.md']).toBeTruthy()
    expect(entries['copy.md']).not.toBe('doc-kept')
  })
})

describe('kit KDM state writes (Kit UI protocol UI-R6)', () => {
  it('stores the snapshot whole, as the bytes the kit wrote, with the version it carries', async () => {
    const { readDocumentStore } = await import('@/services/desktop')
    // Not KDM bytes at all: the host never reads them.
    const snapshot = new TextEncoder().encode('any bytes').buffer as ArrayBuffer
    const answer = await writeKitKdmState('art/a.psd', 'kit.photo', { snapshot, blobs: bytes(7), fileStamp: 'v1', version: bytes(0, 255, 16) }, { checkpoint: { origin: 'save' } })
    // The browser preview keeps no checkpoints (and keeps the state for the session only).
    expect(answer).toEqual({})
    const fileId = (await readDocumentIndex()).entries['art/a.psd']
    const entry = await readDocumentStore(fileId)
    expect(new TextDecoder().decode(entry!.snapshot)).toBe('any bytes')
    expect(entry?.version).toBe(btoa(String.fromCharCode(0, 255, 16)))
    // The kit gets it back whatever the file's stamp is now (UI-R1).
    const read = held(await readKitKdmState('art/a.psd', 'kit.photo'))
    expect(read?.fileStamp).toBe('v1')
    expect(new TextDecoder().decode(read!.snapshot)).toBe('any bytes')
  })

  it('answers the checkpoint the store recorded with the write, as a kit sees it', async () => {
    const checkpoint = { id: 'c1', time: 1, origin: 'kit', label: 'Draft', version: 'AQ==' }
    const WriteDocumentStore = vi.fn(async () => ({ version: 'AQ==', checkpoint }))
    window.kitionDesktop = {
      ReadDocumentIndex: async () => ({ entries: {}, version: null }),
      WriteDocumentIndex: async () => ({ version: 'i1' }),
      WriteDocumentStore,
    } as unknown as typeof window.kitionDesktop
    try {
      const answer = await writeKitKdmState('art/a.psd', 'kit.photo', { snapshot: bytes(5), blobs: bytes(), fileStamp: 'v1', version: bytes(1) }, { checkpoint: { origin: 'kit', label: 'Draft' } })
      expect(answer).toEqual({ checkpoint })
      expect(WriteDocumentStore).toHaveBeenCalledWith(expect.objectContaining({ snapshot_base64: 'BQ==', version: 'AQ==', checkpoint: { origin: 'kit', label: 'Draft' } }))
    } finally {
      delete (window as { kitionDesktop?: unknown }).kitionDesktop
    }
  })
})

describe('writes over the data an editor read only (document-data standard D7)', () => {
  const kdmState = (value: number) => ({ snapshot: bytes(value), blobs: bytes(), fileStamp: 'v1', version: bytes(value) })

  /** The desktop shell's store of one document: each commit has a new generation, and one that names another is refused. */
  function fakeStore() {
    const store = { generation: 0, snapshot: '', expected: [] as unknown[], entries: {} as Record<string, string> }
    window.kitionDesktop = {
      ReadDocumentIndex: async () => ({ entries: { ...store.entries }, version: 'i1' }),
      WriteDocumentIndex: async (request: { entries: Record<string, string> }) => {
        store.entries = { ...request.entries }
        return { version: 'i2' }
      },
      ReadDocumentComments: async () => ({ comments_json: null }),
      ReadDocumentStore: async ({ file_id }: { file_id: string }) =>
        store.generation
          ? { meta: { fileId: file_id, kit: 'kit.note', path: 'a.md', fileStamp: 'v1' }, snapshot_base64: store.snapshot, version: '', blobs_base64: '', generation: store.generation }
          : null,
      WriteDocumentStore: async (request: { snapshot_base64: string; expected_generation?: number }) => {
        store.expected.push(request.expected_generation)
        if (request.expected_generation !== undefined && request.expected_generation !== store.generation) throw new Error('DOCUMENT_DATA_CONFLICT: the document data was committed since it was read')
        store.generation += 10
        store.snapshot = request.snapshot_base64
        return { version: '', ...(request.expected_generation !== undefined ? { generation: store.generation } : {}) }
      },
    } as unknown as typeof window.kitionDesktop
    return store
  }

  afterEach(() => {
    delete (window as { kitionDesktop?: unknown }).kitionDesktop
  })

  it('goes on over its own writes, and is refused over another editor\'s until it reads again', async () => {
    const store = fakeStore()
    const [first, second]: [HeldDocumentData, HeldDocumentData] = [{}, {}]
    // A file the store knows nothing of: the first write goes over nothing.
    await expect(readKitKdmState('a.md', 'kit.note', first)).resolves.toBeNull()
    await writeKitKdmState('a.md', 'kit.note', kdmState(1), { held: first })
    await writeKitKdmState('a.md', 'kit.note', kdmState(2), { held: first })
    expect(store.expected).toEqual([0, 10])
    await readKitKdmState('a.md', 'kit.note', second)
    await writeKitKdmState('a.md', 'kit.note', kdmState(3), { held: second })
    await expect(writeKitKdmState('a.md', 'kit.note', kdmState(4), { held: first })).rejects.toThrow(/DOCUMENT_DATA_CONFLICT/)
    // Refused again until it reads: the generation it holds is the one it read.
    await expect(writeKitKdmState('a.md', 'kit.note', kdmState(4), { held: first })).rejects.toThrow(/DOCUMENT_DATA_CONFLICT/)
    expect(store.snapshot).toBe('Aw==')
    await readKitKdmState('a.md', 'kit.note', first)
    await writeKitKdmState('a.md', 'kit.note', kdmState(5), { held: first })
    expect(store.snapshot).toBe('BQ==')
  })

  it('does not write over data kept for the file since the editor read that there was none', async () => {
    const store = fakeStore()
    const editor: HeldDocumentData = {}
    await readKitKdmState('a.md', 'kit.note', editor)
    // An agent gives the file its id and keeps its comments meanwhile.
    store.entries = { 'a.md': 'doc-1' }
    store.generation = 7
    await expect(writeKitKdmState('a.md', 'kit.note', kdmState(1), { held: editor })).rejects.toThrow(/DOCUMENT_DATA_CONFLICT/)
    expect(store.expected).toEqual([0])
  })
})
