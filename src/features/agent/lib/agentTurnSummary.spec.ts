import { afterEach, beforeAll, describe, expect, it } from 'vitest'

import type { AgentSessionEventsSessionEvent } from '@/api/generated/agent-session-events'
import { setCurrentLocale } from '@/i18n'
import { installKitCatalog, type KitManifest } from '@/lib/kitCatalog'
import { buildAgentRunLogItems } from './agentTimeline'
import { applySessionEvent, emptyAgentSessionView, type AgentTurnView } from './agentSessionView'
import { buildAgentTurnSummary, describeAgentToolStep, formatAgentDuration } from './agentTurnSummary'

type Body = { type: string } & Record<string, unknown>

// A kit no build ships, so nothing here leans on a real kit's manifest.
const INK: KitManifest = {
  id: 'kit.ink',
  name: 'Ink',
  engine: { module: 'ink_engine', class: 'InkFile' },
  formats: [{ id: 'ink', extensions: ['kink'], role: 'edit' }],
  agent: { prefix: 'ink' },
}
// Each test file has its own modules, so the catalog of the other files stays the shipped one.
beforeAll(() => installKitCatalog([INK]))
afterEach(async () => { await setCurrentLocale('en-US') })

const START = Date.parse('2026-05-29T00:00:00.000Z')

/** The one turn of a log made of `bodies` after `turn/start`, one second apart. */
function turnOf(bodies: Body[]): AgentTurnView {
  const list = [{ type: 'turn/start', turn: 1 }, ...bodies]
    .map((body, index) => ({ seq: index, at: START + index * 1000, ...body }) as AgentSessionEventsSessionEvent)
  return list.reduce(applySessionEvent, emptyAgentSessionView()).turns[0]
}

const step = (n: number): Body => ({ type: 'step/start', turn: 1, step: n })
const call = (callId: string, name: string, args: unknown = {}): Body => ({ type: 'tool/call', callId, name, arguments: args })
const result = (callId: string, name: string, output: unknown): Body => ({
  type: 'tool/result', callId, name, isError: false, content: [], value: { name, summary: 'Done', output },
})
const failure = (callId: string, name: string, message: string): Body => ({
  type: 'tool/result', callId, name, isError: true, content: [{ type: 'text', text: message }],
})
const ran = (callId: string, name: string, args: unknown, output: unknown = {}): Body[] => [call(callId, name, args), result(callId, name, output)]
const end = (reason: string): Body => ({ type: 'turn/end', turn: 1, reason })

function summaryOf(turn: AgentTurnView, busy = false) {
  return buildAgentTurnSummary({ turn, items: buildAgentRunLogItems({ turn, busy, locale: 'en-US' }), busy, locale: 'en-US' })
}

