import { act, StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { openExternalDocument, warnDataLeft, warnLinkedAside } from '@/features/kits/public'
import { notify } from '@/lib/notify'
import { createTauriBridge } from '@/services/desktopClient/tauriBridge'
import { useDesktopFileOpens } from './useDesktopFileOpens'

vi.mock('@/lib/notify', () => ({ notify: { info: vi.fn(), error: vi.fn() } }))
vi.mock('@/features/kits/public', () => ({ openExternalDocument: vi.fn(() => ({ id: 'external-token-1', format: 'binary' })), warnDataLeft: vi.fn(), warnLinkedAside: vi.fn() }))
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
