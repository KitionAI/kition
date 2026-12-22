import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { getAsset, putAsset, sha256Hex } from './assetStore'
import { readDocumentStore, readKitCheckpoint, writeDocumentStore } from './documentStore'
import { INLINE_BYTES, UnreadableFileError } from './transfers'
import { importWorkspaceFileContent } from './workspaceFiles'

const DOC = '0199c2a4-7b3e-7cde-8f00-1234567890ab'
const meta = { fileId: DOC, kit: 'kit.slide', path: 'Talk.pptx', fileStamp: 'v1' }

/** The shell's side: uploads collect what they are sent, downloads are given once. */
function shell() {
  const uploads = new Map<string, Uint8Array[]>()
  const downloads = new Map<string, Uint8Array>()
  let made = 0
  const bridge = {
    BeginUpload: vi.fn(async () => {
      const token = `upload-${(made += 1)}`
      uploads.set(token, [])
      return token
    }),
    WriteUpload: vi.fn(async (token: string, piece: Uint8Array) => {
      uploads.get(token)!.push(piece.slice())
    }),
    ForgetUpload: vi.fn(async () => undefined),
    TakeDownload: vi.fn(async (token: string) => {
      const bytes = downloads.get(token)
      if (!bytes) throw new Error('no such download')
      downloads.delete(token)
      return bytes.slice().buffer as ArrayBuffer
    }),
  }
  const received = (token: string) => {
    const pieces = uploads.get(token)!
    const whole = new Uint8Array(pieces.reduce((size, piece) => size + piece.byteLength, 0))
    let at = 0
    for (const piece of pieces) {
      whole.set(piece, at)
      at += piece.byteLength
    }
    return whole
  }
  return { bridge, uploads, downloads, received }
}

/** Bytes that differ from piece to piece. */
function bytesOf(size: number) {
  const bytes = new Uint8Array(size)
  for (let index = 0; index < size; index += 1) bytes[index] = index % 251
  return bytes
}

const same = (a: Uint8Array, b: Uint8Array) => Buffer.compare(Buffer.from(a.buffer, a.byteOffset, a.byteLength), Buffer.from(b.buffer, b.byteOffset, b.byteLength)) === 0