describe('buildAgentTurnSummary', () => {
  const tenSteps = turnOf([
    step(1),
    ...ran('r1', 'document_read', { path: 'Docs/Brief.md' }),
    ...ran('r2', 'ink_inspect', { path: 'Launch.kink' }),
    ...ran('r3', 'document_read', { path: 'Docs/Brief.md' }),
    ...ran('k1', 'ink_run', { path: 'Launch.kink', steps: [{ command: 'shape.add' }, { command: 'text.insert' }] }),
    ...ran('k2', 'ink_run', { path: 'Launch.kink', steps: [{ command: 'shape.move' }] }),
    ...ran('k3', 'ink_run', { path: 'Launch.kink', steps: [{ command: 'shape.add' }, { command: 'text.insert' }, { command: 'page.add' }] }),
    ...ran('s1', 'web_search', { query: 'launch checklist' }),
    ...ran('p1', 'update_plan', { plan: [] }),
    call('w1', 'document_write', { path: 'Docs/Notes.md' }), failure('w1', 'document_write', 'permission denied'),
    call('w2', 'document_write', { path: 'Docs/Other.md' }), failure('w2', 'document_write', 'disk full'),
    end('completed'),
  ])

  it('counts what a finished turn did by kind of step and kit, and how many steps failed', () => {
    const summary = summaryOf(tenSteps)
    expect(summary.state).toBe('done')
    expect(summary.label).toBe('Looked at 2 files, ran 6 Ink commands, searched once, and changed 2 files')
    expect(summary.failed).toBe(2)
    expect(summary.timed).toBe(false)
    expect(summary.endedAt! - summary.startedAt).toBe(22_000)
  })

  it('keeps every step, with no cap on how many', () => {
    const many = turnOf([step(1), ...Array.from({ length: 30 }, (_, index) => ran(`c${index}`, 'fs_read', { path: `f${index}.txt` })).flat(), end('completed')])
    const summary = summaryOf(many)
    expect(summary.steps).toHaveLength(30)
    expect(summary.label).toBe('Looked at 30 files')
    expect(summaryOf(tenSteps).steps).toHaveLength(10)
  })

  it('says what a running turn is doing now, in the present tense', () => {
    const running = turnOf([step(1), ...ran('r1', 'document_read', { path: 'Docs/Brief.md' }), call('k1', 'ink_run', { path: 'Decks/Launch.kink', steps: [] })])
    const summary = summaryOf(running, true)
    expect(summary.state).toBe('running')
    expect(summary.label).toBe('Editing Launch.kink…')
    expect(summary.endedAt).toBeUndefined()
    const thinking = summaryOf(turnOf([step(1), ...ran('r1', 'document_read', { path: 'Docs/Brief.md' })]), true)
    expect(thinking.label).toBe('Thinking…')
  })

  it('writes the reply as the one signal while the reply streams', () => {
    const turn = turnOf([step(1)])
    const items = buildAgentRunLogItems({ turn, busy: true, live: { attemptId: 'a', turn: 1, step: 1, text: 'Drafting', toolArgs: {} }, locale: 'en-US' })
    const summary = buildAgentTurnSummary({ turn, items, busy: true, locale: 'en-US' })
    expect(summary.label).toBe('Writing the reply…')
    expect(summary.steps).toEqual([])
  })

  it('says how long a turn that only answered thought', () => {
    const summary = summaryOf(turnOf([step(1), { type: 'assistant/message', content: 'Hi.', stopReason: 'stop', model: 'm' }, end('completed')]))
    expect(summary.label).toBe('Thought for 3s')
    expect(summary.timed).toBe(true)
    expect(summary.steps).toEqual([])
    expect(summary.outcome).toBeNull()
  })

  it('keeps a failed or unconfirmed outcome in view, and leaves a completed one to the check mark', () => {
    expect(summaryOf(turnOf([step(1), end('failed')])).outcome).toMatchObject({ title: 'Task failed', status: 'failed' })
    expect(summaryOf(turnOf([step(1), end('failed')])).state).toBe('failed')
    expect(summaryOf(turnOf([step(1), end('cancelled')])).state).toBe('stopped')
    expect(summaryOf({ ...turnOf([step(1)]), interrupted: true }).outcome?.title).toBe('Completion not confirmed')
    expect(summaryOf(tenSteps).outcome).toBeNull()
  })

  it('counts a retry down on the line instead of adding a row, and drops it once the step answers', () => {
    const retry = (n: number, delayMs: number): Body => ({
      type: 'llm/retry', retryId: 'r', turn: 1, step: 1, provider: 'openai', mode: 'normal', policyKey: 'engine',
      retry: n, maxRetries: 5, delayMs, failure: { message: 'busy', code: 'rate_limited' },
    })
    const waiting = summaryOf(turnOf([step(1), retry(1, 1000), retry(2, 8000)]), true)
    expect(waiting.retry).toEqual({ attempt: 2, maxRetries: 5, until: START + 3000 + 8000, started: false })
    expect(waiting.steps).toEqual([])
    expect(waiting.label).toBe('Thinking…')
    const answered = summaryOf(turnOf([step(1), retry(1, 1000), { type: 'assistant/message', content: 'Hi.', stopReason: 'stop', model: 'm' }]), true)
    expect(answered.retry).toBeNull()
    expect(summaryOf(turnOf([step(1), retry(1, 1000), end('failed')])).retry).toBeNull()
  })

  it('names an agent on this computer on a finished turn\'s line, and Kition Agent never', () => {
    const named = (turn: AgentTurnView, busy = false) => buildAgentTurnSummary({
      turn, items: buildAgentRunLogItems({ turn, busy, locale: 'en-US' }), busy, locale: 'en-US', agent: 'Codex',
    })
    expect(named(tenSteps).label).toBe('Codex looked at 2 files, ran 6 Ink commands, searched once, and changed 2 files')
    const answered = turnOf([step(1), { type: 'assistant/message', content: 'Hi.', stopReason: 'stop', model: 'm' }, end('completed')])
    expect(named(answered).label).toBe('Codex thought for 3s')
    expect(named(answered).timed).toBe(true)
    // While it runs, the line says what it does now.
    expect(named(turnOf([step(1), call('k1', 'ink_run', { path: 'Decks/Launch.kink', steps: [] })]), true).label).toBe('Editing Launch.kink…')
    expect(buildAgentTurnSummary({
      turn: tenSteps, items: buildAgentRunLogItems({ turn: tenSteps, busy: false, locale: 'en-US' }), busy: false, locale: 'en-US', agent: '',
    }).label).toBe('Looked at 2 files, ran 6 Ink commands, searched once, and changed 2 files')
  })

  it('reads in the person\'s language', async () => {
    await setCurrentLocale('zh-CN')
    const turn = turnOf([step(1), ...ran('r1', 'document_read', { path: 'a.md' }), ...ran('r2', 'document_read', { path: 'b.md' }), end('completed')])
    const zh = buildAgentTurnSummary({ turn, items: buildAgentRunLogItems({ turn, busy: false, locale: 'zh-CN' }), busy: false, locale: 'zh-CN' })
    expect(zh.label).toBe('查看了 2 个文件')
    const zhNamed = buildAgentTurnSummary({ turn, items: buildAgentRunLogItems({ turn, busy: false, locale: 'zh-CN' }), busy: false, locale: 'zh-CN', agent: 'Codex' })
    expect(zhNamed.label).toBe('Codex 查看了 2 个文件')
    expect(formatAgentDuration(125_000, 'en-US')).toBe('2m 5s')
  })
})

