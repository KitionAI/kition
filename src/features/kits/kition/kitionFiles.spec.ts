import { afterEach, describe, expect, it, vi } from 'vitest'
import { openFileSession } from '@kition/sdk/host'
import { i18nReady } from '@/i18n'
import { kitionFilesOption } from './kitionFiles'

const written = vi.hoisted(() => [] as string[])
/** The sessions the runtime opened, and those it knows no more. */
const sessions = vi.hoisted(() => ({ opened: 0, forgotten: new Set<string>() }))

vi.mock('@/api/kits', () => ({
  openKitFileSession: async () => `session-${(sessions.opened += 1)}`,
  endKitFileSession: async () => undefined,
  grantKitFile: async ({ path, session }: { path: string; session: string }) => {
    if (sessions.forgotten.has(session)) throw { response: { data: { data: { reason: 'file-not-granted' } } } }
    return { handle: `handle:${path}`, version: null }
  },
  writeKitFileChunk: async (_session: string, handle: string, _bytes: Uint8Array, { final }: { final?: boolean }) => {
    if (!final) return {}
    written.push(handle.slice('handle:'.length))
    return { version: 'v1' }
  },
}))
vi.mock('./kitionHost', () => ({ readKitFile: async () => ({ bytes: new ArrayBuffer(0), stamp: null }), stampKitFile: async (path: string) => (written.includes(path) ? 'v1' : null) }))
vi.mock('./kitBridge', () => ({ openWithUnsavedEdits: () => false }))
vi.mock('@/services/desktop', async (original) => ({
  ...(await original<typeof import('@/services/desktop')>()),
  listWorkspaceDocuments: async () => ({ items: [{ path: 'Shared', name: 'Shared', type: 'folder', children: [{ path: 'Shared/Poster.md', name: 'Poster.md', type: 'file' }] }] }),
}))

describe('kitionFilesOption', () => {
  afterEach(() => {
    written.length = 0
    sessions.opened = 0
    sessions.forgotten.clear()
    vi.unstubAllGlobals()
  })

  it('asks the file tree to read the folder again after a kit wrote a new workspace file', async () => {
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ files: { create: ['pdf'] } })))
    const reloads: unknown[] = []
    const listen = (event: Event) => void reloads.push((event as CustomEvent).detail)
    window.addEventListener('kition:workspace-reload', listen)
    const files = await kitionFilesOption({ kit: 'kit.note', dir: 'note', document: 'Shared/Poster.md', readOnly: false, principal: 'user:1', pick: async () => ['Shared/Poster.pdf'] })
    const session = openFileSession({ ...files!.option, gesture: () => true })
    try {
      const picked = (await session.serve('files/pick', { purpose: 'Export', mode: 'save', accept: ['pdf'], suggestedName: 'Poster.pdf' })) as { files: { handle: string }[] }
      expect(reloads).toEqual([])
      await session.serve('files/write', { handle: picked.files[0]!.handle, bytes: new TextEncoder().encode('PDF bytes').buffer as ArrayBuffer, offset: 0, final: true })
      expect(written).toEqual(['Shared/Poster.pdf'])
      expect(reloads).toEqual([{ treeOnly: true }])
    } finally {
      window.removeEventListener('kition:workspace-reload', listen)
      await session.end()
      await files!.end()
    }
  })

  it('writes nothing where the space around the path would be lost: that is the neighbour', async () => {
    await i18nReady
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ files: { create: ['pdf'] } })))
    const files = await kitionFilesOption({ kit: 'kit.note', dir: 'note', document: 'Shared/Poster.md', readOnly: false, principal: 'user:1', pick: async () => [] })
    const { storage } = files!.option
    const bytes = new TextEncoder().encode('PDF bytes')
    await expect(storage.commit(' Reports/A.pdf', bytes, { mode: 'create' })).rejects.toMatchObject({ data: { reason: 'not-allowed' }, message: expect.stringContaining('begins or ends with a space') })
    await expect(storage.commit(' Reports/A.pdf', bytes, { mode: 'replace', expected: 'v1' })).rejects.toThrow('begins or ends with a space')
    expect(written).toEqual([])
    // A space inside the path is kept by all, and names its own file.
    await storage.commit('My reports/A plan.pdf', bytes, { mode: 'create' })
    expect(written).toEqual(['My reports/A plan.pdf'])
    await files!.end()
  })

  it('opens another session when the runtime started anew and knows none of before, once', async () => {
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ files: { create: ['pdf'] } })))
    const files = await kitionFilesOption({ kit: 'kit.note', dir: 'note', document: 'Shared/Poster.md', readOnly: false, principal: 'user:1', pick: async () => [] })
    const { storage } = files!.option
    const bytes = new TextEncoder().encode('PDF bytes')
    await storage.commit('A.pdf', bytes, { mode: 'create' })
    sessions.forgotten.add('session-1')
    await storage.commit('B.pdf', bytes, { mode: 'create' })
    expect(written).toEqual(['A.pdf', 'B.pdf'])
    expect(sessions.opened).toBe(2)
    // What a new session is refused as well is refused.
    sessions.forgotten.add('session-2').add('session-3')
    await expect(storage.commit('C.pdf', bytes, { mode: 'create' })).rejects.toMatchObject({ data: { reason: 'file-not-granted' } })
    expect(sessions.opened).toBe(3)
    await files!.end()
  })
})
