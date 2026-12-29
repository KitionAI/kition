import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const posted = vi.hoisted(() => [] as Array<{ session: number; message: Record<string, unknown> }>)
vi.mock('@/api/kits', () => ({
  kitBridgeURL: () => 'http://127.0.0.1/v1/kits/bridge',
  postKitBridgeMessage: async (session: number, message: Record<string, unknown>) => {
    posted.push({ session, message })
  },
}))

class FakeEventSource {
  static streams: FakeEventSource[] = []
  onmessage: ((event: MessageEvent<string>) => void) | null = null
  closed = false
  constructor(readonly url: string) {
    FakeEventSource.streams.push(this)
  }
  close() {
    this.closed = true
  }
  emit(message: Record<string, unknown>) {
    this.onmessage?.(new MessageEvent('message', { data: JSON.stringify({ jsonrpc: '2.0', ...message }) }))
  }
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0))

describe('kitBridge on the shared bridge stream', () => {
  beforeEach(() => {
    vi.stubGlobal('EventSource', FakeEventSource)
    FakeEventSource.streams = []
    posted.length = 0
  })
  afterEach(() => vi.unstubAllGlobals())

  it('answers kit requests and shares the stream with other channels', async () => {
    const { registerBridgeEditor, reportBridgeChange } = await import('./kitBridge')
    const { runtimeBridge } = await import('@/services/runtimeBridge')
    const withdraw = registerBridgeEditor({
      path: './art/a.kdesign',
      kitId: 'kit.design',
      revision: () => 3,
      dirty: () => false,
      inspect: () => ({ path: 'art/a.kdesign', summary: '', dirty: false, canUndo: false, canRedo: false, details: {} }),
      commands: async () => [],
      run: async () => ({ completed: [], saved: false }),
      preview: async () => '',
    })
    // Another channel on the same stream, as the document bridge opens it.
    const close = runtimeBridge.open({ handles: (method) => method.startsWith('document/'), handle: () => ({ open: true, content: 'text' }), ready: () => runtimeBridge.notify('documents.open', { paths: ['Notes/a.md'] }) })
    expect(FakeEventSource.streams).toHaveLength(1)
    const [stream] = FakeEventSource.streams
    stream.emit({ method: 'bridge.ready', params: { session: 7 } })
    stream.emit({ id: 1, method: 'kit/documents', params: {} })
    stream.emit({ id: 2, method: 'document/read', params: { path: 'Notes/a.md' } })
    stream.emit({ id: 3, method: 'kit/call', params: { path: 'other.kdesign', kit: 'kit.design', tool: 'inspect', arguments: {} } })
    reportBridgeChange({ path: '/art/a.kdesign', revision: 4, by: 'agent' })
    await settle()
    const byId = (id: number) => posted.find((entry) => entry.message.id === id)?.message
    expect(byId(1)?.result).toEqual({ documents: [{ path: './art/a.kdesign', kit: 'kit.design', dirty: false, revision: 3 }] })
    expect(byId(2)?.result).toEqual({ open: true, content: 'text' })
    expect(byId(3)?.error).toMatchObject({ message: expect.stringContaining('not open in a kit editor') })
    expect(posted.map((entry) => entry.message.method).filter(Boolean)).toEqual(['documents.open', 'kit.changed'])
    expect(posted.every((entry) => entry.session === 7)).toBe(true)

    withdraw()
    expect(stream.closed).toBe(false)
    close()
    expect(stream.closed).toBe(true)
  })

  it("runs the agent's draft calls on the editor's draft, and offers no merge or discard", async () => {
    const { registerBridgeEditor } = await import('./kitBridge')
    const calls: unknown[] = []
    const beforeWrites: number[] = []
    const live = { path: 'talks/a.pptx', summary: '1 slide', dirty: false, canUndo: false, canRedo: false, details: {} }
    const withdraw = registerBridgeEditor({
      path: 'talks/a.pptx',
      kitId: 'kit.slide',
      revision: () => 1,
      dirty: () => false,
      inspect: (options) => ({ ...live, summary: options?.draft ? '2 slides, draft' : live.summary }),
      commands: async () => [],
      run: async (steps, save, options) => {
        calls.push(['run', steps.length, save, options])
        return { completed: [{ command: 'slide.add', changed: true, result: null }], saved: false }
      },
      // How many runs went before each checkpoint the bridge asked for.
      beforeAgentWrite: async () => {
        beforeWrites.push(calls.length)
      },
      preview: async (maxSize, options) => (options?.draft ? `draft ${maxSize}` : `live ${maxSize}`),
      draft: {
        ready: async () => ({ state: 'ready', revision: 2 }),
        reopen: async () => ({ state: 'open', revision: 2 }),
      },
      check: async (options) => [{ code: options?.draft ? 'slide.on-draft' : 'slide.on-document', severity: 'warning', target: { slide: 1 }, message: 'Found.' }],
    })
    const withdrawPlain = registerBridgeEditor({
      path: 'art/b.kdesign',
      kitId: 'kit.design',
      revision: () => 1,
      dirty: () => false,
      inspect: () => live,
      commands: async () => [],
      run: async () => ({ completed: [], saved: false }),
      preview: async () => '',
    })
    const stream = FakeEventSource.streams.at(-1)!
    stream.emit({ method: 'bridge.ready', params: { session: 8 } })
    const call = (id: number, tool: string, args: Record<string, unknown> = {}, path = 'talks/a.pptx', kit = 'kit.slide') => stream.emit({ id, method: 'kit/call', params: { path, kit, tool, arguments: args } })
    call(11, 'run', { steps: [{ command: 'slide.add' }], save: true, draft: true })
    call(12, 'draft_ready')
    call(13, 'draft_reopen')
    stream.emit({ id: 14, method: 'kit/preview', params: { path: 'talks/a.pptx', maxSize: 64, draft: true } })
    call(15, 'draft_merge')
    call(16, 'run', { steps: [{ command: 'shape.add' }], draft: true }, 'art/b.kdesign', 'kit.design')
    call(17, 'run', { steps: [{ command: 'slide.add' }] })
    call(18, 'check')
    call(19, 'check', { draft: true })
    call(20, 'check', {}, 'art/b.kdesign', 'kit.design')
    await settle()
    await settle()
    const byId = (id: number) => posted.find((entry) => entry.message.id === id)?.message
    expect(byId(11)?.result).toMatchObject({ saved: false, document: { summary: '2 slides, draft' } })
    expect(byId(12)?.result).toEqual({ state: 'ready', revision: 2 })
    expect(byId(13)?.result).toEqual({ state: 'open', revision: 2 })
    expect(byId(14)?.result).toEqual({ png: 'draft 64' })
    expect(byId(15)?.error).toMatchObject({ message: expect.stringContaining('unknown kit tool') })
    expect(byId(16)?.error).toMatchObject({ message: expect.stringContaining('keeps no drafts') })
    // Diagnostics of the document or the draft; an editor whose kit cannot check refuses, never answers none.
    expect(byId(18)?.result).toEqual({ diagnostics: [expect.objectContaining({ code: 'slide.on-document' })] })
    expect(byId(19)?.result).toEqual({ diagnostics: [expect.objectContaining({ code: 'slide.on-draft' })] })
    expect(byId(20)?.error).toMatchObject({ message: expect.stringContaining('cannot check documents') })
    // A draft is never saved; a live run saves by default.
    expect(calls).toEqual([
      ['run', 1, false, { draft: true }],
      ['run', 1, true, {}],
    ])
    // Only the live run that saves records the version before it, and before it runs.
    expect(beforeWrites).toEqual([1])
    withdraw()
    withdrawPlain()
  })

  it("runs a host feature's change as the host's, and an agent's as the agent's", async () => {
    const { registerBridgeEditor } = await import('./kitBridge')
    const options: unknown[] = []
    const withdraw = registerBridgeEditor({
      path: 'data/Leads.ktable',
      kitId: 'kit.table',
      revision: () => 1,
      dirty: () => false,
      inspect: () => ({ path: 'data/Leads.ktable', summary: '1 table', dirty: true, canUndo: false, canRedo: false, details: {} }),
      commands: async () => [],
      run: async (_steps, _save, given) => {
        options.push(given)
        return { completed: [], saved: false }
      },
      preview: async () => '',
    })
    const stream = FakeEventSource.streams.at(-1)!
    stream.emit({ method: 'bridge.ready', params: { session: 9 } })
    const run = (id: number, args: Record<string, unknown>) =>
      stream.emit({ id, method: 'kit/call', params: { path: 'data/Leads.ktable', kit: 'kit.table', tool: 'run', arguments: { steps: [{ command: 'record.add' }], save: false, ...args } } })
    run(41, { origin: 'system', originLabel: 'scenario' })
    await settle()
    run(42, {})
    await settle()
    expect(options).toEqual([{ origin: 'system', originLabel: 'scenario' }, {}])
    withdraw()
  })

  it("tells the editor that a host's steps are in the form the kit's tools list, and says it of no agent's", async () => {
    const { registerBridgeEditor } = await import('./kitBridge')
    const options: unknown[] = []
    const withdraw = registerBridgeEditor({
      path: 'data/Leads.ktable',
      kitId: 'kit.table',
      revision: () => 1,
      dirty: () => false,
      inspect: () => ({ path: 'data/Leads.ktable', summary: '1 table', dirty: true, canUndo: false, canRedo: false, details: {} }),
      commands: async () => [],
      run: async (_steps, _save, given) => {
        options.push(given)
        return { completed: [], saved: false }
      },
      preview: async () => '',
    })
    const stream = FakeEventSource.streams.at(-1)!
    stream.emit({ method: 'bridge.ready', params: { session: 9 } })
    const run = (id: number, args: Record<string, unknown>) =>
      stream.emit({ id, method: 'kit/call', params: { path: 'data/Leads.ktable', kit: 'kit.table', tool: 'run', arguments: { steps: [{ command: 'record.add' }], save: false, ...args } } })
    run(51, { origin: 'system', originLabel: 'mail', form: 'published' })
    await settle()
    run(52, { form: 'published' })
    await settle()
    expect(options).toEqual([{ origin: 'system', originLabel: 'mail', form: 'published' }, {}])
    withdraw()
  })

  it("reads the part an agent's inspect names, on the document and on its draft", async () => {
    const { registerBridgeEditor } = await import('./kitBridge')
    const seen: unknown[] = []
    const withdraw = registerBridgeEditor({
      path: 'books/a.xlsx',
      kitId: 'kit.sheet',
      revision: () => 1,
      dirty: () => false,
      inspect: async (options) => {
        seen.push(options)
        const part = options?.context?.part
        if (part?.id === 'sheet:9') throw Object.assign(new Error('there is no sheet:9'), { data: { code: 'not-found' } })
        return { path: 'books/a.xlsx', summary: '', dirty: false, canUndo: false, canRedo: false, details: { sheet: part?.id ?? 'sheet:1' } }
      },
      commands: async () => [],
      run: async () => ({ completed: [], saved: false }),
      preview: async () => '',
    })
    const stream = FakeEventSource.streams.at(-1)!
    stream.emit({ method: 'bridge.ready', params: { session: 9 } })
    const inspect = (id: number, args: Record<string, unknown>) => stream.emit({ id, method: 'kit/call', params: { path: 'books/a.xlsx', kit: 'kit.sheet', tool: 'inspect', arguments: args } })
    // As the runtime sends a `target` (kition-kits `inspect`): the part as the kit's context takes it, and its number.
    inspect(31, { target: { id: 'sheet:2' }, context: { part: { id: 'sheet:2' } } })
    inspect(32, { target: { slide: 3 }, context: { part: { slide: 3 } }, part: 3, draft: true })
    inspect(33, {})
    inspect(34, { context: { part: { id: 'sheet:9' } } })
    await settle()
    await settle()
    const byId = (id: number) => posted.find((entry) => entry.message.id === id)?.message
    expect(seen).toEqual([{ context: { part: { id: 'sheet:2' } } }, { draft: true, context: { part: { slide: 3 } }, part: 3 }, {}, { context: { part: { id: 'sheet:9' } } }])
    expect(byId(31)?.result).toMatchObject({ document: { details: { sheet: 'sheet:2' } } })
    expect(byId(33)?.result).toMatchObject({ document: { details: { sheet: 'sheet:1' } } })
    // A part the document has not is refused, as the runtime asks whether it is there.
    expect(byId(34)?.error).toMatchObject({ message: expect.stringContaining('sheet:9') })
    withdraw()
  })

  it("runs the agent's object-model calls on the editor's model and keeps refusal codes", async () => {
    const { registerBridgeEditor } = await import('./kitBridge')
    const batches: unknown[] = []
    const refusal = Object.assign(new Error('op 1 failed'), { data: { code: 'not-found', index: 1, message: 'op 1 failed' } })
    const withdraw = registerBridgeEditor({
      path: 'talks/m.kslide',
      kitId: 'kit.slide',
      revision: () => 1,
      dirty: () => false,
      inspect: () => ({ path: 'talks/m.kslide', summary: '', dirty: false, canUndo: false, canRedo: false, details: {} }),
      commands: async () => [],
      run: async () => ({ completed: [], saved: false }),
      preview: async () => '',
      model: {
        describe: async () => ({ root: 'Presentation', types: {} }),
        batch: async (request, options) => {
          batches.push([request, options])
          if (request.ops.some((op) => op.target === 'missing')) throw refusal
          return { refs: {}, results: request.ops.map(() => null), loaded: [], version: new ArrayBuffer(2) }
        },
        onDraft: false,
      },
      save: async () => true,
    })
    const withoutModel = registerBridgeEditor({
      path: 'art/n.kdesign',
      kitId: 'kit.design',
      revision: () => 1,
      dirty: () => false,
      inspect: () => ({ path: 'art/n.kdesign', summary: '', dirty: false, canUndo: false, canRedo: false, details: {} }),
      commands: async () => [],
      run: async () => ({ completed: [], saved: false }),
      preview: async () => '',
    })
    const stream = FakeEventSource.streams.at(-1)!
    stream.emit({ method: 'bridge.ready', params: { session: 9 } })
    const call = (id: number, tool: string, args: Record<string, unknown> = {}, path = 'talks/m.kslide', kit = 'kit.slide') => stream.emit({ id, method: 'kit/call', params: { path, kit, tool, arguments: args } })
    const set = { op: 'set', target: 'root', field: 'title', value: 'Q3' }
    call(21, 'describe')
    call(22, 'batch', { origin: { kind: 'agent', principal: 'local' }, ops: [], load: [{ target: 'root' }] })
    call(23, 'batch', { ops: [set], load: [], save: true })
    call(24, 'batch', { ops: [set, { op: 'set', target: 'missing', field: 'title', value: 'x' }], load: [] })
    call(25, 'batch', { ops: [set], load: [], draft: true })
    call(26, 'describe', {}, 'art/n.kdesign', 'kit.design')
    await settle()
    await settle()
    const byId = (id: number) => posted.find((entry) => entry.message.id === id)?.message
    expect(byId(21)?.result).toEqual({ root: 'Presentation', types: {} })
    // Reading writes nothing and is not an agent edit.
    expect(byId(22)?.result).toEqual({ refs: {}, results: [], loaded: [], saved: false })
    expect(byId(23)?.result).toEqual({ refs: {}, results: [null], loaded: [], saved: true })
    expect(byId(24)?.error).toEqual({ code: -32000, message: 'op 1 failed', data: { code: 'not-found', index: 1, message: 'op 1 failed' } })
    // No draft batches on a kit that cannot run them, and none reach the document.
    expect(byId(25)?.error).toMatchObject({ data: { code: 'unsupported' } })
    expect(byId(26)?.error).toMatchObject({ message: expect.stringContaining('no object model'), data: { code: 'unsupported' } })
    expect(batches).toHaveLength(3)
    expect(batches[0]).toEqual([{ origin: { kind: 'agent', principal: 'local' }, ops: [], load: [{ target: 'root' }] }, {}])
    withdraw()
    withoutModel()
  })

  it("tells the editor who asked for a save: the agent's batch, or the person's Save before closing", async () => {
    const { registerBridgeEditor, saveOpenEditor } = await import('./kitBridge')
    const saves: string[] = []
    const withdraw = registerBridgeEditor({
      path: 'talks/s.kslide',
      kitId: 'kit.slide',
      revision: () => 1,
      dirty: () => true,
      inspect: () => ({ path: 'talks/s.kslide', summary: '', dirty: true, canUndo: false, canRedo: false, details: {} }),
      commands: async () => [],
      run: async () => ({ completed: [], saved: false }),
      preview: async () => '',
      model: { describe: async () => ({}), batch: async () => ({ refs: {}, results: [null], loaded: [] }), onDraft: false },
      save: async (by) => {
        saves.push(by)
        return true
      },
    })
    const stream = FakeEventSource.streams.at(-1)!
    stream.emit({ method: 'bridge.ready', params: { session: 10 } })
    stream.emit({ id: 31, method: 'kit/call', params: { path: 'talks/s.kslide', kit: 'kit.slide', tool: 'batch', arguments: { ops: [{ op: 'set', target: 'root', field: 'title', value: 'Q4' }], load: [], save: true } } })
    await settle()
    await settle()
    expect(saves).toEqual(['agent'])
    await expect(saveOpenEditor('talks/s.kslide')).resolves.toBe(true)
    expect(saves).toEqual(['agent', 'person'])
    withdraw()
  })

  // Case: regressions/issue-bridge-editor-capabilities.
  it('says what an open editor can do, and answers the runtime what it asks for that', async () => {
    const { registerBridgeEditor } = await import('./kitBridge')
    const document = { summary: '', dirty: false, canUndo: false, canRedo: false, details: {} }
    const ran: unknown[] = []
    const asked: unknown[] = []
    const withdraw = registerBridgeEditor({
      path: 'notes/c.docx',
      kitId: 'kit.doc',
      revision: () => 1,
      dirty: () => false,
      capabilities: ['context', 'changes', 'premises', 'outputs', 'step-names'],
      inspect: () => ({ path: 'notes/c.docx', ...document }),
      commands: async () => [],
      run: async (steps) => {
        ran.push(steps)
        return steps[0].command === 'file.close'
          ? { completed: [{ command: 'file.close', changed: false, result: { closed: true } }], saved: false, closed: true, notRun: 1 }
          : { completed: [{ command: 'shape.add', changed: true, result: null, as: 'box', id: 'shape:4' }], saved: true }
      },
      preview: async () => '',
      follow: { version: async () => 'v2', changes: async (since) => ({ changes: { since }, version: 'v2' }) },
      premise: async (method, params) => {
        asked.push([method, params])
        return null
      },
      takeOutput: async (output, options) => new TextEncoder().encode(`${output}${options?.draft ? ' draft' : ''}`).buffer as ArrayBuffer,
    })
    const plain = registerBridgeEditor({
      path: 'art/p.kdesign',
      kitId: 'kit.design',
      revision: () => 1,
      dirty: () => false,
      inspect: () => ({ path: 'art/p.kdesign', ...document }),
      commands: async () => [],
      run: async () => ({ completed: [], saved: false }),
      preview: async () => '',
    })
    const stream = FakeEventSource.streams.at(-1)!
    stream.emit({ method: 'bridge.ready', params: { session: 12 } })
    const call = (id: number, tool: string, args: Record<string, unknown> = {}, path = 'notes/c.docx', kit = 'kit.doc') => stream.emit({ id, method: 'kit/call', params: { path, kit, tool, arguments: args } })
    stream.emit({ id: 41, method: 'kit/documents', params: {} })
    call(42, 'version')
    call(43, 'changes', { since: 'v1' })
    call(44, 'premise', { method: 'plan', params: { steps: [] } })
    call(45, 'take_output', { output: 'out-1', draft: true })
    const step = { command: 'shape.add', params: { size: 2 }, context: { targets: ['shape:3'] }, as: 'box' }
    call(46, 'run', { steps: [step] })
    call(47, 'run', { steps: [{ command: 'file.close' }, step] })
    const tools = ['version', 'changes', 'premise', 'take_output']
    tools.forEach((tool, index) => call(50 + index, tool, {}, 'art/p.kdesign', 'kit.design'))
    await settle()
    await settle()
    const byId = (id: number) => posted.find((entry) => entry.message.id === id)?.message
    expect(byId(41)?.result).toMatchObject({
      documents: [{ path: 'notes/c.docx', capabilities: ['context', 'changes', 'premises', 'outputs', 'step-names'] }, { path: 'art/p.kdesign' }],
    })
    expect(byId(42)?.result).toEqual({ version: 'v2' })
    expect(byId(43)?.result).toEqual({ changes: { since: 'v1' }, version: 'v2' })
    // The kit's "nothing to say" stays that, not an empty answer.
    expect(byId(44)).toHaveProperty('result', null)
    expect(asked).toEqual([['plan', { steps: [] }]])
    expect(byId(45)?.result).toEqual({ data: btoa('out-1 draft') })
    // A step reaches the editor with its context and its name, and the name's id comes back.
    expect(ran[0]).toEqual([step])
    expect(byId(46)?.result).toMatchObject({ completed: [{ as: 'box', id: 'shape:4' }], saved: true, document: { path: 'notes/c.docx' } })
    // A run that closed the document says so, and nothing is read from it after.
    expect(byId(47)?.result).toEqual({ completed: [{ command: 'file.close', changed: false, result: { closed: true } }], saved: false, closed: true, notRun: 1 })
    for (const [index] of tools.entries()) expect(byId(50 + index)?.error).toMatchObject({ data: { code: 'unsupported' } })
    withdraw()
    plain()
  })

  // regressions/issue-agent-opens-a-read-file
  it("holds the agent's changes back while Kition asks to quit, once the one under way has ended", async () => {
    const { holdAgentWrites, registerBridgeEditor } = await import('./kitBridge')
    const seen: string[] = []
    let end = () => {}
    const withdraw = registerBridgeEditor({
      path: 'notes/a.md',
      kitId: 'kit.note',
      revision: () => 1,
      dirty: () => false,
      inspect: () => ({ path: 'notes/a.md', summary: '', dirty: false, canUndo: false, canRedo: false, details: {} }),
      commands: async () => [],
      run: async ([step]) => {
        seen.push(step.command)
        if (step.command === 'first') await new Promise<void>((resolve) => { end = resolve })
        return { completed: [], saved: false }
      },
      preview: async () => '',
    })
    const [stream] = FakeEventSource.streams
    stream.emit({ method: 'bridge.ready', params: { session: 9 } })
    const run = (id: number, command: string) => stream.emit({ id, method: 'kit/call', params: { path: 'notes/a.md', kit: 'kit.note', tool: 'run', arguments: { steps: [{ command }], save: false } } })
    const answered = (id: number) => posted.some((entry) => entry.message.id === id)
    try {
      run(1, 'first')
      await settle()
      const holding = holdAgentWrites()
      run(2, 'second')
      await settle()
      expect(seen).toEqual(['first'])
      end()
      const resume = await holding
      await settle()
      expect(answered(1), 'the step under way ends').toBe(true)
      expect(seen, 'the next one waits').toEqual(['first'])
      // Which documents are open is still answered.
      stream.emit({ id: 3, method: 'kit/documents', params: {} })
      await settle()
      expect(answered(3)).toBe(true)

      // Held twice, it goes on after both.
      const again = await holdAgentWrites()
      resume?.()
      resume?.()
      await settle()
      expect(seen).toEqual(['first'])
      again?.()
      await settle()
      expect(seen).toEqual(['first', 'second'])
      expect(answered(2)).toBe(true)

      // A step that does not end holds nothing back.
      run(4, 'first')
      await settle()
      await expect(holdAgentWrites(5)).resolves.toBeNull()
      end()
      run(5, 'third')
      await settle()
      expect(seen).toEqual(['first', 'second', 'first', 'third'])
    } finally {
      withdraw()
    }
  })

  it("makes no change the runtime gave up on while it was held", async () => {
    const { holdAgentWrites, registerBridgeEditor } = await import('./kitBridge')
    const run = vi.fn(async () => ({ completed: [], saved: false }))
    const withdraw = registerBridgeEditor({
      path: 'notes/b.md',
      kitId: 'kit.note',
      revision: () => 1,
      dirty: () => false,
      inspect: () => ({ path: 'notes/b.md', summary: '', dirty: false, canUndo: false, canRedo: false, details: {} }),
      commands: async () => [],
      run,
      preview: async () => '',
    })
    const [stream] = FakeEventSource.streams
    stream.emit({ method: 'bridge.ready', params: { session: 9 } })
    const now = vi.spyOn(Date, 'now')
    try {
      const resume = await holdAgentWrites()
      now.mockReturnValue(1_000)
      stream.emit({ id: 1, method: 'kit/call', params: { path: 'notes/b.md', kit: 'kit.note', tool: 'run', arguments: { steps: [{ command: 'late' }] } } })
      stream.emit({ id: 2, method: 'kit/call', params: { path: 'notes/b.md', kit: 'kit.note', tool: 'run', arguments: { steps: [{ command: 'behind it' }] } } })
      await settle()
      now.mockReturnValue(1_000 + 130_000)
      resume?.()
      await settle()
      expect(run).not.toHaveBeenCalled()
      expect(posted.find((entry) => entry.message.id === 1)?.message.error).toMatchObject({ message: expect.stringContaining('was not changed') })
      // Nor the one that waited behind it: it came when the runtime still waited for both.
      expect(posted.find((entry) => entry.message.id === 2)?.message.error).toMatchObject({ message: expect.stringContaining('was not changed') })
      stream.emit({ id: 3, method: 'kit/call', params: { path: 'notes/b.md', kit: 'kit.note', tool: 'run', arguments: { steps: [{ command: 'asked again' }] } } })
      await settle()
      expect(run).toHaveBeenCalledOnce()
    } finally {
      now.mockRestore()
      withdraw()
    }
  })

  it('says which documents are open for the agent alone, and tells the window of the agent\'s use and edits of them', async () => {
    const { agentUse, onAgentWrite, registerBridgeEditor, reportBridgeChange, setUnseenDocuments } = await import('./kitBridge')
    let finish = () => {}
    const reading = new Promise<void>((resolve) => (finish = resolve))
    const editor = (path: string) => ({
      path,
      kitId: 'kit.note',
      revision: () => 1,
      dirty: () => false,
      inspect: async () => (await reading, { path, summary: '', dirty: false, canUndo: false, canRedo: false, details: {} }),
      commands: async () => [],
      run: async () => ({ completed: [], saved: true }),
      preview: async () => '',
      draft: { ready: async () => ({}) as never, reopen: async () => ({}) as never },
    })
    const withdraw = ['tab.md', 'read.md', 'closed.md'].map((path) => registerBridgeEditor(editor(path)))
    setUnseenDocuments(new Map([['read.md', { closedByPerson: false }], ['closed.md', { closedByPerson: true }]]))
    const written: string[] = []
    const stop = onAgentWrite((path) => written.push(path))
    const [stream] = FakeEventSource.streams.slice(-1)
    stream.emit({ method: 'bridge.ready', params: { session: 9 } })
    const call = (id: number, path: string, tool: string, args: Record<string, unknown>) => stream.emit({ id, method: 'kit/call', params: { path, kit: 'kit.note', tool, arguments: args } })

    stream.emit({ id: 1, method: 'kit/documents', params: {} })
    await settle()
    const documents = (posted.find((entry) => entry.message.id === 1)?.message.result as { documents: Array<Record<string, unknown>> }).documents
    expect(documents.map(({ path, shown, closedByPerson }) => ({ path, shown, closedByPerson }))).toEqual([
      { path: 'tab.md', shown: undefined, closedByPerson: undefined },
      { path: 'read.md', shown: false, closedByPerson: undefined },
      { path: 'closed.md', shown: false, closedByPerson: true },
    ])

    expect(agentUse('read.md')).toBeNull()
    call(2, 'read.md', 'inspect', {})
    await settle()
    expect(agentUse('read.md')).toMatchObject({ running: true })
    finish()
    await settle()
    expect(agentUse('read.md')).toMatchObject({ running: false, last: expect.any(Number) })

    // A document the agent only read that changes by itself (a host's own change) is not the agent's edit.
    reportBridgeChange({ path: 'read.md', revision: 2, by: 'agent' })
    expect(written).toEqual([])
    call(3, 'read.md', 'run', { steps: [{ command: 'text.append' }] })
    await settle()
    expect(written).toEqual([])
    reportBridgeChange({ path: 'read.md', revision: 3, by: 'person' })
    expect(written).toEqual([])
    reportBridgeChange({ path: 'read.md', revision: 4, by: 'agent' })
    expect(written).toEqual(['read.md'])
    // A draft is no change of the document, and the person reviews it in its editor.
    call(4, 'closed.md', 'run', { steps: [{ command: 'text.append' }], draft: true })
    await settle()
    expect(written).toEqual(['read.md', 'closed.md'])

    withdraw.forEach((each) => each())
    expect(agentUse('read.md')).toBeNull()
    setUnseenDocuments(new Map())
    stop()
  })
})
