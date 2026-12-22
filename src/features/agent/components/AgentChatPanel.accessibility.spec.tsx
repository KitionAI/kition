/**
 * AI Chat for assistive technology: the conversation is a log whose messages name their author,
 * a reply its stream sees end is announced once (politely), and neither the streaming text, the
 * turn's ticking time nor a reply read from the log is announced.
 */
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'

import type { AgentSessionEventsSessionEvent } from '@/api/generated/agent-session-events'
import { applySessionEvent, emptyAgentSessionView } from '../lib/agentSessionView'

vi.mock('@/features/settings/hooks/useDesktopSettings', () => ({
  useDesktopSettings: () => ({ settings: { general: { language: 'en', debug: false } }, update: vi.fn() }),
}))
vi.mock('@/services/desktopSettings', () => ({
  createDefaultDesktopSettings: () => ({ general: { language: 'en', debug: false } }),
  loadDesktopSettings: () => Promise.resolve({ general: { language: 'en', debug: false } }),
  subscribeDesktopSettingsUpdated: () => () => {},
}))

import { AgentChatPanel } from './AgentChatPanel'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root | null = null

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
})

async function show(props: Record<string, unknown>) {
  if (!root) {
    container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
  }
  const all = {
    session: { id: 1, user_id: 1, title: 'Budget', created_at: '2026-12-01T00:00:00Z', updated_at: '2026-12-01T00:00:00Z' },
    view: emptyAgentSessionView(),
    draft: '',
    busy: false,
    modelOptions: [],
    selectedModelKey: 'gpt-4o',
    needsModelConfig: false,
    attachedDocumentPaths: [],
    onDraftChange: vi.fn(),
    onSend: vi.fn(),
    onStop: vi.fn(),
    onConfigureModel: vi.fn(),
    onModelChange: vi.fn(),
    onOpenArtifact: vi.fn(),
    ...props,
  }
  await act(async () => {
    root!.render(createElement(AgentChatPanel, all as any))
    await Promise.resolve()
  })
}

const at = Date.parse('2026-12-01T10:00:00.000Z')
const asked = [
  { type: 'turn/start', turn: 1 },
  { type: 'step/start', turn: 1, step: 1 },
  { type: 'user/message', turn: 1, content: [{ type: 'text', text: 'Sum the **budget**' }], source: { kind: 'user' } },
]
const answered = [
  ...asked,
  { type: 'assistant/message', turn: 1, step: 1, content: 'The total is **4,200 euros**.', stopReason: 'completed' },
  { type: 'turn/end', turn: 1, reason: 'completed' },
]
/** A second turn that answers the same as the first. */
const answeredAgain = [
  ...answered,
  { type: 'turn/start', turn: 2 },
  { type: 'step/start', turn: 2, step: 1 },
  { type: 'user/message', turn: 2, content: [{ type: 'text', text: 'And again' }], source: { kind: 'user' } },
  { type: 'assistant/message', turn: 2, step: 1, content: 'The total is **4,200 euros**.', stopReason: 'completed' },
  { type: 'turn/end', turn: 2, reason: 'completed' },
]
const viewOf = (events: object[]) => (events.map((body, index) => ({ seq: index, at: at + index, ...body }) as AgentSessionEventsSessionEvent))
  .reduce(applySessionEvent, emptyAgentSessionView())

/** The changes made to `element` from now on, as a screen reader's live region sees them. */
function watch(element: Element) {
  const records: MutationRecord[] = []
  const observer = new MutationObserver((changes) => records.push(...changes))
  observer.observe(element, { childList: true, subtree: true, characterData: true })
  return records
}

const announcer = () => container.querySelector('[data-testid="agent-reply-announcer"]')

