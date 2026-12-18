import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import type { BridgeChannel } from '@/services/runtimeBridge'
import { useRuntimeOpenRequests } from './useRuntimeOpenRequests'

const opened: BridgeChannel[] = []
const close = vi.fn()
vi.mock('@/services/runtimeBridge', () => ({
  runtimeBridge: {
    open: (channel: BridgeChannel) => {
      opened.push(channel)
      return close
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
  await act(async () => root.unmount())
  expect(close).toHaveBeenCalled()
})

it('leaves the bridge stream closed while no chat uses an agent on this computer', async () => {
  const before = opened.length
  function Surface() {
    useRuntimeOpenRequests({ enabled: false, openDocument: async () => {}, refreshTree: async () => {} })
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Surface />))
  expect(opened).toHaveLength(before)
  await act(async () => root.unmount())
})
