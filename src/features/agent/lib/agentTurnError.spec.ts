import { afterEach, beforeAll, describe, expect, it } from 'vitest'

import type { AgentSessionEventsSessionEvent } from '@/api/generated/agent-session-events'
import { setCurrentLocale } from '@/i18n'
import { installKitCatalog, type KitManifest } from '@/lib/kitCatalog'
import { applySessionEvent, emptyAgentSessionView, type AgentTurnView } from './agentSessionView'
import { agentTurnChanges } from './agentTurnChanges'
import { agentErrorCause, agentFailedAfter, agentSendError, agentTurnError, type AgentSendFailure } from './agentTurnError'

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

/** The one turn of a log made of `bodies` after `turn/start`, one second apart. */
function turnOf(bodies: Body[]): AgentTurnView {
  const list = [{ type: 'turn/start', turn: 1 }, ...bodies]
    .map((body, index) => ({ seq: index, at: START + index * 1000, ...body }) as AgentSessionEventsSessionEvent)
  return list.reduce(applySessionEvent, emptyAgentSessionView()).turns[0]
}

const step = (n: number): Body => ({ type: 'step/start', turn: 1, step: n })
const user = (text: string): Body => ({ type: 'user/message', content: [{ type: 'text', text }], source: { kind: 'user' } })
const call = (callId: string, name: string, args: unknown = {}): Body => ({ type: 'tool/call', callId, name, arguments: args })
const result = (callId: string, name: string, output: unknown): Body => ({
  type: 'tool/result', callId, name, isError: false, content: [], value: { name, summary: 'Done', output },
})
const failure = (callId: string, name: string, message: string): Body => ({
  type: 'tool/result', callId, name, isError: true, content: [{ type: 'text', text: message }],
})
const end = (reason: string, error?: string): Body => ({ type: 'turn/end', turn: 1, reason, ...(error ? { error } : {}) })
const retry = (code: string): Body => ({
  type: 'llm/retry', retryId: 'r', turn: 1, step: 1, provider: 'openai', mode: 'normal', policyKey: 'engine',
  retry: 5, maxRetries: 5, delayMs: 1000, failure: { message: code, code },
})

function errorOf(turn: AgentTurnView, failed: AgentSendFailure | null = null) {
  return agentTurnError({ turn, changes: agentTurnChanges(turn), failure: failed, locale: 'en-US' })
}

describe('agentErrorCause', () => {
  it('names each cause from what the error says', () => {
    expect(agentErrorCause({ message: 'Console credits are exhausted' })).toBe('credits')
    expect(agentErrorCause({ message: '{"error":{"code":"credits_exhausted"}}' })).toBe('credits')
    expect(agentErrorCause({ message: 'kition_console_login_required' })).toBe('signIn')
    expect(agentErrorCause({ message: 'error sending request: connection refused' })).toBe('network')
    expect(agentErrorCause({ message: 'provider returned 503 Service Unavailable' })).toBe('network')
    expect(agentErrorCause({ message: 'The agent refused to continue.' })).toBe('refused')
    expect(agentErrorCause({ message: 'output blocked by the content filter' })).toBe('refused')
    expect(agentErrorCause({ message: 'unexpected end of data', kitFailed: true })).toBe('kit')
    expect(agentErrorCause({ message: 'unexpected end of data' })).toBe('other')
    expect(agentErrorCause({ message: 'gave up', retryCodes: ['tls_handshake_timeout'] })).toBe('network')
  })

  it('tells an empty balance at the person\'s own provider from used-up Kition credits', () => {
    const message = 'No balance left at the AI provider: DeepSeek: Insufficient Balance'
    expect(agentErrorCause({ message })).toBe('providerBalance')
    const card = agentSendError({ content: 'Hi', message, turn: null, startedAt: START, at: START }, 'en-US')
    expect(card.sentence).toBe('Your account at the AI provider has no balance left. Top it up there, or choose another model.')
    expect(card.settings).toBe('models')
  })

  it('reads the runtime\'s refusal of a Kition Cloud model without a sign-in, in any language', () => {
    expect(agentErrorCause({ message: '{"code":4015,"message":"使用 Kition Cloud 模型需要先登录 Kition"}' })).toBe('signIn')
  })
})

