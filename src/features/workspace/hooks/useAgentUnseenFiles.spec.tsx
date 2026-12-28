import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { FileTab } from '@/features/workspace/state/tabs'
import { useAgentUnseenFiles } from './useAgentUnseenFiles'

// regressions/issue-agent-opens-a-read-file

const bridge = vi.hoisted(() => ({
  uses: new Map<string, { running: boolean; last: number }>(),
  unsaved: new Set<string>(),
  written: null as ((path: string) => void) | null,
  unseen: new Map<string, { closedByPerson: boolean }>(),
}))
vi.mock('@/features/kits/public', () => ({
  agentUse: (path: string) => bridge.uses.get(path) ?? null,
  hasUnsavedWork: (path: string) => bridge.unsaved.has(path),
  onAgentWrite: (listener: (path: string) => void) => {
    bridge.written = listener
    return () => { bridge.written = null }
  },
  setUnseenDocuments: (documents: Map<string, { closedByPerson: boolean }>) => { bridge.unseen = documents },
}))

;(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const file = (path: string): FileTab => ({ id: `file-viewer:${path}`, type: 'file-viewer', title: path, path, format: 'markdown' })
const show = vi.fn()
const close = vi.fn()
let root: Root

function Surface({ files, closed = [] }: { files: FileTab[]; closed?: string[] }) {
  useAgentUnseenFiles({ unseenFiles: files, closedByPerson: closed, show, close })
  return null
}
const render = (files: FileTab[], closed?: string[]) => act(async () => root.render(<Surface files={files} closed={closed} />))
const wait = (seconds: number) => act(async () => { await vi.advanceTimersByTimeAsync(seconds * 1000) })
const used = (path: string, running = false) => bridge.uses.set(path, { running, last: Date.now() })

beforeEach(() => {
  vi.useFakeTimers()
  bridge.uses.clear()
  bridge.unsaved.clear()
  show.mockReset()
  close.mockReset()
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
})

it('closes a file the agent read once the agent no longer uses it, never while it reads', async () => {
  await render([file('old.md')])
  used('old.md', true)
  await wait(300)
  expect(close).not.toHaveBeenCalled()
  used('old.md')
  await wait(50)
  expect(close).not.toHaveBeenCalled()
  await wait(20)
  expect(close).toHaveBeenCalledWith('old.md')
})

it('closes a file no call ever reached (its editor could not open it)', async () => {
  await render([file('broken.md')])
  await wait(70)
  expect(close).toHaveBeenCalledWith('broken.md')
})

it('keeps no more than the three files used last once their reads are over', async () => {
  const paths = ['a.md', 'b.md', 'c.md', 'd.md', 'e.md']
  await render(paths.map(file))
  for (const path of paths) {
    used(path)
    await wait(1)
  }
  await wait(10)
  expect([...new Set(close.mock.calls.flat())].sort()).toEqual(['a.md', 'b.md'])
})

it('shows a file once the agent changes it, and tells the bridge which files are out of sight', async () => {
  await render([file('old.md'), file('shut.md')], ['shut.md'])
  expect([...bridge.unseen]).toEqual([['old.md', { closedByPerson: false }], ['shut.md', { closedByPerson: true }]])
  await act(async () => bridge.written?.('tab.md'))
  expect(show).not.toHaveBeenCalled()
  await act(async () => bridge.written?.('old.md'))
  expect(show).toHaveBeenCalledWith(file('old.md'))
})

it('never closes unsaved work out of sight: it is shown instead, also when the person had closed the file', async () => {
  await render([file('shut.md')], ['shut.md'])
  used('shut.md')
  bridge.unsaved.add('shut.md')
  await wait(70)
  expect(close).not.toHaveBeenCalled()
  expect(show).toHaveBeenCalledWith(file('shut.md'), { asked: true })
})
