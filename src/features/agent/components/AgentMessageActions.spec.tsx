import { act, createElement, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { AgentSessionEventsSessionEvent } from '@/api/generated/agent-session-events'
import { applySessionEvent, emptyAgentSessionView } from '../lib/agentSessionView'
import { AgentConversation } from './AgentConversation'

vi.mock('@/features/settings/hooks/useDesktopSettings', () => ({
  useDesktopSettings: () => ({ settings: { general: { language: 'en', debug: false } } }),
}))

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

type Props = ComponentProps<typeof AgentConversation>

/** A chat of finished turns, each a message of the person's and the agent's reply. */
function chatOf(turns: [string, string][]) {
  let seq = 0
  const events = turns.flatMap(([message, reply], index) => {
    const turn = index + 1
    return [
      { type: 'turn/start', turn },
      { type: 'step/start', turn, step: 1 },
      { type: 'user/message', content: [{ type: 'text', text: message }], source: { kind: 'user' } },
      { type: 'assistant/message', turn, step: 1, content: reply, stopReason: 'completed' },
      { type: 'step/end', turn, step: 1 },
      { type: 'turn/end', turn, reason: 'completed' },
    ]
  }).map((body) => ({ seq: seq++, at: seq, ...body }) as AgentSessionEventsSessionEvent)
  return events.reduce(applySessionEvent, emptyAgentSessionView())
}

const TWO_TURNS = chatOf([
  ['Draft a launch note', 'Here is the **launch note**.'],
  ['Make it shorter', 'Shorter: launch on Monday.'],
])

describe('AI Chat message actions', () => {
  let container: HTMLDivElement
  let root: Root
  let writeText: ReturnType<typeof vi.fn>

  beforeEach(() => {
    container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
    writeText = vi.fn().mockResolvedValue(undefined)
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
  })

  afterEach(async () => {
    vi.useRealTimers()
    await act(async () => root.unmount())
    container.remove()
  })

  async function mount(extra: Partial<Props> = {}) {
    const callbacks = { onRegenerate: vi.fn(), onEditMessage: vi.fn(), onBranch: vi.fn() }
    await act(async () => root.render(createElement(AgentConversation, {
      view: TWO_TURNS, busy: false, onOpenPath: vi.fn(), onOpenArtifact: vi.fn(), ...callbacks, ...extra,
    })))
    return callbacks
  }

  const messages = (role: 'user' | 'assistant') => [...container.querySelectorAll<HTMLElement>(`.agent-message[data-role="${role}"]`)]
  const action = (message: Element, testId: string) => message.querySelector<HTMLButtonElement>(`[data-testid="${testId}"]`)!

  it('shows the actions of the latest turn always and of older turns on hover or focus, as named buttons', async () => {
    await mount()
    const [olderReply, latestReply] = messages('assistant')
    const [olderMessage, latestMessage] = messages('user')
    expect(latestReply.classList.contains('is-latest')).toBe(true)
    expect(latestMessage.classList.contains('is-latest')).toBe(true)
    expect(olderReply.classList.contains('is-latest')).toBe(false)
    expect(olderMessage.classList.contains('is-latest')).toBe(false)

    const replyToolbar = latestReply.querySelector('[role="toolbar"]')!
    expect(replyToolbar.getAttribute('aria-label')).toBe('Reply actions')
    expect([...replyToolbar.querySelectorAll('button')].map((button) => button.getAttribute('aria-label')))
      .toEqual(['Copy', 'Regenerate', 'Branch into a new chat from here'])
    const messageToolbar = latestMessage.querySelector('[role="toolbar"]')!
    expect(messageToolbar.getAttribute('aria-label')).toBe('Message actions')
    expect([...messageToolbar.querySelectorAll('button')].map((button) => button.getAttribute('aria-label')))
      .toEqual(['Copy', 'Edit and resend'])
    // Older turns keep their actions in the page, so Tab reaches them (CSS shows them on focus).
    expect(olderReply.querySelectorAll('[role="toolbar"] button')).toHaveLength(3)
    // The action buttons add no text to the message.
    expect(messages('user').map((node) => node.textContent)).toEqual(['Draft a launch note', 'Make it shorter'])
  })

  it('copies a reply as written and shows a check mark for 1.5 s, with no toast', async () => {
    await mount()
    vi.useFakeTimers()
    const copy = action(messages('assistant')[0], 'agent-message-copy')
    await act(async () => copy.click())
    expect(writeText).toHaveBeenCalledExactlyOnceWith('Here is the **launch note**.')
    expect(copy.getAttribute('data-copied')).toBe('true')
    expect(copy.getAttribute('aria-label')).toBe('Copied')
    expect(document.querySelector('[data-sonner-toast]')).toBeNull()
    await act(async () => { vi.advanceTimersByTime(1499) })
    expect(copy.getAttribute('data-copied')).toBe('true')
    await act(async () => { vi.advanceTimersByTime(1) })
    expect(copy.getAttribute('data-copied')).toBeNull()
    expect(copy.getAttribute('aria-label')).toBe('Copy')
  })

  it('copies a message of the person\'s as shown', async () => {
    await mount()
    await act(async () => action(messages('user')[1], 'agent-message-copy').click())
    expect(writeText).toHaveBeenCalledExactlyOnceWith('Make it shorter')
  })

  it('regenerates and branches from the reply\'s turn', async () => {
    const { onRegenerate, onBranch } = await mount()
    await act(async () => action(messages('assistant')[0], 'agent-message-regenerate').click())
    expect(onRegenerate).toHaveBeenCalledExactlyOnceWith(1)
    await act(async () => action(messages('assistant')[1], 'agent-message-branch').click())
    expect(onBranch).toHaveBeenCalledExactlyOnceWith(2)
  })

  it('offers Regenerate, Branch and Edit only while the agent is not working; Copy always', async () => {
    await mount({ busy: true })
    const reply = messages('assistant')[0]
    expect(action(reply, 'agent-message-regenerate').disabled).toBe(true)
    expect(action(reply, 'agent-message-branch').disabled).toBe(true)
    expect(action(messages('user')[0], 'agent-message-edit').disabled).toBe(true)
    expect(action(reply, 'agent-message-copy').disabled).toBe(false)
  })

  it('edits a message in place: Send resends it for its turn, Esc cancels and gives focus back to Edit', async () => {
    const { onEditMessage } = await mount()
    await act(async () => action(messages('user')[0], 'agent-message-edit').click())
    const editor = container.querySelector('[data-testid="agent-message-editor"]')!
    const textarea = editor.querySelector('textarea')!
    expect(textarea.value).toBe('Draft a launch note')
    expect(textarea.getAttribute('aria-label')).toBe('Edit your message')
    expect(editor.textContent).toContain('Sending replaces this message and the replies after it.')

    await act(async () => textarea.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })))
    expect(container.querySelector('[data-testid="agent-message-editor"]')).toBeNull()
    await act(async () => { await new Promise((resolve) => requestAnimationFrame(() => resolve(null))) })
    expect(document.activeElement).toBe(action(messages('user')[0], 'agent-message-edit'))
    expect(onEditMessage).not.toHaveBeenCalled()

    await act(async () => action(messages('user')[0], 'agent-message-edit').click())
    const input = container.querySelector<HTMLTextAreaElement>('[data-testid="agent-message-editor"] textarea')!
    const setValue = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!
    await act(async () => {
      setValue.call(input, 'Draft a short launch note')
      input.dispatchEvent(new Event('input', { bubbles: true }))
    })
    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-message-edit-send"]')!.click())
    expect(onEditMessage).toHaveBeenCalledExactlyOnceWith(1, 'Draft a short launch note')
    expect(container.querySelector('[data-testid="agent-message-editor"]')).toBeNull()
  })

  it('folds the turns a later message replaced into "Replaced", without actions', async () => {
    const view = chatOf([
      ['Draft a launch note', 'First draft.'],
      ['Make it shorter', 'Shorter draft.'],
      ['Draft a launch note for Monday', 'Monday draft.'],
    ])
    await mount({ view, history: { replaced: [{ from: 1, to: 2 }] } })
    const replaced = container.querySelector<HTMLDetailsElement>('[data-testid="agent-replaced"]')!
    expect(replaced.open).toBe(false)
    expect(replaced.querySelector('summary')?.textContent).toBe('Replaced · 2 turns')
    expect(replaced.querySelectorAll('.agent-message')).toHaveLength(4)
    expect(replaced.querySelectorAll('[role="toolbar"]')).toHaveLength(0)
    const shown = messages('user').filter((node) => !replaced.contains(node)).map((node) => node.textContent)
    expect(shown).toEqual(['Draft a launch note for Monday'])
    expect(container.querySelectorAll('[data-testid="agent-replaced"]')).toHaveLength(1)
  })

  it('opens a branched chat on the conversation it carries and says how it reaches the agent', async () => {
    await mount({
      view: emptyAgentSessionView(),
      history: {
        replaced: [],
        branch: {
          title: 'Launch plan',
          transcript: [{ role: 'user', text: 'Draft a launch note' }, { role: 'assistant', text: 'Here it is.' }],
        },
      },
    })
    const origin = container.querySelector<HTMLDetailsElement>('[data-testid="agent-branch-origin"]')!
    expect(origin.open).toBe(true)
    expect(origin.querySelector('summary')?.textContent).toBe('Branched from “Launch plan” · 2 messages')
    expect(origin.textContent).toContain('A chat cannot be copied, so this conversation goes to the agent as context with your messages here.')
    expect([...origin.querySelectorAll('.agent-message')].map((node) => node.textContent?.trim()))
      .toEqual(['Draft a launch note', 'Here it is.'])
  })
})
