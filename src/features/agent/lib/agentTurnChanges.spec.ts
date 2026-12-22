import { afterEach, beforeAll, describe, expect, it } from 'vitest'

import type { AgentSessionEventsSessionEvent } from '@/api/generated/agent-session-events'
import { setCurrentLocale } from '@/i18n'
import { installKitCatalog, type KitManifest } from '@/lib/kitCatalog'
import { applySessionEvent, emptyAgentSessionView, type AgentTurnView } from './agentSessionView'
import {
  agentChangesScope, agentChangesSummary, agentLocateView, agentSessionChangedPaths, agentSessionChanges, agentTurnChanges,
} from './agentTurnChanges'

type Body = { type: string } & Record<string, unknown>

// A kit no build ships, so nothing here leans on a real kit's manifest.
const INK: KitManifest = {
  id: 'kit.ink',
  name: 'Ink',
  engine: { module: 'ink_engine', class: 'InkFile' },
  formats: [{ id: 'ink', extensions: ['kink'], role: 'edit' }],
  agent: { prefix: 'ink' },
}
beforeAll(() => installKitCatalog([INK]))
afterEach(async () => { await setCurrentLocale('en-US') })

const START = Date.parse('2026-05-29T00:00:00.000Z')

function turnsOf(bodies: Body[]): AgentTurnView[] {
  const list = [{ type: 'turn/start', turn: 1 }, ...bodies]
    .map((body, index) => ({ seq: index, at: START + index * 1000, ...body }) as AgentSessionEventsSessionEvent)
  return list.reduce(applySessionEvent, emptyAgentSessionView()).turns
}

const turnOf = (bodies: Body[]) => turnsOf(bodies)[0]
const call = (callId: string, name: string, args: unknown): Body => ({ type: 'tool/call', callId, name, arguments: args })
const result = (callId: string, name: string, output: unknown): Body => ({
  type: 'tool/result', callId, name, isError: false, content: [], value: { name, summary: 'Ran it', output },
})
const failure = (callId: string, name: string): Body => ({
  type: 'tool/result', callId, name, isError: true, content: [{ type: 'text', text: 'refused' }],
})
const ran = (callId: string, name: string, args: unknown, output: unknown = {}): Body[] => [call(callId, name, args), result(callId, name, output)]