describe('agentTurnError', () => {
  it('has no card for a turn that completed, was stopped, or waits for an approval', () => {
    expect(errorOf(turnOf([step(1), end('completed')]))).toBeNull()
    expect(errorOf(turnOf([step(1), end('cancelled')]))).toBeNull()
    expect(errorOf(turnOf([step(1), end('awaiting-approval')]))).toBeNull()
  })

  it('says a network failure in one sentence and links the network settings', () => {
    const error = errorOf(turnOf([step(1), retry('connection_reset'), end('failed', 'retries exhausted')]))!
    expect(error).toMatchObject({
      cause: 'network', state: 'failed', sentence: 'The connection to the AI service failed.',
      detail: 'retries exhausted', settings: 'network', kept: [], notDone: [],
    })
    expect(error.raw).toBe('The connection to the AI service failed.\n\nretries exhausted')
  })

  it('says credits are used up and links the models settings, for your own key', () => {
    expect(errorOf(turnOf([step(1), end('failed', 'Hosted credits exhausted; please top up to continue.')]))).toMatchObject({
      cause: 'credits', sentence: 'Your Kition credits are used up.', settings: 'models',
    })
  })

  it('says the model refused', () => {
    expect(errorOf(turnOf([step(1), end('failed', 'The agent refused to continue.')]))).toMatchObject({
      cause: 'refused', sentence: 'The model refused this request.', settings: 'models',
    })
  })

  it('names the kit whose command failed, what took effect, and what did not', () => {
    const turn = turnOf([
      step(1), user('Make the deck'),
      call('w1', 'document_write', { path: 'Docs/Notes.md' }), result('w1', 'document_write', { path: 'Docs/Notes.md' }),
      call('k1', 'ink_run', { path: 'Decks/Launch.kink', steps: [{ command: 'shape.add' }] }),
      failure('k1', 'ink_run', 'unknown shape kind'),
      end('failed', 'the step could not finish'),
    ])
    expect(errorOf(turn)).toMatchObject({
      cause: 'kit', sentence: 'The Ink kit could not run a command.', detail: 'the step could not finish', settings: null,
      kept: ['Notes.md'], notDone: ['Editing Launch.kink'],
    })
  })

  it('says something else went wrong, and says the step limit as it is', () => {
    expect(errorOf(turnOf([step(1), end('failed', 'unexpected end of data')]))).toMatchObject({
      cause: 'other', sentence: 'Something went wrong, and the task stopped.', detail: 'unexpected end of data',
    })
    expect(errorOf(turnOf([step(1), end('step-limit')]))).toMatchObject({ cause: 'stepLimit', detail: '', settings: null })
  })

  it('offers Continue, not Retry, for a turn whose connection ended', () => {
    const error = errorOf({ ...turnOf([
      step(1), user('Plan it'),
      call('a1', 'artifact_write', { path: 'Pilot draft.md' }), result('a1', 'artifact_write', { path: 'Pilot draft.md' }),
      { type: 'deliverables/presented', turn: 1, callId: 'a1', files: [{ path: 'Pilot draft.md' }] },
    ]), interrupted: true })!
    expect(error).toMatchObject({ state: 'interrupted', cause: 'network', settings: null, kept: ['Pilot draft.md'] })
    expect(error.sentence).toContain('connection ended')
  })

  it('takes a send failure that opened the turn until the log says how it ended', () => {
    const open = turnOf([step(1), user('Plan it')])
    const failed: AgentSendFailure = { content: 'Plan it', message: 'socket hang up', turn: 1, startedAt: START, at: START + 63_000 }
    expect(errorOf(open, failed)).toMatchObject({ cause: 'network', state: 'failed', tookMs: 63_000 })
    expect(errorOf(turnOf([step(1), user('Plan it'), end('completed')]), failed)).toBeNull()
    expect(errorOf(open, { ...failed, turn: 2 })).toBeNull()
  })

  it('reads in the person\'s language', async () => {
    await setCurrentLocale('zh-CN')
    const error = agentTurnError({ turn: turnOf([step(1), end('failed', 'Console credits are exhausted')]), changes: [], locale: 'zh-CN' })!
    expect(error.sentence).toBe('你的 Kition 额度已用完。')
    expect(agentFailedAfter({ tookMs: 63_000 }, 'en-US')).toBe('Failed after 1m 3s')
  })
})

describe('agentSendError', () => {
  it('describes a send that failed before its turn started', () => {
    const base: AgentSendFailure = { content: 'Plan it', message: 'Console credits are exhausted', turn: null, startedAt: 0, at: 2000 }
    expect(agentSendError(base, 'en-US')).toMatchObject({ cause: 'credits', state: 'failed', settings: 'models', tookMs: 2000 })
    expect(agentSendError({ ...base, message: 'No text model is set up for the agent.', cause: 'model' }, 'en-US'))
      .toMatchObject({ cause: 'model', detail: '', settings: 'models' })
    expect(agentSendError({ ...base, message: 'ended', interrupted: true }, 'en-US')).toMatchObject({ cause: 'network' })
  })
})
