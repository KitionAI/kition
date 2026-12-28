import { describe, expect, it, vi } from 'vitest'
import { createRuntimeBridge, type BridgeChannel, type BridgeConnection } from './runtimeBridge'

function fakeConnection() {
  const posted: Array<{ session: number; message: Record<string, unknown> }> = []
  const state = { send: null as ((data: string) => void) | null, connects: 0, closes: 0 }
  const connection: BridgeConnection = {
    connect(onMessage) {
      state.connects += 1
      state.send = onMessage
      return { close: () => (state.closes += 1) }
    },
    post: async (session, message) => {
      posted.push({ session, message })
    },
  }
  const send = (message: Record<string, unknown>) => state.send?.(JSON.stringify({ jsonrpc: '2.0', ...message }))
  return { connection, posted, state, send }
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0))

describe('runtimeBridge', () => {
  it('opens one stream for all channels and closes it with the last one', () => {
    const { connection, state } = fakeConnection()
    const bridge = createRuntimeBridge(connection)
    const closeA = bridge.open({ handles: () => false, handle: () => null })
    const closeB = bridge.open({ handles: () => false, handle: () => null })
    expect(state.connects).toBe(1)
    closeA()
    closeA()
    expect(state.closes).toBe(0)
    closeB()
    expect(state.closes).toBe(1)
  })

  // Case: regressions/issue-agent-opens-a-read-file.
  it('answers for a joined channel while another holds the stream open, and opens none for it', async () => {
    const { connection, posted, state, send } = fakeConnection()
    const bridge = createRuntimeBridge(connection)
    const leave = bridge.join({ handles: (method) => method.startsWith('workspace/'), handle: () => ({ joined: true }) })
    expect(state.connects).toBe(0)
    const close = bridge.open({ handles: (method) => method.startsWith('kit/'), handle: () => null })
    send({ method: 'bridge.ready', params: { session: 6 } })
    send({ id: 1, method: 'workspace/openDocument', params: {} })
    await settle()
    expect(posted.map((entry) => entry.message.result)).toEqual([{ joined: true }])
    close()
    expect(state.closes).toBe(1)
    bridge.open({ handles: () => false, handle: () => null })
    leave()
    expect([state.connects, state.closes]).toEqual([2, 1])
  })

  it('routes requests to the channel that handles them and answers on the session they came on', async () => {
    const { connection, posted, send } = fakeConnection()
    const bridge = createRuntimeBridge(connection)
    const ready = vi.fn()
    bridge.open({ handles: (method) => method.startsWith('kit/'), handle: (method) => ({ kit: method }) })
    bridge.open({ handles: (method) => method.startsWith('document/'), handle: (_method, params) => ({ doc: params.path }), ready })
    send({ method: 'bridge.ready', params: { session: 4 } })
    expect(ready).toHaveBeenCalledTimes(1)
    send({ id: 1, method: 'kit/documents', params: {} })
    send({ id: 2, method: 'document/read', params: { path: 'a.md' } })
    send({ id: 3, method: 'other/thing', params: {} })
    send({ id: 4, method: 'document/apply', params: { path: 'b.md' } })
    await settle()
    expect(posted.sort((a, b) => Number(a.message.id) - Number(b.message.id))).toEqual([
      { session: 4, message: { jsonrpc: '2.0', id: 1, result: { kit: 'kit/documents' } } },
      { session: 4, message: { jsonrpc: '2.0', id: 2, result: { doc: 'a.md' } } },
      { session: 4, message: { jsonrpc: '2.0', id: 3, error: { code: -32000, message: 'unknown bridge method other/thing' } } },
      { session: 4, message: { jsonrpc: '2.0', id: 4, result: { doc: 'b.md' } } },
    ])
  })

  // Case: regressions/issue-bridge-editor-capabilities.
  it('answers `null` as it is, and nothing at all as an empty answer', async () => {
    const { connection, posted, send } = fakeConnection()
    const bridge = createRuntimeBridge(connection)
    bridge.open({ handles: () => true, handle: (method) => (method === 'kit/null' ? null : undefined) })
    send({ method: 'bridge.ready', params: { session: 5 } })
    send({ id: 1, method: 'kit/null', params: {} })
    send({ id: 2, method: 'kit/nothing', params: {} })
    await settle()
    await settle()
    expect(posted.map((entry) => entry.message.result)).toEqual([null, {}])
  })

  it('answers an immediate method at once, while an earlier request of its channel still runs', async () => {
    const { connection, posted, send } = fakeConnection()
    const bridge = createRuntimeBridge(connection)
    let finish = () => {}
    const running = new Promise<void>((resolve) => (finish = resolve))
    bridge.open({
      handles: (method) => method.startsWith('kit/'),
      immediate: (method) => method === 'kit/documents',
      handle: async (method) => {
        if (method === 'kit/call') await running
        return { method }
      },
    })
    send({ method: 'bridge.ready', params: { session: 3 } })
    send({ id: 1, method: 'kit/call', params: {} })
    send({ id: 2, method: 'kit/documents', params: {} })
    send({ id: 3, method: 'kit/preview', params: {} })
    await settle()
    expect(posted.map((entry) => entry.message.id)).toEqual([2])
    finish()
    await settle()
    await settle()
    expect(posted.map((entry) => entry.message.id)).toEqual([2, 1, 3])
  })

  it('says on the console when a notification fails, since nothing answers it', async () => {
    const { connection, posted, send } = fakeConnection()
    const bridge = createRuntimeBridge(connection)
    const logged = vi.spyOn(console, 'error').mockImplementation(() => undefined)
    try {
      bridge.open({
        handles: (method) => method.startsWith('workspace/'),
        handle: () => {
          throw new Error('the file exists')
        },
      })
      send({ method: 'bridge.ready', params: { session: 2 } })
      send({ method: 'workspace/newDocument', params: { path: 'a.pptx' } })
      await settle()
      expect(posted).toEqual([])
      expect(logged).toHaveBeenCalledWith('bridge workspace/newDocument failed', new Error('the file exists'))
    } finally {
      logged.mockRestore()
    }
  })

  it('answers a request on the session it came on, even after a reconnect', async () => {
    const { connection, posted, send } = fakeConnection()
    const bridge = createRuntimeBridge(connection)
    let release: () => void = () => undefined
    const slow = new Promise<void>((resolve) => (release = resolve))
    bridge.open({ handles: () => true, handle: () => slow.then(() => 'done') })
    send({ method: 'bridge.ready', params: { session: 1 } })
    send({ id: 1, method: 'kit/call', params: {} })
    await settle()
    send({ method: 'bridge.ready', params: { session: 2 } })
    release()
    await settle()
    expect(posted).toEqual([{ session: 1, message: { jsonrpc: '2.0', id: 1, result: 'done' } }])
  })

  it('answers each channel in order without waiting for another channel', async () => {
    const { connection, posted, send } = fakeConnection()
    const bridge = createRuntimeBridge(connection)
    let release: () => void = () => undefined
    const slow = new Promise<void>((resolve) => (release = resolve))
    const kit: BridgeChannel = { handles: (method) => method.startsWith('kit/'), handle: async (method) => (method === 'kit/call' ? slow.then(() => 'ran') : 'previewed') }
    bridge.open(kit)
    bridge.open({ handles: (method) => method.startsWith('document/'), handle: () => 'read' })
    send({ method: 'bridge.ready', params: { session: 1 } })
    send({ id: 1, method: 'kit/call', params: {} })
    send({ id: 2, method: 'kit/preview', params: {} })
    send({ id: 3, method: 'document/read', params: {} })
    await settle()
    expect(posted.map((entry) => entry.message.id)).toEqual([3])
    release()
    await settle()
    expect(posted.map((entry) => [entry.message.id, entry.message.result])).toEqual([
      [3, 'read'],
      [1, 'ran'],
      [2, 'previewed'],
    ])
  })

  it('sends notifications only on a ready stream and reports failures as errors', async () => {
    const { connection, posted, send } = fakeConnection()
    const bridge = createRuntimeBridge(connection)
    bridge.notify('documents.open', { paths: [] })
    bridge.open({
      handles: () => true,
      handle: () => {
        throw new Error('refused')
      },
    })
    send({ method: 'bridge.ready', params: { session: 9 } })
    bridge.notify('documents.open', { paths: ['a.md'] })
    send({ id: 1, method: 'kit/call', params: {} })
    send({ method: 'kit/ignored-notification', params: {} })
    await settle()
    expect(posted).toEqual([
      { session: 9, message: { jsonrpc: '2.0', method: 'documents.open', params: { paths: ['a.md'] } } },
      { session: 9, message: { jsonrpc: '2.0', id: 1, error: { code: -32000, message: 'refused' } } },
    ])
  })
})