describe('agentTurnChanges', () => {
  it('groups the turn by document, in the order each was first written, and skips reads and failed writes', () => {
    const turn = turnOf([
      ...ran('r1', 'ink_inspect', { path: 'Decks/Launch.kink' }),
      ...ran('k1', 'ink_run', { path: 'Decks/Launch.kink', steps: [{ command: 'page.setBackground' }, { command: 'text.setSize' }] }),
      ...ran('w1', 'document_write', { path: 'Docs/Notes.md' }, { path: 'Docs/Notes.md' }),
      ...ran('k2', 'ink_run', { path: 'Decks/Launch.kink', steps: [{ command: 'text.setSize' }, { command: 'shape.add' }] }),
      call('k3', 'ink_run', { path: 'Decks/Other.kink', steps: [{ command: 'shape.add' }] }), failure('k3', 'ink_run'),
    ])
    const changes = agentTurnChanges(turn)
    expect(changes.map((each) => each.path)).toEqual(['Decks/Launch.kink', 'Docs/Notes.md'])
    expect(changes[0]).toMatchObject({ kit: 'ink', mode: 'live', commands: ['page.setBackground', 'text.setSize', 'shape.add'] })
    expect(changes[1]).toMatchObject({ mode: 'live', rewritten: true, commands: [] })
    expect(changes[0].firstAt).toBeLessThan(changes[0].lastAt)
  })

  it('reads the receipts: objects to locate, how many changed (with what a receipt left out), and the parts', () => {
    const turn = turnOf(ran('k1', 'ink_run', {
      path: 'Launch.kink', target: { page: 3 }, steps: [{ command: 'shape.add', params: { range: 'B2:C4' } }],
    }, {
      completed: [{ command: 'shape.add' }],
      changes: {
        created: [{ id: 41, type: 'Shape' }],
        changed: [{ id: 'p3', type: 'Page' }, { id: 41, type: 'Shape' }],
        moved: [],
        deleted: [{ id: 'old', type: 'Shape' }],
        truncated: { changed: 2 },
      },
    }))
    const [changes] = agentTurnChanges(turn)
    expect(changes.objects).toEqual([{ id: '41', type: 'Shape' }, { id: 'p3', type: 'Page' }])
    expect(changes.changeCount).toBe(6)
    expect(changes.parts).toEqual([{ noun: 'page', value: 3 }])
    expect(agentChangesScope(changes, 'en-US')).toBe('Page 3 · B2:C4 · 6 changes')
    expect(agentLocateView(changes)).toEqual({ objectId: '41', page: 3, cell: 'B2' })
  })

  it('locates by the objects the steps acted on when no receipt names any, and opens only when nothing is named', () => {
    const [withOn] = agentTurnChanges(turnOf(ran('k1', 'ink_run', {
      path: 'Launch.kink', steps: [{ command: 'shape.upper', on: ['s1', 's2'], at: { part: { pageId: 7 } } }],
    }, { changes: null, changesUnavailable: 'no object model' })))
    expect(withOn.changeCount).toBeNull()
    expect(agentLocateView(withOn)).toEqual({ objectId: 's1' })
    expect(agentChangesScope(withOn, 'en-US')).toBe('Page id 7')

    const [bare] = agentTurnChanges(turnOf(ran('w1', 'apply_patch', {}, { file_ops: [{ path: 'Docs/A.md' }] })))
    expect(agentLocateView(bare)).toBeNull()
  })

  it('marks a document written only to the agent\'s draft, and live once any write reached the document', () => {
    const draftOnly = agentTurnChanges(turnOf(ran('k1', 'ink_run', { path: 'A.kink', draft: true, steps: [{ command: 'a.b' }] }, { draft: true })))
    expect(draftOnly[0].mode).toBe('draft')
    const mixed = agentTurnChanges(turnOf([
      ...ran('k1', 'ink_run', { path: 'A.kink', draft: true, steps: [{ command: 'a.b' }] }, { draft: true }),
      ...ran('k2', 'ink_batch', { path: 'A.kink', ops: [{ op: 'set' }] }, { changes: { created: [], changed: [{ id: 'x', type: 'T' }], moved: [], deleted: [] } }),
    ]))
    expect(mixed[0].mode).toBe('live')
  })

  it('reads the draft from the answer when the call did not name it: `draft` is its state', () => {
    const steps = [{ command: 'a.b' }]
    const onDraft = (state: string) => ran('k1', 'ink_run', { path: 'A.kink', steps }, { draft: { state, version: '7' } })
    for (const state of ['open', 'ready']) expect(agentTurnChanges(turnOf(onDraft(state)))[0].mode).toBe('draft')
    expect(agentTurnChanges(turnOf(ran('k1', 'ink_run', { path: 'A.kink', steps }, { saved: true })))[0].mode).toBe('live')
  })

  it('lists every document of the session once', () => {
    const turns = turnsOf([
      ...ran('k1', 'ink_run', { path: 'A.kink', steps: [{ command: 'a.b' }] }),
      { type: 'turn/end', turn: 1, reason: 'completed' },
      { type: 'turn/start', turn: 2 },
      ...ran('k2', 'ink_create', { path: 'B.kink' }, { path: 'B.kink' }),
      ...ran('k3', 'ink_run', { path: 'A.kink', steps: [{ command: 'a.c' }] }),
    ])
    expect(agentSessionChangedPaths(turns)).toEqual(['A.kink', 'B.kink'])
  })

  it('gathers a whole session into one card, a document once with every turn\'s commands', () => {
    const turns = turnsOf([
      ...ran('k1', 'ink_run', { path: 'A.kink', steps: [{ command: 'a.b' }] }, { completed: [{ command: 'a.b', summary: 'Added a title' }] }),
      { type: 'turn/end', turn: 1, reason: 'completed' },
      { type: 'turn/start', turn: 2 },
      ...ran('k2', 'ink_create', { path: 'B.kink' }, { path: 'B.kink' }),
      ...ran('k3', 'ink_run', { path: 'A.kink', steps: [{ command: 'a.c' }] }),
    ])
    const changes = agentSessionChanges(turns)
    expect(changes.map((each) => each.path)).toEqual(['A.kink', 'B.kink'])
    expect(changes[0]).toMatchObject({ commands: ['a.b', 'a.c'], summaries: ['Added a title'], mode: 'live' })
    expect(changes[1]).toMatchObject({ created: true })
    expect(agentSessionChanges([])).toEqual([])
  })

  it('keeps when each write of a document ran for a whole session, so its Undo is matched to them', () => {
    const turns = turnsOf([
      ...ran('k1', 'ink_run', { path: 'A.kink', steps: [{ command: 'a.b' }] }),
      { type: 'turn/end', turn: 1, reason: 'completed' },
      { type: 'turn/start', turn: 2 },
      ...ran('k2', 'ink_run', { path: 'A.kink', steps: [{ command: 'a.c' }] }),
    ])
    const [changes] = agentSessionChanges(turns)
    const runs = turns.flatMap((turn) => turn.toolRuns)
    expect(changes.writes).toEqual(runs.map((run) => ({ from: run.startedAt, to: run.endedAt })))
    expect(agentTurnChanges(turns[0])[0].writes).toBeUndefined()
  })

  it('shows the files an export wrote as made, under the name it wrote them', () => {
    const turn = turnOf([
      ...ran('e1', 'ink_export', { path: 'A.kink', format: 'pdf', to: 'A.pdf' }, {
        files: [{ path: 'A (2).pdf', version: 'abc', created: true }], format: 'pdf', bytes: 10, live: false, draft: false,
      }),
    ])
    expect(agentTurnChanges(turn)).toEqual([expect.objectContaining({ path: 'A (2).pdf', created: true, mode: 'live' })])
    expect(agentSessionChanges([turn]).map((each) => each.path)).toEqual(['A (2).pdf'])
  })

  it('reads a kit write an agent on this computer made through Kition\'s MCP server as the kit\'s', () => {
    // As `external/codex.rs` logs an MCP tool item: `agent_mcp`, titled `<server> · <tool>`, the tool's arguments as
    // `input`, its answer's text as the output.
    const args = { title: 'kition · ink_run', input: { path: 'Decks/Launch.kink', steps: [{ command: 'shape.add' }] } }
    const turn = turnOf([
      { type: 'tool/call', callId: 'm1', name: 'agent_mcp', arguments: args },
      {
        type: 'tool/result', callId: 'm1', name: 'agent_mcp', isError: false, content: [{ type: 'text', text: 'Ran 1 command' }],
        value: { name: 'agent_mcp', summary: 'kition · ink_run', output: 'Ran 1 command' }, meta: { kind: 'agent.tool', agent: 'codex' },
      },
    ])
    expect(agentTurnChanges(turn)).toEqual([expect.objectContaining({
      path: 'Decks/Launch.kink', kit: 'ink', mode: 'live', commands: ['shape.add'], changeCount: null,
    })])
  })
})

