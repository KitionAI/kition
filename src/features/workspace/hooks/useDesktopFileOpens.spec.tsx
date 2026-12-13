import { act, StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { notify } from '@/lib/notify'
import { createTauriBridge } from '@/services/desktopClient/tauriBridge'
import { useDesktopFileOpens } from './useDesktopFileOpens'

vi.mock('@/lib/notify', () => ({ notify: { info: vi.fn(), error: vi.fn() } }))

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
  const refresh = vi.fn().mockResolvedValue(true)
  const call = vi.fn()
    .mockResolvedValueOnce([{ path: 'reports/Budget.xlsx', imported: false }])
    .mockResolvedValueOnce([
      { name: 'missing.pdf', error: 'File not found' },
      { path: '报告 2.docx', imported: true },
      { path: 'Talk.pptx', imported: false },
    ])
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
    useDesktopFileOpens(path, (file) => opened(file), refresh)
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
  expect(call).toHaveBeenCalledTimes(2)
  expect(opened.mock.calls).toEqual([['reports/Budget.xlsx'], ['报告 2.docx'], ['Talk.pptx']])
  expect(refresh).toHaveBeenCalledWith(undefined, { silent: true, treeOnly: true })
  expect(notify.info).toHaveBeenCalledWith(expect.stringContaining('报告 2.docx'))
  expect(notify.error).toHaveBeenCalledWith(expect.stringContaining('missing.pdf'), { description: 'File not found' })
  await act(async () => root.unmount())
  expect(stop).toHaveBeenCalled()
})

it('serializes overlapping requests and never opens a previous workspace file in the next one', async () => {
  const root = createRoot(document.createElement('div'))
  const pending = deferred<Array<{ path: string; imported: boolean }>>()
  let wake: () => void
  const take = vi.fn().mockReturnValueOnce(pending.promise).mockResolvedValue([])
  window.kitionDesktop = {
    ListenForFileOpens: async (listener) => { wake = listener; return () => {} },
    TakeOpenFiles: take,
  }
  const open = vi.fn()
  function Surface({ path }: { path: string }) {
    useDesktopFileOpens(path, open, vi.fn())
    return null
  }
  await act(async () => root.render(<Surface path="/one" />))
  await act(async () => wake())
  expect(take).toHaveBeenCalledTimes(1)
  await act(async () => root.render(<Surface path="/two" />))
  await act(async () => pending.resolve([{ path: 'private.md', imported: false }]))
  expect(open).not.toHaveBeenCalled()
  expect(take.mock.calls).toEqual([['/one'], ['/two']])
  await act(async () => root.unmount())
})