describe('AgentChatPanel for assistive technology', () => {
  it('is a quiet log of messages, each named by its author', async () => {
    await show({ view: viewOf(answered), externalAgentName: 'Codex', agentId: 'codex' })
    const log = container.querySelector('[data-testid="agent-chat-messages"]')!
    expect(log.getAttribute('role')).toBe('log')
    expect(log.getAttribute('aria-label')).toBe('Conversation')
    // The log itself announces nothing: a reply is announced once, by the status region below.
    expect(log.getAttribute('aria-live')).toBe('off')
    const messages = Array.from(log.querySelectorAll('.agent-message'))
    expect(messages.map((message) => [message.getAttribute('role'), message.getAttribute('aria-label')])).toEqual([
      ['article', 'You'],
      ['article', 'Codex'],
    ])
  })

  it('has no article inside a message: the reply\'s text is not a second landmark', async () => {
    await show({ view: viewOf(answered) })
    const log = container.querySelector('[data-testid="agent-chat-messages"]')!
    expect(log.querySelectorAll('article, [role="article"]')).toHaveLength(2)
    expect(log.querySelector('[role="article"] article, [role="article"] [role="article"], article article')).toBeNull()
  })

  it('names Kition Agent on its replies', async () => {
    await show({ view: viewOf(answered) })
    expect(container.querySelector('.agent-message.is-assistant')?.getAttribute('aria-label')).toBe('Kition Agent')
  })

  it('announces a reply that finishes while the chat is open, once and politely', async () => {
    await show({ view: viewOf(asked), busy: true })
    const status = announcer()!
    expect(status.getAttribute('role')).toBe('status')
    expect(status.closest('[aria-hidden="true"]')).toBeNull()
    expect(status.textContent).toBe('')

    await show({ view: viewOf(answered), busy: false, liveEndedTurn: 1 })
    expect(status.textContent).toBe('Kition Agent replied: The total is 4,200 euros.')

    // Another render of the same reply announces nothing new: the region is not touched.
    const records = watch(status)
    await show({ view: viewOf(answered), busy: false, liveEndedTurn: 1, draft: 'Thanks' })
    expect(records).toEqual([])
    expect(status.textContent).toBe('Kition Agent replied: The total is 4,200 euros.')
  })

  it('announces a reply that came whole in one piece of the stream, never seen running', async () => {
    await show({ view: emptyAgentSessionView(), busy: true })
    await show({ view: viewOf(answered), busy: false, liveEndedTurn: 1 })
    expect(announcer()?.textContent).toBe('Kition Agent replied: The total is 4,200 euros.')
  })

  it('announces a second reply that reads the same as the first as new content', async () => {
    await show({ view: viewOf(answered), liveEndedTurn: null })
    await show({ view: viewOf(answered), liveEndedTurn: 1 })
    const status = announcer()!
    const first = status.firstElementChild
    const records = watch(status)

    await show({ view: viewOf(answeredAgain), liveEndedTurn: 2 })
    expect(status.textContent).toBe('Kition Agent replied: The total is 4,200 euros.')
    expect(status.firstElementChild).not.toBe(first)
    expect(records.some((record) => record.type === 'childList' && record.addedNodes.length > 0)).toBe(true)
  })

  it('announces nothing for the replies already in a chat it opens, nor ones its log brings in page by page', async () => {
    await show({ view: viewOf(answered) })
    expect(announcer()?.textContent).toBe('')

    // A turn read running on one page of the log and ended on the next is history too.
    await show({ view: viewOf(asked), liveEndedTurn: null })
    await show({ view: viewOf(answered), liveEndedTurn: null })
    expect(announcer()?.textContent).toBe('')
  })

  it('announces nothing for a reply that ended live before the chat was opened, and starts again in another chat', async () => {
    await show({ view: viewOf(answered), liveEndedTurn: 1 })
    expect(announcer()?.textContent).toBe('')

    await show({ view: viewOf(answered), liveEndedTurn: 1 })
    expect(announcer()?.textContent).toBe('')

    const other = { id: 2, user_id: 1, title: 'Trip', created_at: '2026-12-01T00:00:00Z', updated_at: '2026-12-01T00:00:00Z' }
    await show({ session: other, view: viewOf(answered), liveEndedTurn: 1 })
    expect(announcer()?.textContent).toBe('')
  })

  it('keeps the running turn\'s ticking time out of what a screen reader reads', async () => {
    await show({ view: viewOf(asked), busy: true })
    const time = container.querySelector('.agent-turn-meta [aria-hidden="true"]')
    expect(time?.textContent).toMatch(/\d/)
    expect(container.querySelector('[data-testid="agent-chat-messages"] [aria-live="polite"], [data-testid="agent-chat-messages"] [aria-live="assertive"]')).toBeNull()
  })
})