describe('agentChangesSummary', () => {
  const run = (output: unknown, args: Record<string, unknown> = {}) =>
    agentTurnChanges(turnOf(ran('k1', 'ink_run', { path: 'A.kink', ...args }, output)))[0]

  it('uses the receipt\'s own sentence when a kit gives one, for the call or for each step', () => {
    expect(agentChangesSummary(run({ summary: 'Made the title larger' }, { steps: [{ command: 'text.setSize' }] }), 'en-US'))
      .toBe('Made the title larger')
    expect(agentChangesSummary(run({ completed: [{ command: 'a', summary: 'Moved the logo' }, { command: 'b', summary: 'Set the background' }] }, {
      steps: [{ command: 'a' }, { command: 'b' }],
    }), 'en-US')).toBe('Moved the logo; Set the background')
  })

  it('falls back to the command names, at most three, then to the kind of write', () => {
    const steps = ['page.setBackground', 'text.setSize', 'shape.add', 'shape.move', 'text.setSize'].map((command) => ({ command }))
    expect(agentChangesSummary(run({}, { steps }), 'en-US')).toBe('Ran page.setBackground, text.setSize, shape.add (+1 more)')
    expect(agentChangesSummary(agentTurnChanges(turnOf(ran('c1', 'ink_create', { path: 'New.kink' }, { path: 'New.kink' })))[0], 'en-US'))
      .toBe('Created the document')
    expect(agentChangesSummary(agentTurnChanges(turnOf(ran('w1', 'document_write', { path: 'A.md' }, { path: 'A.md' })))[0], 'en-US'))
      .toBe('Wrote the file')
    const batch = agentTurnChanges(turnOf(ran('b1', 'ink_batch', { path: 'A.kink', ops: [{ op: 'set' }] }, {
      changes: { created: [], changed: [{ id: 'x', type: 'T' }, { id: 'y', type: 'T' }], moved: [], deleted: [] },
    })))[0]
    expect(agentChangesSummary(batch, 'en-US')).toBe('Changed 2 objects')
  })

  it('reads in the person\'s language', async () => {
    await setCurrentLocale('zh-CN')
    const steps = [{ command: 'text.setSize' }]
    expect(agentChangesSummary(run({ changes: { created: [], changed: [{ id: 'x', type: 'T' }], moved: [], deleted: [] } }, { steps, target: { slide: 2 } }), 'zh-CN'))
      .toBe('执行了 text.setSize')
    expect(agentChangesScope(run({ changes: { created: [], changed: [{ id: 'x', type: 'T' }], moved: [], deleted: [] } }, { steps, target: { slide: 2 } }), 'zh-CN'))
      .toBe('第 2 张幻灯片 · 1 处修改')
  })
})
