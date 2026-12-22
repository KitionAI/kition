import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import type { AgentSessionEventsSessionEvent } from '@/api/generated/agent-session-events'
import { installKitCatalog, type KitManifest } from '@/lib/kitCatalog'
import { applySessionEvent, emptyAgentSessionView, type AgentTurnView } from './agentSessionView'
import { agentTurnKeptVersions } from './agentTurnVersions'

/** Each document's checkpoints, newest first, as the store lists them. */
const store = vi.hoisted(() => ({ checkpoints: new Map<string, unknown[]>() }))
vi.mock('@/features/history/public', () => ({
  documentCheckpoints: vi.fn(async (path: string) => store.checkpoints.get(path) ?? []),
}))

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
beforeEach(() => store.checkpoints.clear())

const START = Date.parse('2026-05-29T00:00:00.000Z')
/** The time of the turn's event at `index` (one a second). */
const at = (index: number) => START + index * 1000

function turnOf(bodies: Body[]): AgentTurnView {
  const list = [{ type: 'turn/start', turn: 1 }, ...bodies]
    .map((body, index) => ({ seq: index, at: at(index), ...body }) as AgentSessionEventsSessionEvent)
  return list.reduce(applySessionEvent, emptyAgentSessionView()).turns[0]
}

const ran = (callId: string, name: string, args: unknown, output: unknown = {}): Body[] => [
  { type: 'tool/call', callId, name, arguments: args },
  { type: 'tool/result', callId, name, isError: false, content: [], value: { name, summary: 'Ran it', output } },
]
const saved = (callId: string, path: string) => ran(callId, 'ink_run', { path, steps: [{ command: 'a.b' }] }, { completed: [], saved: true })

/** The checkpoints of a document a turn saved between `from` and `to`: one before, the agent's in between. */
function kept(from: number, to: number) {
  return [
    { id: 'after', time: to, origin: 'agent', version: 'v3' },
    { id: 'first', time: from, origin: 'agent', version: 'v2' },
    { id: 'before', time: START - 60_000, origin: 'save', version: 'v1' },
  ]
}

describe('agentTurnKeptVersions', () => {
  it('holds when every document the turn changed was saved live and keeps the versions before and after it', async () => {
    store.checkpoints.set('A.kink', kept(at(1), at(2)))
    store.checkpoints.set('B.kink', kept(at(3), at(4)))
    expect(await agentTurnKeptVersions(turnOf([...saved('k1', 'A.kink'), ...saved('k2', 'B.kink')]))).toBe(true)
  })

  it('does not hold when one document the turn changed keeps no versions', async () => {
    store.checkpoints.set('A.kink', kept(at(1), at(2)))
    const turn = turnOf([...saved('k1', 'A.kink'), ...ran('w1', 'document_write', { path: 'notes.txt' }, { path: 'notes.txt' })])
    expect(await agentTurnKeptVersions(turn)).toBe(false)
  })

  it('does not hold for a write left unsaved, a draft, a file made or a turn that changed nothing', async () => {
    store.checkpoints.set('A.kink', kept(at(1), at(2)))
    const unsaved = ran('k2', 'ink_run', { path: 'A.kink', steps: [{ command: 'a.c' }], save: false }, { completed: [], saved: false })
    expect(await agentTurnKeptVersions(turnOf([...saved('k1', 'A.kink'), ...unsaved]))).toBe(false)
    const draft = ran('k1', 'ink_run', { path: 'A.kink', draft: true, steps: [{ command: 'a.b' }] }, { completed: [], draft: true, saved: false })
    expect(await agentTurnKeptVersions(turnOf(draft))).toBe(false)
    const answeredDraft = ran('k3', 'ink_run', { path: 'A.kink', steps: [{ command: 'a.b' }] }, { completed: [], draft: { state: 'open', version: '7' }, saved: true })
    expect(await agentTurnKeptVersions(turnOf([...saved('k1', 'A.kink'), ...answeredDraft]))).toBe(false)
    const made = ran('c1', 'ink_create', { path: 'New.kink' }, { path: 'New.kink' })
    expect(await agentTurnKeptVersions(turnOf([...saved('k1', 'A.kink'), ...made]))).toBe(false)
    expect(await agentTurnKeptVersions(turnOf(ran('r1', 'ink_inspect', { path: 'A.kink' })))).toBe(false)
  })

  it('takes only the turn\'s saved writes for its own: a read of a document another chat saved meanwhile is not', async () => {
    // Another chat saved A.kink at 1 s; this turn only loads it (a batch with no ops) at 2 s, and saves B.kink at 10 s.
    store.checkpoints.set('A.kink', kept(at(1), at(1)))
    store.checkpoints.set('B.kink', kept(at(9), at(10)))
    const load = ran('b1', 'ink_batch', { path: 'A.kink', ops: [], load: [{ id: 'x' }] }, { results: [], saved: false })
    const turn = turnOf([...load, ...ran('pad', 'ink_inspect', { path: 'B.kink' }), ...ran('pad2', 'ink_inspect', { path: 'B.kink' }),
      ...ran('pad3', 'ink_inspect', { path: 'B.kink' }), ...saved('k1', 'B.kink')])
    expect(await agentTurnKeptVersions(turn)).toBe(true)
    // Were the load counted as this turn's change of A.kink, the other chat's checkpoint would be taken for this turn's.
    const { documentCheckpoints } = await import('@/features/history/public')
    expect(vi.mocked(documentCheckpoints).mock.calls.map(([path]) => path)).not.toContain('A.kink')
  })

  it('does not hold when the document changed after the turn', async () => {
    store.checkpoints.set('A.kink', [{ id: 'later', time: at(30), origin: 'save', version: 'v4' }, ...kept(at(1), at(2))])
    expect(await agentTurnKeptVersions(turnOf(saved('k1', 'A.kink')))).toBe(false)
  })

  it('reads the checkpoints in the turn\'s workspace', async () => {
    store.checkpoints.set('A.kink', kept(at(1), at(2)))
    const { documentCheckpoints } = await import('@/features/history/public')
    await agentTurnKeptVersions(turnOf(saved('k1', 'A.kink')), { expectedRoot: '/work/one' })
    expect(documentCheckpoints).toHaveBeenLastCalledWith('A.kink', { expectedRoot: '/work/one' })
  })
})
