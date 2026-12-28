import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import type { BridgeChannel } from '@/services/runtimeBridge'
import { useRuntimeOpenRequests } from './useRuntimeOpenRequests'

const opened: BridgeChannel[] = []
const joined: BridgeChannel[] = []
const close = vi.fn()
vi.mock('@/services/runtimeBridge', () => ({
  runtimeBridge: {
    open: (channel: BridgeChannel) => {
      opened.push(channel)
      return close
    },
    join: (channel: BridgeChannel) => {
      joined.push(channel)
      return () => { joined.splice(joined.indexOf(channel), 1) }
    },
    notify: vi.fn(),
  },
}))

;(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

it('opens the file the runtime asks for, after the tree has it', async () => {
  const calls: string[] = []
  function Surface() {
    useRuntimeOpenRequests({
      enabled: true,
      makeDocument: async (path) => { calls.push(`make ${path}`); return !path.endsWith('.exe') },
      openDocument: async (path) => { calls.push(`open ${path}`) },
      refreshTree: async (path) => { calls.push(`refresh ${path}`) },
    })
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Surface />))
  const channel = opened.at(-1)
  expect(channel?.handles('workspace/openDocument')).toBe(true)
  expect(channel?.handles('kit/documents')).toBe(false)
  await channel?.handle('workspace/openDocument', { path: 'Talks/Astra 6.3.pptx' })
  expect(calls).toEqual(['refresh Talks/Astra 6.3.pptx', 'open Talks/Astra 6.3.pptx'])
  await channel?.handle('workspace/openDocument', { path: ' ' })
  expect(calls).toHaveLength(2)
  // A new document is made by its kit's engine first, then opened like any other.
  await channel?.handle('workspace/newDocument', { path: 'Talks/New.pptx' })
  expect(calls.slice(2)).toEqual(['make Talks/New.pptx', 'refresh Talks/New.pptx', 'open Talks/New.pptx'])
  await expect(channel?.handle('workspace/newDocument', { path: 'x.exe' })).rejects.toThrow('no kit makes x.exe')
  expect(calls.at(-1)).toBe('make x.exe')
  await act(async () => root.unmount())
  expect(close).toHaveBeenCalled()
})

it('leaves the bridge stream closed while no chat uses an agent on this computer', async () => {
  const before = opened.length
  function Surface() {
    useRuntimeOpenRequests({ enabled: false, makeDocument: async () => true, openDocument: async () => {}, refreshTree: async () => {} })
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Surface />))
  expect(opened).toHaveLength(before)
  // An open editor holds the stream then, and another app's agent may ask for a file on it.
  expect(joined.map((channel) => channel.handles('workspace/openDocument'))).toEqual([true])
  await act(async () => root.unmount())
  expect(joined).toEqual([])
})

it("opens the file as the agent's, never as the person's (Getting Started does not count it)", async () => {
  const opens: Array<[string, unknown]> = []
  function Surface() {
    useRuntimeOpenRequests({
      enabled: true,
      makeDocument: async () => true,
      openDocument: async (path, options) => { opens.push([path, options]) },
      refreshTree: async () => {},
    })
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Surface />))
  const channel = opened.at(-1)
  await channel?.handle('workspace/openDocument', { path: 'Talks/Astra.pptx' })
  await channel?.handle('workspace/newDocument', { path: 'Talks/New.pptx' })
  expect(opens).toEqual([['Talks/Astra.pptx', { by: 'agent' }], ['Talks/New.pptx', { by: 'agent' }]])
  await act(async () => root.unmount())
})

// regressions/issue-agent-opens-a-read-file
it('passes on that a file is to be read out of sight, or that the person asked to see it', async () => {
  const calls: unknown[] = []
  function Surface() {
    useRuntimeOpenRequests({
      enabled: true,
      makeDocument: async () => true,
      openDocument: async (path, options) => { calls.push([path, options]) },
      refreshTree: async (path) => { calls.push(`refresh ${path}`) },
    })
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Surface />))
  const channel = opened.at(-1)
  // Nothing in the window changes for a read: the tree is not listed again either.
  await channel?.handle('workspace/openDocument', { path: 'Old.md', unseen: true })
  await channel?.handle('workspace/openDocument', { path: 'Old.md', asked: true })
  expect(calls).toEqual([['Old.md', { by: 'agent', unseen: true }], 'refresh Old.md', ['Old.md', { by: 'agent', asked: true }]])
  await act(async () => root.unmount())
})