describe('large bytes between the page and the desktop shell (cases/regressions/issue-104)', () => {
  let host: ReturnType<typeof shell>
  beforeEach(() => {
    host = shell()
  })
  afterEach(() => {
    delete window.kitionDesktop
  })

  it('imports a large file in raw pieces, never as text in the request', async () => {
    const ImportWorkspaceFile = vi.fn(async () => ({ imported_path: 'in/Talk.pptx' }))
    window.kitionDesktop = { ...host.bridge, ImportWorkspaceFile } as never
    const content = bytesOf(20 << 20)
    const imported = await importWorkspaceFileContent({ folder: 'in', filename: 'Talk.pptx' }, new File([content], 'Talk.pptx'))
    expect(imported?.imported_path).toBe('in/Talk.pptx')
    expect(ImportWorkspaceFile).toHaveBeenCalledExactlyOnceWith({ folder: 'in', filename: 'Talk.pptx', upload: 'upload-1' })
    expect(host.uploads.get('upload-1')!.map((piece) => piece.byteLength)).toEqual([8 << 20, 8 << 20, 4 << 20])
    expect(same(host.received('upload-1'), content)).toBe(true)
    expect(host.bridge.ForgetUpload).toHaveBeenCalledExactlyOnceWith('upload-1')
  })

  it('imports a small file inside the request', async () => {
    const ImportWorkspaceFile = vi.fn(async () => ({ imported_path: 'a.txt' }))
    window.kitionDesktop = { ...host.bridge, ImportWorkspaceFile } as never
    await importWorkspaceFileContent({ folder: '', filename: 'a.txt' }, new File(['hi'], 'a.txt'))
    expect(ImportWorkspaceFile).toHaveBeenCalledExactlyOnceWith({ folder: '', filename: 'a.txt', base64_content: 'aGk=' })
    expect(host.bridge.BeginUpload).not.toHaveBeenCalled()
  })

  it('drops the upload of a file that stops reading, and imports nothing', async () => {
    const ImportWorkspaceFile = vi.fn()
    window.kitionDesktop = { ...host.bridge, ImportWorkspaceFile } as never
    const file = new File([new Uint8Array(INLINE_BYTES + 1)], 'Talk.pptx')
    file.slice = () => ({ arrayBuffer: () => Promise.reject(new Error('gone')) }) as never
    await expect(importWorkspaceFileContent({ folder: '', filename: 'Talk.pptx' }, file)).rejects.toBeInstanceOf(UnreadableFileError)
    expect(ImportWorkspaceFile).not.toHaveBeenCalled()
    expect(host.bridge.ForgetUpload).toHaveBeenCalledWith('upload-1')
  })

  it("stores and reads a large document's pictures beside the request", async () => {
    const snapshot = bytesOf(1000)
    const blobs = bytesOf(INLINE_BYTES + 1)
    const WriteDocumentStore = vi.fn(async (request: { blobs_upload?: string }) => {
      host.downloads.set('blobs', host.received(request.blobs_upload!))
      return { version: 'AQ==' }
    })
    const answer = () => ({ snapshot_base64: Buffer.from(snapshot).toString('base64'), blobs_download: 'blobs' })
    window.kitionDesktop = {
      ...host.bridge,
      WriteDocumentStore,
      ReadDocumentStore: async () => ({ meta, version: 'AQ==', ...answer() }),
      ListKitCheckpoints: vi.fn(), FindKitCheckpoint: vi.fn(), UpdateKitCheckpoint: vi.fn(), DeleteKitCheckpoint: vi.fn(), ReadViewState: vi.fn(), WriteViewState: vi.fn(),
      ReadKitCheckpoint: async () => ({ checkpoint: { id: 'c1' }, ...answer() }),
    } as never
    await writeDocumentStore(DOC, { meta, snapshot, version: 'AQ==', blobs })
    expect(WriteDocumentStore).toHaveBeenCalledExactlyOnceWith({
      file_id: DOC, meta, version: 'AQ==', snapshot_base64: Buffer.from(snapshot).toString('base64'), blobs_upload: 'upload-1',
    })
    const read = await readDocumentStore(DOC)
    expect(same(read!.snapshot, snapshot) && same(read!.blobs!, blobs)).toBe(true)
    // The shell gives held bytes once.
    await expect(readDocumentStore(DOC)).rejects.toThrow('no such download')
    host.downloads.set('blobs', blobs)
    expect(same((await readKitCheckpoint(DOC, 'c1')).blobs, blobs)).toBe(true)
  })

  it('sends a photograph raw too: a presentation has a hundred of them', async () => {
    const photo = bytesOf(1 << 20)
    const hash = await sha256Hex(photo)
    const PutAsset = vi.fn(async () => ({ hash }))
    window.kitionDesktop = { ...host.bridge, PutAsset } as never
    await expect(putAsset(photo.slice().buffer, 'image/jpeg')).resolves.toBe(hash)
    expect(PutAsset).toHaveBeenCalledExactlyOnceWith({ bytes_upload: 'upload-1', mime: 'image/jpeg', hash })
    expect(same(host.received('upload-1'), photo)).toBe(true)
  })

  it('keeps and reads a large asset beside the request', async () => {
    const video = bytesOf(INLINE_BYTES + 1)
    const hash = await sha256Hex(video)
    const PutAsset = vi.fn(async () => ({ hash }))
    window.kitionDesktop = { ...host.bridge, PutAsset, GetAsset: async () => ({ bytes_download: 'video', mime: 'video/mp4' }) } as never
    await expect(putAsset(video.slice().buffer, 'video/mp4')).resolves.toBe(hash)
    expect(PutAsset).toHaveBeenCalledExactlyOnceWith({ bytes_upload: 'upload-1', mime: 'video/mp4', hash })
    host.downloads.set('video', host.received('upload-1'))
    const asset = await getAsset(hash)
    expect(asset!.mime).toBe('video/mp4')
    expect(same(new Uint8Array(asset!.bytes), video)).toBe(true)
  })
})