describe('describeAgentToolStep', () => {
  it('names the verb and the object a step acted on', () => {
    expect(describeAgentToolStep('document_read', { path: 'Docs/Plan.md' }, {})).toMatchObject({ verb: 'read', object: 'Plan.md' })
    expect(describeAgentToolStep('web_search', { query: 'fox' }, {})).toMatchObject({ verb: 'searchWeb', object: '“fox”' })
    expect(describeAgentToolStep('exec_command', { cmd: ['ls', '-la'] }, {})).toMatchObject({ category: 'command', object: 'ls -la' })
    expect(describeAgentToolStep('apply_patch', {}, { file_ops: [{ path: 'a/x.md' }, { path: 'b/y.md' }] })).toMatchObject({ verb: 'edit', object: 'x.md (+1)' })
    expect(describeAgentToolStep('ink_run', { path: 'Launch.kink', steps: [{ command: 'shape.add' }] }, {}))
      .toMatchObject({ verb: 'edit', category: 'kit', kit: 'Ink', object: 'Launch.kink', commands: ['shape.add'] })
    expect(describeAgentToolStep('kit_run', { path: 'Launch.kink', steps: [] }, {})).toMatchObject({ category: 'kit', kit: 'Ink' })
    expect(describeAgentToolStep('mystery_tool', {}, {})).toMatchObject({ verb: 'use', category: 'other', object: 'mystery tool' })
  })
})

