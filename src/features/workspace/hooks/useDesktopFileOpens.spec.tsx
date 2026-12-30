import { act, StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { openExternalDocument, openUntitledDocument, warnDataLeft, warnLinkedAside, whenUntitledDocumentOpens } from '@/features/kits/public'
import { notify } from '@/lib/notify'
import { createTauriBridge } from '@/services/desktopClient/tauriBridge'
import { useDesktopFileOpens } from './useDesktopFileOpens'

vi.mock('@/lib/notify', () => ({ notify: { info: vi.fn(), error: vi.fn() } }))
vi.mock('@/features/kits/public', () => ({ openExternalDocument: vi.fn(() => ({ id: 'external-token-1', format: 'binary' })), openUntitledDocument: vi.fn(() => true), warnDataLeft: vi.fn(), warnLinkedAside: vi.fn(), whenUntitledDocumentOpens: vi.fn() }))
vi.mock('@/features/workspace/lib/checklistOpens', () => ({ recordOpenedOnceShown: vi.fn() }))

;(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((done) => { resolve = done })
  return { promise, resolve }
}

afterEach(() => {
  delete window.kitionDesktop
  vi.clearAllMocks()
})

it('waits for the workspace and the listener, then opens startup and later requests in order', async () => {
  const root = createRoot(document.createElement('div'))
  const opened = vi.fn().mockResolvedValue(undefined)
  const scene = new Uint8Array([1, 2, 3]).buffer
  const call = vi.fn(async (command: string, args?: unknown) => {
    if (command === 'read_external_file') {
      expect(args).toEqual({ token: 'token-1' })
      return scene
    }
    return takes.shift()
  })
  const takes: unknown[] = [
    [{ path: 'reports/Budget.xlsx' }],
    [
      { name: 'missing.pdf', error: 'File not found' },
      { external: 'token-1', name: '侧面慢放.kscene' },
      { path: 'Talk.pptx' },
    ],
  ]
  let wake: () => void
  const stop = vi.fn()
  const ready = deferred<() => void>()
  window.kitionDesktop = createTauriBridge(
    { shell: 'tauri', platform: 'win32', backendOrigin: '' }, call,
    (event, callback) => {
      expect(event).toBe('desktop:open-files')
      wake = () => callback({ payload: null })
      return ready.promise
    },
  )
  function Surface({ path }: { path: string }) {
    useDesktopFileOpens(path, (file) => opened(file))
    return null
  }
  const render = async (path: string) => act(async () => root.render(<StrictMode><Surface path={path} /></StrictMode>))
  await render('')
  expect(call).not.toHaveBeenCalled()
  await render('/workspace')
  expect(call).not.toHaveBeenCalled()
  await act(async () => ready.resolve(stop))
  expect(call).toHaveBeenCalledWith('take_open_files', { expectedRoot: '/workspace' })
  expect(opened.mock.calls).toEqual([['reports/Budget.xlsx']])
  await render('/workspace')
  await act(async () => wake())
  // A file outside the workspace opens where it is, from its own bytes: nothing is imported.
  expect(opened.mock.calls).toEqual([['reports/Budget.xlsx'], ['Talk.pptx']])
  expect(openExternalDocument).toHaveBeenCalledWith({ token: 'token-1', name: '侧面慢放.kscene', bytes: scene })
  expect(call.mock.calls.map(([command]) => command)).toEqual(['take_open_files', 'take_open_files', 'read_external_file'])
  expect(notify.error).toHaveBeenCalledWith(expect.stringContaining('missing.pdf'), { description: 'File not found' })
  await act(async () => root.unmount())
  expect(stop).toHaveBeenCalled()
})

it('opens a copy someone sent where it was unpacked, and says where', async () => {
  const root = createRoot(document.createElement('div'))
  window.kitionDesktop = {
    ListenForFileOpens: async () => () => {},
    TakeOpenFiles: vi.fn().mockResolvedValue([{ received: 'Roadmap 2.kboard', aside: ['Roadmap 2 files/a.mov'] }]),
  }
  const open = vi.fn()
  function Surface() {
    useDesktopFileOpens('/one', open)
    return null
  }
  await act(async () => root.render(<Surface />))
  expect(open.mock.calls).toEqual([['Roadmap 2.kboard']])
  expect(openExternalDocument).not.toHaveBeenCalled()
  expect(vi.mocked(notify.info).mock.calls[0][0]).toContain('Roadmap 2.kboard')
  expect(warnLinkedAside).toHaveBeenCalledWith('Roadmap 2.kboard', ['Roadmap 2 files/a.mov'], expect.any(Function))
  await act(async () => root.unmount())
})

it('opens an earlier design as its copy, unsaved when its folder takes none, and says that the design stays', async () => {
  const root = createRoot(document.createElement('div'))
  const read = vi.fn().mockResolvedValue(new Uint8Array([7]).buffer)
  const forget = vi.fn().mockResolvedValue(undefined)
  window.kitionDesktop = {
    ListenForFileOpens: async () => () => {},
    TakeOpenFiles: vi.fn().mockResolvedValue([
      { external: 'token-1', name: 'Shop.kmockup', earlier: 'Shop.kdesign' },
      { unsaved: 'token-2', name: 'App.kmockup', earlier: 'App.kdesign', error: 'Read-only file system' },
    ]),
    ReadExternalFile: vi.fn().mockResolvedValue(new ArrayBuffer(1)),
    ReadRenewedDocument: read,
    ForgetExternalFile: forget,
  }
  const editor = deferred<boolean>()
  vi.mocked(whenUntitledDocumentOpens).mockReturnValueOnce(editor.promise)
  function Surface() {
    useDesktopFileOpens('/one', vi.fn())
    return null
  }
  await act(async () => root.render(<Surface />))
  expect(vi.mocked(notify.info).mock.calls[0][0]).toContain('Shop.kmockup')
  expect(vi.mocked(notify.info).mock.calls[0][0]).toContain('unchanged')
  expect(read).toHaveBeenCalledExactlyOnceWith({ external: 'token-2' })
  expect(openUntitledDocument).toHaveBeenCalledExactlyOnceWith({ id: expect.any(String), bytes: new Uint8Array([7]), name: 'App.kmockup', whenSaved: expect.stringContaining('“App.kdesign” has stay with it') })
  // Nobody says that the copy is open before its editor has it.
  expect(whenUntitledDocumentOpens).toHaveBeenCalledExactlyOnceWith(vi.mocked(openUntitledDocument).mock.calls[0]![0].id, 60_000)
  expect(notify.error).not.toHaveBeenCalled()
  await act(async () => editor.resolve(true))
  expect(notify.error).toHaveBeenCalledExactlyOnceWith(expect.stringContaining('App.kdesign'), expect.objectContaining({ description: 'Read-only file system' }))
  expect(forget).toHaveBeenCalledExactlyOnceWith('token-2')
  await act(async () => root.unmount())
})

it('does not say that the copy of an earlier design is open when its tab closed or its editor refused it', async () => {
  const root = createRoot(document.createElement('div'))
  window.kitionDesktop = {
    ListenForFileOpens: async () => () => {},
    TakeOpenFiles: vi.fn().mockResolvedValue([{ unsaved: 'token-2', name: 'App.kmockup', earlier: 'App.kdesign', error: 'Read-only file system' }]),
    ReadRenewedDocument: vi.fn().mockResolvedValue(new ArrayBuffer(1)),
  }
  vi.mocked(whenUntitledDocumentOpens).mockResolvedValueOnce(false)
  function Surface() {
    useDesktopFileOpens('/one', vi.fn())
    return null
  }
  await act(async () => root.render(<Surface />))
  expect(openUntitledDocument).toHaveBeenCalledOnce()
  expect(notify.error).not.toHaveBeenCalled()
  await act(async () => root.unmount())
})

it('says that an earlier design did not open when no editor of this build opens its copy', async () => {
  const root = createRoot(document.createElement('div'))
  window.kitionDesktop = {
    ListenForFileOpens: async () => () => {},
    TakeOpenFiles: vi.fn().mockResolvedValue([{ unsaved: 'token-2', name: 'App.kmockup', earlier: 'App.kdesign', error: 'Read-only file system' }]),
    ReadRenewedDocument: vi.fn().mockResolvedValue(new ArrayBuffer(1)),
  }
  vi.mocked(openUntitledDocument).mockReturnValueOnce(false)
  function Surface() {
    useDesktopFileOpens('/one', vi.fn())
    return null
  }
  await act(async () => root.render(<Surface />))
  expect(notify.error).toHaveBeenCalledExactlyOnceWith('Could not open App.kdesign', { description: expect.stringContaining('no editor for App.kmockup') })
  await act(async () => root.unmount())
})

it('never reads a file that Kition no longer opens', async () => {
  const root = createRoot(document.createElement('div'))
  const read = vi.fn()
  window.kitionDesktop = {
    ListenForFileOpens: async () => () => {},
    TakeOpenFiles: vi.fn().mockResolvedValue([{ retired: 'token-3', name: 'Brand.ai' }]),
    ReadExternalFile: read,
  }
  function Surface() {
    useDesktopFileOpens('/one', vi.fn())
    return null
  }
  await act(async () => root.render(<Surface />))
  expect(read).not.toHaveBeenCalled()
  expect(openExternalDocument).toHaveBeenCalledExactlyOnceWith({ token: 'token-3', name: 'Brand.ai', bytes: new ArrayBuffer(0) })
  await act(async () => root.unmount())
})

it('says that the comments and versions of a copy someone sent did not come in', async () => {
  const root = createRoot(document.createElement('div'))
  window.kitionDesktop = {
    ListenForFileOpens: async () => () => {},
    TakeOpenFiles: vi.fn().mockResolvedValue([{ received: 'Roadmap.kboard', aside: [], incomplete: false }, { received: 'Plan.md', aside: [], incomplete: true }]),
  }
  function Surface() {
    useDesktopFileOpens('/one', vi.fn())
    return null
  }
  await act(async () => root.render(<Surface />))
  expect(warnDataLeft).toHaveBeenCalledExactlyOnceWith('Plan.md', expect.any(Function))
  await act(async () => root.unmount())
})

it('serializes overlapping requests and never opens a previous workspace file in the next one', async () => {
  const root = createRoot(document.createElement('div'))
  const pending = deferred<Array<{ path: string }>>()
  let wake: () => void
  const take = vi.fn().mockReturnValueOnce(pending.promise).mockResolvedValue([])
  window.kitionDesktop = {
    ListenForFileOpens: async (listener) => { wake = listener; return () => {} },
    TakeOpenFiles: take,
  }
  const open = vi.fn()
  function Surface({ path }: { path: string }) {
    useDesktopFileOpens(path, open)
    return null
  }
  await act(async () => root.render(<Surface path="/one" />))
  await act(async () => wake())
  expect(take).toHaveBeenCalledTimes(1)
  await act(async () => root.render(<Surface path="/two" />))
  await act(async () => pending.resolve([{ path: 'private.md' }]))
  expect(open).not.toHaveBeenCalled()
  expect(take.mock.calls).toEqual([['/one'], ['/two']])
  await act(async () => root.unmount())
})
