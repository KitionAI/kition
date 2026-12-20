import { act, createElement, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import i18next from 'i18next'

import type { AgentSessionEventsSessionEvent } from '@/api/generated/agent-session-events'
import approvalTurns from '../lib/__fixtures__/approvalTurns.json'
import { applySessionEvent, emptyAgentSessionView } from '../lib/agentSessionView'
import { AgentConversation } from './AgentConversation'
import { setCurrentLocale } from '@/i18n'

vi.mock('@/features/settings/hooks/useDesktopSettings', () => ({
  useDesktopSettings: () => ({ settings: { general: { language: 'en', debug: false } } }),
}))
const openSettings = vi.hoisted(() => vi.fn())
vi.mock('@/features/settings/public', async (importOriginal) => ({ ...(await importOriginal<object>()), openSettings }))

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

type Props = ComponentProps<typeof AgentConversation>
type Body = { type: string } & Record<string, unknown>
const imagePath = 'Agent/images/46/Edited poster.png'

/** A one-turn log: the user's message, then `bodies`, then the end. */
function viewOf(bodies: Body[], ended = true) {
  const list = [
    { type: 'turn/start', turn: 1 },
    { type: 'step/start', turn: 1, step: 1 },
    { type: 'user/message', content: [{ type: 'text', text: 'Edit the poster' }], source: { kind: 'user' } },
    ...bodies,
    ...(ended ? [{ type: 'turn/end', turn: 1, reason: 'completed' }] : []),
  ].map((body, index) => ({ seq: index, at: index + 1, ...body }) as AgentSessionEventsSessionEvent)
  return list.reduce(applySessionEvent, emptyAgentSessionView())
}

const toolRun = (name: string, output: unknown): Body[] => [
  { type: 'tool/call', callId: 'c1', name, arguments: {} },
  { type: 'tool/result', callId: 'c1', name, isError: false, content: [], value: { name, summary: 'Done', output } },
]

describe('Agent conversation', () => {
  let container: HTMLDivElement
  let root: Root

  beforeEach(() => {
    container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
    window.kitionDesktop = { shell: 'tauri', backendOrigin: 'http://127.0.0.1:18102' }
  })

  afterEach(async () => {
    await act(async () => root.unmount())
    container.remove()
    delete window.kitionDesktop
  })

  async function mount(extra: Partial<Props>) {
    const onOpenArtifact = vi.fn()
    await act(async () => root.render(createElement(AgentConversation, {
      view: viewOf([]), busy: false, onOpenPath: vi.fn(), onOpenArtifact, ...extra,
    })))
    return onOpenArtifact
  }

  it('opens a runtime image URL using its decoded workspace path', async () => {
    const onOpenArtifact = await mount({ view: viewOf(toolRun('image_generation', { images: [{
      url: 'http://127.0.0.1:18102/workspace-files/Agent/images/46/Edited%20poster.png',
    }] })) })
    await act(async () => container.querySelector<HTMLButtonElement>('button.agent-tool-image-thumb')!.click())
    expect(onOpenArtifact).toHaveBeenCalledExactlyOnceWith(imagePath)
  })

  it('opens delivered images through the same workspace preview callback', async () => {
    const onOpenArtifact = await mount({ view: viewOf([
      ...toolRun('view_image', { path: 'elsewhere' }),
      { type: 'deliverables/presented', turn: 1, callId: 'c1', files: [{ path: imagePath, description: 'Edited poster' }] },
    ]) })
    await act(async () => container.querySelector<HTMLButtonElement>('button.agent-tool-image-thumb')!.click())
    expect(onOpenArtifact).toHaveBeenCalledExactlyOnceWith(imagePath)
  })

  it('preserves the source-page link for web image search results', async () => {
    const onOpenArtifact = await mount({ view: viewOf(toolRun('image_search', { images: [{
      url: 'https://example.com/image.png', preview_url: 'https://example.com/preview.png',
      page_url: 'https://example.com/source', title: 'Source image',
    }] })) })
    const thumbnail = container.querySelector<HTMLAnchorElement>('a.agent-tool-image-thumb')!
    expect(thumbnail.href).toBe('https://example.com/source')
    expect(thumbnail.target).toBe('_blank')
    expect(thumbnail.querySelector('img')?.src).toBe('https://example.com/preview.png')
    expect(container.querySelector('button.agent-tool-image-thumb')).toBeNull()
    expect(onOpenArtifact).not.toHaveBeenCalled()
  })

  it('says how long the agent thought in the language a window that started in French shows', async () => {
    try {
      // As at a French start: the language is fr-FR before its texts load, so resolvedLanguage stays en-US.
      await i18next.changeLanguage('fr-FR')
      await setCurrentLocale('fr-FR')
      expect(i18next.resolvedLanguage).toBe('en-US')
      await mount({ view: viewOf([{ type: 'assistant/message', content: 'Bonjour' }]) })
      const log = container.querySelector('.agent-run-log')?.textContent ?? ''
      expect(log).toContain('A réfléchi pendant')
      expect(log).not.toContain('Thought for')
    } finally {
      await setCurrentLocale('en-US')
    }
  })

  it('shows the user message, the reply, and hides hidden resume messages', async () => {
    const view = (approvalTurns as AgentSessionEventsSessionEvent[]).reduce(applySessionEvent, emptyAgentSessionView())
    await mount({ view })
    const users = [...container.querySelectorAll('[data-role="user"]')].map((node) => node.textContent)
    expect(users).toEqual(['Write a short plan'])
    const replies = [...container.querySelectorAll('[data-role="assistant"]')].map((node) => node.textContent?.trim())
    expect(replies).toEqual(['Done.'])
    expect(container.querySelector('[data-testid="agent-shell-approval"]')).toBeNull()
  })

  it('shows the approval card while the turn waits and resumes with the call id', async () => {
    const view = (approvalTurns as AgentSessionEventsSessionEvent[]).slice(0, 11).reduce(applySessionEvent, emptyAgentSessionView())
    const onShellApprovalDecision = vi.fn()
    await mount({ view, onShellApprovalDecision })
    const card = container.querySelector('[data-testid="agent-shell-approval"]')!
    expect(card.textContent).toContain('ls && touch approved.txt')
    await act(async () => card.querySelector<HTMLButtonElement>('.agent-shell-approval__allow')!.click())
    expect(onShellApprovalDecision).toHaveBeenCalledWith(
      expect.objectContaining({ call_id: 'call_1', command: 'ls && touch approved.txt' }),
      'allow_once',
    )
  })

  it('streams live text and shows a pending message until its turn is logged', async () => {
    const view = { ...viewOf([], false), running: true, live: { attemptId: 'a', turn: 1, step: 1, text: 'Drafting', toolArgs: {} } }
    await mount({ view, busy: true })
    expect(container.querySelector('.agent-message.is-streaming')?.textContent?.trim()).toBe('Drafting')
    await mount({ view: viewOf([]), busy: true, pendingUserText: 'Next question' })
    const users = [...container.querySelectorAll('[data-role="user"]')].map((node) => node.textContent)
    expect(users).toEqual(['Edit the poster', 'Next question'])
    expect(container.querySelector('.agent-run-log.is-running')?.textContent).toContain('Thinking…')
  })

  it('shows a ten-step turn as one line that opens to every step, with raw data folded away', async () => {
    const steps = Array.from({ length: 10 }, (_, index): Body[] => [
      { type: 'tool/call', callId: `r${index}`, name: 'document_read', arguments: { path: `Docs/Part ${index}.md` } },
      { type: 'tool/result', callId: `r${index}`, name: 'document_read', isError: false, content: [],
        value: { name: 'document_read', summary: `Read part ${index}`, output: { path: `Docs/Part ${index}.md` } } },
    ]).flat()
    await mount({ view: viewOf(steps) })
    const log = container.querySelector('.agent-run-log')!
    expect(log.classList.contains('is-done')).toBe(true)
    expect(log.textContent).toContain('Looked at 10 files')
    expect(container.querySelectorAll('.agent-run-log-row')).toHaveLength(0)
    expect(container.textContent).not.toContain('Task completed')

    await act(async () => container.querySelector<HTMLButtonElement>('.agent-turn-summary-trigger')!.click())
    const rows = [...container.querySelectorAll<HTMLButtonElement>('.agent-run-log-row')]
    expect(rows).toHaveLength(10)
    expect(rows[9].textContent).toBe('ReadPart 9.md')

    await act(async () => rows[9].click())
    const detail = container.querySelector('.agent-run-log-detail')!
    expect(detail.textContent).toContain('Read part 9')
    expect(detail.querySelector('pre')).toBeNull()
    await act(async () => detail.querySelector<HTMLButtonElement>('.agent-step-raw .kui-disclosure-trigger')!.click())
    expect(detail.querySelector('pre')?.textContent).toContain('"path": "Docs/Part 9.md"')
  })

  it('names the agent on this computer that did a turn on its line', async () => {
    const read: Body[] = [
      { type: 'tool/call', callId: 'r1', name: 'document_read', arguments: { path: 'Docs/Brief.md' } },
      { type: 'tool/result', callId: 'r1', name: 'document_read', isError: false, content: [],
        value: { name: 'document_read', summary: 'Read', output: { path: 'Docs/Brief.md' } } },
    ]
    await mount({ view: viewOf(read), agentName: 'Codex' })
    expect(container.querySelector('.agent-turn-label')?.textContent).toBe('Codex looked at 1 file')
    await mount({ view: viewOf(read) })
    expect(container.querySelector('.agent-turn-label')?.textContent).toBe('Looked at 1 file')
  })

  it('shows one streaming signal: the line in the present tense and the caret in the reply', async () => {
    const view = { ...viewOf([], false), running: true, live: { attemptId: 'a', turn: 1, step: 1, text: 'Drafting', toolArgs: {} } }
    await mount({ view, busy: true })
    const running = [...container.querySelectorAll('.agent-run-log.is-running')]
    expect(running.map((node) => node.textContent?.trim().split(' · ')[0])).toEqual(['Writing the reply…'])
    expect(container.textContent).not.toContain('Thinking…')
    expect(container.querySelectorAll('.agent-message.is-streaming')).toHaveLength(1)
  })

  it('keeps failed steps in view under the line and counts them', async () => {
    await mount({ view: viewOf([
      { type: 'tool/call', callId: 'w1', name: 'document_write', arguments: { path: 'Docs/Guide.md' } },
      { type: 'tool/result', callId: 'w1', name: 'document_write', isError: true, content: [{ type: 'text', text: 'The guide could not be written: permission denied.' }] },
    ]) })
    expect(container.querySelector('.agent-turn-failed')?.textContent).toContain('1 failed')
    const failed = container.querySelector('.agent-run-log-item.is-failed')!
    expect(failed.textContent).toContain('Guide.md')
    expect(failed.textContent).toContain('The guide could not be written: permission denied.')
  })

  it('keeps the partial text of an interrupted turn and says the outcome is unknown', async () => {
    const view = { ...viewOf([], false) }
    view.turns = [{ ...view.turns[0], interrupted: true, partialReply: 'Half an answer' }]
    await mount({ view })
    expect(container.querySelector('[data-role="assistant"]')?.textContent?.trim()).toBe('Half an answer')
    expect(container.textContent).toContain('Completion not confirmed')
  })

  describe('error card', () => {
    // The turn starts at 1ms and fails 1m 3s later.
    const failedWith = (error: string, bodies: Body[] = []) => viewOf([...bodies, { type: 'turn/end', turn: 1, reason: 'failed', error, at: 63_001 }], false)

    it('says a network failure in a sentence, offers Retry, Copy error and the network settings, and is announced once', async () => {
      const onRetry = vi.fn()
      openSettings.mockClear()
      const writeText = vi.fn().mockResolvedValue(undefined)
      Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
      await mount({ view: failedWith('connection reset by peer'), onRetry })

      const card = container.querySelector('[data-testid="agent-turn-error"]')!
      expect(card.closest('.agent-run-log')).not.toBeNull()
      expect(card.getAttribute('role')).toBe('alert')
      expect(card.getAttribute('data-cause')).toBe('network')
      expect(card.textContent).toContain('The connection to the AI service failed.')
      expect(card.textContent).toContain('Nothing was changed.')
      expect(card.textContent).toContain('The rest of the task did not run.')
      expect(card.textContent).toContain('Failed after 1m 3s')
      expect(container.querySelectorAll('[role="alert"]')).toHaveLength(1)

      await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-turn-retry"]')!.click())
      expect(onRetry).toHaveBeenCalledExactlyOnceWith('Edit the poster')
      await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-turn-copy-error"]')!.click())
      expect(writeText).toHaveBeenCalledExactlyOnceWith('The connection to the AI service failed.\n\nconnection reset by peer')
      expect(container.querySelector('[data-testid="agent-turn-copy-error"]')?.textContent).toBe('Copied')
      await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-turn-open-settings"]')!.click())
      expect(openSettings).toHaveBeenCalledExactlyOnceWith({ page: 'network', row: 'proxy.enabled' })
    })

    it('names credits, refusal, a kit command and other failures, with what already took effect', async () => {
      const onTopUp = vi.fn()
      await mount({ view: failedWith('Console credits are exhausted'), onTopUp })
      expect(container.querySelector('[data-testid="agent-turn-error"]')?.getAttribute('data-cause')).toBe('credits')
      expect(container.textContent).toContain('Your Kition credits are used up.')
      await act(async () => [...container.querySelectorAll<HTMLButtonElement>('[data-testid="agent-turn-error"] button')].find((button) => button.textContent === 'Top up')!.click())
      expect(onTopUp).toHaveBeenCalledTimes(1)

      await mount({ view: failedWith('The agent refused to continue.') })
      expect(container.textContent).toContain('The model refused this request.')

      await mount({ view: failedWith('step failed', [
        { type: 'tool/call', callId: 'w1', name: 'document_write', arguments: { path: 'Docs/Guide.md' } },
        { type: 'tool/result', callId: 'w1', name: 'document_write', isError: false, content: [], value: { name: 'document_write', summary: 'Saved', output: { path: 'Docs/Guide.md' } } },
        { type: 'tool/call', callId: 'p1', name: 'apply_patch', arguments: { path: 'Docs/Plan.md' } },
        { type: 'tool/result', callId: 'p1', name: 'apply_patch', isError: true, content: [{ type: 'text', text: 'permission denied' }] },
      ]) })
      const card = container.querySelector('[data-testid="agent-turn-error"]')!
      expect(card.getAttribute('data-cause')).toBe('other')
      expect(card.textContent).toContain('Already done: Guide.md was changed, and the change stays.')
      expect(card.textContent).toContain('Not done: Editing Plan.md.')
      expect(card.querySelector('[data-testid="agent-turn-open-settings"]')).toBeNull()
    })

    it('offers Continue after an interrupt and after a stop, on the latest turn only', async () => {
      const onContinue = vi.fn()
      const view = viewOf([], false)
      view.turns = [{ ...view.turns[0], interrupted: true }]
      await mount({ view, onContinue })
      const card = container.querySelector('[data-testid="agent-turn-error"]')!
      expect(card.textContent).toContain('Completion not confirmed')
      expect(card.querySelector('[data-testid="agent-turn-retry"]')).toBeNull()
      await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-turn-continue"]')!.click())
      expect(onContinue).toHaveBeenCalledTimes(1)

      await mount({ view: viewOf([{ type: 'turn/end', turn: 1, reason: 'cancelled' }], false), onContinue })
      expect(container.querySelector('[data-testid="agent-turn-error"]')).toBeNull()
      expect(container.querySelector('.agent-turn-outcome')?.textContent).toContain('Task stopped')
      expect(container.querySelector('[data-testid="agent-turn-continue"]')).not.toBeNull()

      await mount({ view: viewOf([{ type: 'turn/end', turn: 1, reason: 'cancelled' }], false), onContinue, busy: true })
      expect(container.querySelector('[data-testid="agent-turn-continue"]')).toBeNull()
    })

    it('shows a send that failed before its turn as the message and its card, with Retry', async () => {
      const onRetry = vi.fn()
      await mount({
        view: viewOf([]),
        onRetry,
        sendFailure: { content: 'Make it shorter', message: 'Agent request failed (502)', turn: null, startedAt: 0, at: 1000 },
      })
      const bubbles = [...container.querySelectorAll('[data-role="user"]')].map((node) => node.textContent?.trim())
      expect(bubbles).toEqual(['Edit the poster', 'Make it shorter'])
      const card = container.querySelector('[data-testid="agent-turn-error"]')!
      expect(card.getAttribute('data-cause')).toBe('network')
      expect(card.textContent).toContain('Failed after 1s')
      await act(async () => card.querySelector<HTMLButtonElement>('[data-testid="agent-turn-retry"]')!.click())
      expect(onRetry).toHaveBeenCalledExactlyOnceWith('Make it shorter')
    })

    it('counts a retry down on the running turn\'s line, not as a row, and does not announce it', async () => {
      const view = viewOf([{
        type: 'llm/retry', retryId: 'r', turn: 1, step: 1, provider: 'openai', mode: 'normal', policyKey: 'engine',
        retry: 2, maxRetries: 5, delayMs: 8_000, failure: { message: 'busy', code: 'rate_limited' },
      }], false)
      view.turns = [{ ...view.turns[0], retries: view.turns[0].retries.map((each) => ({ ...each, at: Date.now() })) }]
      await mount({ view: { ...view, running: true }, busy: true })
      const countdown = container.querySelector('[data-testid="agent-turn-retry-countdown"]')!
      expect(countdown.querySelector('[aria-hidden="true"]')?.textContent).toMatch(/^Retrying in \d+s \(2\/5\)$/)
      expect(countdown.querySelector('.sr-only')?.textContent).toBe('Retrying, attempt 2 of 5')
      expect(container.querySelectorAll('.agent-run-log-item')).toHaveLength(0)
      expect(container.textContent).not.toContain('Reconnecting')
    })
  })
})