describe('steps of an agent on this computer', () => {
  // The shapes `external/turn.rs` logs: `agent_<kind>` with `{ title, input }`, the value's `summary` the title, and
  // `meta.kind` `agent.tool`; inputs as `external/codex.rs` (`tool_of`) and an ACP agent's `rawInput` give them.
  const external = (callId: string, name: string, title: string, input: unknown, output: unknown = ''): Body[] => [
    { type: 'tool/call', callId, name, arguments: { title, input } },
    {
      type: 'tool/result', callId, name, isError: false, content: [{ type: 'text', text: '' }],
      value: { name, summary: title, output }, meta: { kind: 'agent.tool', agent: 'codex', title },
    },
  ]

  it('reads Codex\'s and ACP agents\' tool kinds as Kition\'s own steps, with what each acted on', () => {
    expect(describeAgentToolStep('agent_execute', { title: 'ls -la', input: { command: 'ls -la', cwd: '/w' } }, {}))
      .toMatchObject({ verb: 'run', category: 'command', object: 'ls -la' })
    expect(describeAgentToolStep('agent_edit', { title: 'Edit Docs/a.md, b.md', input: { paths: ['Docs/a.md', 'b.md'] } }, {}))
      .toMatchObject({ verb: 'edit', category: 'write', object: 'a.md (+1)', keys: ['Docs/a.md', 'b.md'] })
    expect(describeAgentToolStep('agent_read', { title: 'shot.png', input: { path: 'Art/shot.png' } }, {}))
      .toMatchObject({ verb: 'read', category: 'read', object: 'shot.png' })
    expect(describeAgentToolStep('agent_search', { title: 'launch plan', input: { query: 'launch plan' } }, {}))
      .toMatchObject({ verb: 'search', category: 'search', object: '“launch plan”' })
    expect(describeAgentToolStep('agent_read', { title: 'Read Notes.md', input: { file_path: '/w/Notes.md' } }, {}))
      .toMatchObject({ object: 'Notes.md' })
    expect(describeAgentToolStep('agent_fetch', { title: 'Fetch', input: { url: 'https://example.com/a' } }, {}))
      .toMatchObject({ verb: 'open', category: 'web', object: 'example.com' })
    // Without a path in its input, the title says what it acted on.
    expect(describeAgentToolStep('agent_delete', { title: 'Delete old drafts', input: {} }, {}))
      .toMatchObject({ verb: 'remove', category: 'write', object: 'Delete old drafts' })
    // A kit tool called through Kition's MCP server reads as the kit's.
    expect(describeAgentToolStep('agent_mcp', { title: 'kition · ink_run', input: { path: 'Launch.kink', steps: [{ command: 'shape.add' }] } }, 'Ran 1 command'))
      .toMatchObject({ verb: 'edit', category: 'kit', kit: 'Ink', object: 'Launch.kink', commands: ['shape.add'] })
  })

  it('counts them in the turn\'s line as Kition Agent\'s steps are counted', () => {
    const turn = turnOf([
      step(1),
      ...external('c1', 'agent_execute', 'ls', { command: 'ls', cwd: '/w' }, { exitCode: 0, output: 'a.md' }),
      ...external('c2', 'agent_read', 'a.md', { path: 'a.md' }),
      ...external('c3', 'agent_edit', 'Edit a.md', { paths: ['a.md'] }),
      ...external('c4', 'agent_mcp', 'kition · ink_run', { path: 'Launch.kink', steps: [{ command: 'shape.add' }, { command: 'text.insert' }] }),
      end('completed'),
    ])
    const summary = buildAgentTurnSummary({
      turn, items: buildAgentRunLogItems({ turn, busy: false, locale: 'en-US' }), busy: false, locale: 'en-US', agent: 'Codex',
    })
    expect(summary.label).toBe('Codex ran 1 shell command, looked at 1 file, changed 1 file, and ran 2 Ink commands')
  })
})
