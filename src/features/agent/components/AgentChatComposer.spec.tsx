/**
 * The AI Chat composer while the agent works, its slash commands, paste, the @ menu's groups, the
 * agent and model control, and its footer in a narrow panel.
 */
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { AgentSession, AgentStatus } from '@/api/agent'
import { emptyAgentSessionView } from '../lib/agentSessionView'
import { getAgentKitEditMode, setAgentKitEditMode } from '../lib/agentKitEditMode'

vi.mock('@/features/settings/hooks/useDesktopSettings', () => ({
  useDesktopSettings: () => ({ settings: { general: { language: 'en', debug: false } }, update: vi.fn() }),
}))

vi.mock('@/services/workspaceFiles', async (importOriginal) => ({
  ...await importOriginal<typeof import('@/services/workspaceFiles')>(),
  resolveAgentImageURL: (url: string) => url,
}))

vi.mock('@/services/desktopSettings', () => ({
  createDefaultDesktopSettings: () => ({ general: { language: 'en', debug: false } }),
  loadDesktopSettings: () => Promise.resolve({ general: { language: 'en', debug: false } }),
  subscribeDesktopSettingsUpdated: () => () => {},
}))

import { AgentChatPanel } from './AgentChatPanel'
import { AgentComposerQueue } from './AgentComposerQueue'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true
// The command list scrolls its active row into view; jsdom has no layout.
Element.prototype.scrollIntoView = vi.fn()

let container: HTMLDivElement
let root: Root | null = null

async function mount(node: ReturnType<typeof createElement>) {
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(node)
    await Promise.resolve()
  })
}

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
  document.body.innerHTML = ''
})

const session: AgentSession = {
  id: 1,
  user_id: 1,
  title: 'Test session',
  created_at: new Date().toISOString(),
  updated_at: new Date().toISOString(),
}

const model = {
  key: 'kition_console:gpt-5.5',
  providerKind: 'kition_console',
  providerLabel: 'Kition Cloud',
  modelName: 'gpt-5.5',
  runtimeModel: { provider_type: 'kition_console', provider_label: 'Kition Cloud', model_name: 'gpt-5.5', base_url: '', api_key: '', wire_api: 'responses' },
}

const agents: AgentStatus[] = [
  { id: 'kition', name: 'Kition Agent', kind: 'builtin', installed: true },
  { id: 'codex', name: 'Codex', kind: 'app-server', installed: true },
]

function props(extra: Record<string, unknown> = {}) {
  return {
    session,
    view: emptyAgentSessionView(),
    draft: '',
    busy: false,
    modelOptions: [model],
    selectedModelKey: model.key,
    needsModelConfig: false,
    attachedDocumentPaths: [],
    formatTime: () => '',
    onDraftChange: vi.fn(),
    onSend: vi.fn(),
    onStop: vi.fn(),
    onQueue: vi.fn(),
    onConfigureModel: vi.fn(),
    onModelChange: vi.fn(),
    onOpenArtifact: vi.fn(),
    ...extra,
  } as any
}

const textarea = () => container.querySelector('textarea') as HTMLTextAreaElement

async function key(init: KeyboardEventInit & { isComposing?: boolean; keyCode?: number }) {
  const event = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init })
  if (init.keyCode !== undefined) Object.defineProperty(event, 'keyCode', { value: init.keyCode })
  let allowed = true
  await act(async () => {
    allowed = textarea().dispatchEvent(event)
  })
  return allowed
}

describe('typing while the agent works', () => {
  it('keeps the message box open, queues on Enter, puts ⌘↩ first, and stops on Esc', async () => {
    const onQueue = vi.fn()
    const onStop = vi.fn()
    const onSend = vi.fn()
    await mount(createElement(AgentChatPanel, props({ busy: true, draft: 'Then add a summary', onQueue, onStop, onSend })))

    expect(textarea().disabled).toBe(false)
    expect(await key({ key: 'Enter' })).toBe(false)
    expect(onQueue).toHaveBeenLastCalledWith({ next: false })
    await key({ key: 'Enter', metaKey: true })
    expect(onQueue).toHaveBeenLastCalledWith({ next: true })
    await key({ key: 'Enter', ctrlKey: true })
    expect(onQueue).toHaveBeenLastCalledWith({ next: true })
    expect(onSend).not.toHaveBeenCalled()

    const queueButton = container.querySelector<HTMLButtonElement>('[data-testid="agent-composer-queue"]')!
    expect(queueButton.getAttribute('aria-label')).toBe('Queue message')
    expect(container.querySelector('[aria-label="Stop"]')).not.toBeNull()

    await key({ key: 'Escape' })
    expect(onStop).toHaveBeenCalledOnce()
  })

  it('never sends or queues on an Enter that picks an input method candidate', async () => {
    const onQueue = vi.fn()
    const onSend = vi.fn()
    await mount(createElement(AgentChatPanel, props({ draft: 'nihao', onQueue, onSend })))
    await key({ key: 'Enter', isComposing: true })
    await key({ key: 'Enter', keyCode: 229 })
    expect(onSend).not.toHaveBeenCalled()
    await key({ key: 'Enter' })
    expect(onSend).toHaveBeenCalledOnce()
  })

  it('brings back the last message with ↑ in an empty box', async () => {
    const onDraftChange = vi.fn()
    await mount(createElement(AgentChatPanel, props({ pendingUserText: 'Write the outline', onDraftChange })))
    expect(await key({ key: 'ArrowUp' })).toBe(false)
    expect(onDraftChange).toHaveBeenCalledWith('Write the outline')
  })

  it('lists queued messages, which can be edited, removed and, once the agent stopped, sent', async () => {
    const onEdit = vi.fn()
    const onRemove = vi.fn()
    const onSendNow = vi.fn()
    const queue = [{ id: 'q1', text: 'Then add a summary' }, { id: 'q2', text: 'Use short lines' }]
    await mount(createElement(AgentComposerQueue, { queue, busy: true, held: false, onEdit, onRemove, onSendNow }))
    expect(container.textContent).toContain('2 queued')
    expect(container.querySelector('[data-testid="agent-queued-send"]')).toBeNull()

    await act(async () => container.querySelectorAll<HTMLButtonElement>('[data-testid="agent-queued-remove"]')[1].click())
    expect(onRemove).toHaveBeenCalledWith('q2')

    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-queued-edit"]')!.click())
    const edit = container.querySelector<HTMLTextAreaElement>('.agent-composer-queue__edit')!
    expect(edit.value).toBe('Then add a summary')
    await act(async () => {
      const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!
      setter.call(edit, 'Then add a short summary')
      edit.dispatchEvent(new Event('input', { bubbles: true }))
    })
    await act(async () => {
      edit.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }))
    })
    expect(onEdit).toHaveBeenCalledWith('q1', 'Then add a short summary')

    await act(async () => root?.render(createElement(AgentComposerQueue, { queue, busy: false, held: true, onEdit, onRemove, onSendNow })))
    expect(container.textContent).toContain('Waiting for you')
    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-queued-send"]')!.click())
    expect(onSendNow).toHaveBeenCalledWith('q1')
  })
})

describe('slash commands', () => {
  beforeEach(() => setAgentKitEditMode('live'))

  it('lists the commands for /, and runs the one typed on Enter', async () => {
    const onOpenHistory = vi.fn()
    const onDraftChange = vi.fn()
    await mount(createElement(AgentChatPanel, props({ draft: '/', onOpenHistory, onDraftChange })))
    const names = Array.from(container.querySelectorAll('[data-testid="agent-slash-menu"] [data-testid^="agent-slash-"]')).map((item) => item.getAttribute('data-testid'))
    expect(names).toEqual(['agent-slash-new', 'agent-slash-history', 'agent-slash-model', 'agent-slash-draft', 'agent-slash-compare', 'agent-slash-help'])
    // Nothing to compare yet: offered, but not available.
    expect(container.querySelector('[data-testid="agent-slash-compare"]')?.getAttribute('aria-disabled')).toBe('true')

    await act(async () => root?.render(createElement(AgentChatPanel, props({ draft: '/hi', onOpenHistory, onDraftChange }))))
    await key({ key: 'Enter' })
    expect(onOpenHistory).toHaveBeenCalledOnce()
    expect(onDraftChange).toHaveBeenCalledWith('')
  })

  it('moves through the commands with the arrows and runs /new, /draft and /help', async () => {
    const onNewChat = vi.fn()
    await mount(createElement(AgentChatPanel, props({ draft: '/', onNewChat })))
    await key({ key: 'Enter' })
    expect(onNewChat).toHaveBeenCalledOnce()

    await act(async () => root?.render(createElement(AgentChatPanel, props({ draft: '/dr', onNewChat }))))
    expect(getAgentKitEditMode()).toBe('live')
    await key({ key: 'Tab' })
    expect(getAgentKitEditMode()).toBe('draft')

    await act(async () => root?.render(createElement(AgentChatPanel, props({ draft: '/h', onNewChat }))))
    await key({ key: 'ArrowDown' })
    await key({ key: 'Enter' })
    expect(container.querySelector('[data-testid="agent-composer-help"]')?.textContent).toContain('Stop the agent')
    await act(async () => root?.render(createElement(AgentChatPanel, props({ draft: '', onNewChat }))))
    await key({ key: 'Escape' })
    expect(container.querySelector('[data-testid="agent-composer-help"]')).toBeNull()
  })

  it('opens the agent and model menu for /model, and offers no /draft for an agent on this computer', async () => {
    await mount(createElement(AgentChatPanel, props({ draft: '/model' })))
    await key({ key: 'Enter' })
    expect(document.querySelector('.agent-model-control__menu')?.textContent).toContain('gpt-5.5')

    await act(async () => root?.render(createElement(AgentChatPanel, props({
      draft: '/', agents, agentId: 'codex', externalAgentName: 'Codex',
    }))))
    expect(container.querySelector('[data-testid="agent-slash-draft"]')).toBeNull()
    expect(container.querySelector('[data-testid="agent-slash-model"]')).toBeNull()
  })
})

describe('the footer', () => {
  it('names the agent and model in one control, with the Kition credits left', async () => {
    await mount(createElement(AgentChatPanel, props({
      agents, hostedAccountStatus: 'ready', hostedCredits: { balance: 1240, total: null },
    })))
    const control = container.querySelector('[data-testid="agent-model-control-trigger"]')!
    expect(control.textContent).toContain('Kition Agent·gpt-5.5')
    expect(control.querySelector('[data-testid="agent-model-control-credits"] [aria-hidden="true"]')?.textContent).toBe('1,240')
    expect(control.textContent).toContain('Kition credits left: 1,240')
    // The write mode is changed rarely: it is in "…", not in the footer row.
    const footer = container.querySelector('.agent-ai-footer')!
    expect(footer.querySelector('[data-testid="agent-kit-edit-mode"]')).toBeNull()
    await act(async () => footer.querySelector<HTMLButtonElement>('[data-testid="agent-composer-overflow"]')!.click())
    const menu = document.querySelector('[data-testid="agent-composer-overflow-menu"]')!
    expect(menu.querySelector('[data-testid="agent-kit-edit-mode-live"]')?.textContent).toBe('Edit directly')
    expect(menu.querySelector('[data-testid="agent-kit-edit-mode-draft"]')?.textContent).toBe('Draft first')
  })

  it('shows only the name of an agent on this computer, without the write mode', async () => {
    await mount(createElement(AgentChatPanel, props({ agents, agentId: 'codex', externalAgentName: 'Codex' })))
    expect(container.querySelector('[data-testid="agent-model-control-trigger"]')?.textContent).toContain('Codex')
    expect(container.querySelector('[data-testid="agent-model-control-trigger"]')?.textContent).not.toContain('gpt-5.5')
    expect(container.querySelector('[data-testid="agent-kit-edit-mode"]')).toBeNull()
  })

  it('keeps the write mode in … and moves the account action there too in a 340px panel (308px composer)', async () => {
    const widths: number[] = []
    const observers: ResizeObserverCallback[] = []
    class FakeResizeObserver {
      constructor(callback: ResizeObserverCallback) { observers.push(callback) }
      observe() {
        const width = widths.at(-1) ?? 0
        observers.forEach((callback) => callback([{ contentRect: { width } } as ResizeObserverEntry], this as any))
      }
      disconnect() {}
      unobserve() {}
    }
    vi.stubGlobal('ResizeObserver', FakeResizeObserver)
    try {
      widths.push(308)
      await mount(createElement(AgentChatPanel, props({ hostedAccountStatus: 'credits_low', draft: 'go' })))
      const footer = container.querySelector('.agent-ai-footer')!
      expect(footer.querySelector('[data-testid="agent-kit-edit-mode"]')).toBeNull()
      expect(footer.querySelector('[data-testid="agent-composer-kition-account"]')).toBeNull()
      const overflow = footer.querySelector<HTMLButtonElement>('[data-testid="agent-composer-overflow"]')!
      expect(overflow.getAttribute('aria-label')).toBe('More options')
      expect(Array.from(footer.children).map((child) => child.className.split(' ')[0])).toEqual([
        'agent-context-add', 'agent-ai-model-picker', 'agent-composer-tool', 'agent-ai-send',
      ])
      await act(async () => overflow.click())
      const menu = document.querySelector('[data-testid="agent-composer-overflow-menu"]')!
      expect(menu.querySelector('[data-testid="agent-kit-edit-mode-draft"]')?.textContent).toBe('Draft first')
      expect(menu.querySelector('[data-testid="agent-composer-kition-account"]')?.textContent).toBe('Top up credits')
      await act(async () => root?.unmount())
      root = null

      widths.push(376)
      await mount(createElement(AgentChatPanel, props({ hostedAccountStatus: 'credits_low', draft: 'go' })))
      const wide = container.querySelector('.agent-ai-footer')!
      expect(wide.querySelector('[data-testid="agent-composer-overflow"]')).not.toBeNull()
      expect(wide.querySelector('[data-testid="agent-kit-edit-mode"]')).toBeNull()
      expect(wide.querySelector('[data-testid="agent-composer-kition-account"]')?.textContent).toBe('Top up credits')
    } finally {
      vi.unstubAllGlobals()
    }
  })
})

describe('switching agents', () => {
  beforeEach(() => {
    vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} })
  })
  afterEach(() => { vi.unstubAllGlobals() })

  const pick = async (testId: string) => {
    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-model-control-trigger"]')!.click())
    await act(async () => document.querySelector<HTMLElement>(`[data-testid="${testId}"]`)!.click())
  }
  const confirmLine = () => container.querySelector('[data-testid="agent-switch-confirm"]')

  it('switches at once while the chat is empty', async () => {
    const onAgentChange = vi.fn()
    await mount(createElement(AgentChatPanel, props({ agents, onAgentChange })))
    await pick('agent-model-control-agent-codex')
    expect(onAgentChange).toHaveBeenCalledWith('codex')
    expect(confirmLine()).toBeNull()
  })

  it('asks under the control first when the chat has content, and starts the new chat only on Start', async () => {
    const onAgentChange = vi.fn()
    await mount(createElement(AgentChatPanel, props({ agents, onAgentChange, draft: 'half a thought' })))
    await pick('agent-model-control-agent-codex')
    expect(onAgentChange).not.toHaveBeenCalled()
    expect(confirmLine()?.textContent).toContain('Switching to Codex starts a new chat')
    expect(confirmLine()?.getAttribute('role')).toBe('group')
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 10)) })
    expect(document.activeElement?.getAttribute('data-testid')).toBe('agent-switch-start')
    // The line sits under the footer, not in it.
    expect(container.querySelector('.agent-ai-footer [data-testid="agent-switch-confirm"]')).toBeNull()

    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-switch-cancel"]')!.click())
    expect(confirmLine()).toBeNull()
    expect(onAgentChange).not.toHaveBeenCalled()

    await pick('agent-model-control-agent-codex')
    await act(async () => {
      confirmLine()!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    })
    expect(confirmLine()).toBeNull()
    expect(onAgentChange).not.toHaveBeenCalled()

    await pick('agent-model-control-agent-codex')
    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-switch-start"]')!.click())
    expect(onAgentChange).toHaveBeenCalledWith('codex')
    expect(confirmLine()).toBeNull()
  })

  it('asks before going back to Kition Agent from an agent on this computer with a pasted text', async () => {
    const onAgentChange = vi.fn()
    await mount(createElement(AgentChatPanel, props({
      agents, agentId: 'codex', externalAgentName: 'Codex', onAgentChange,
      pastedTexts: [{ id: 'p1', text: 'x'.repeat(3000) }],
    })))
    await pick('agent-model-control-model')
    expect(confirmLine()?.textContent).toContain('Switching to Kition Agent starts a new chat')
    expect(onAgentChange).not.toHaveBeenCalled()
  })

  it('asks for a document attached beyond the open one and for a branched conversation, not for the open document', async () => {
    const onAgentChange = vi.fn()
    await mount(createElement(AgentChatPanel, props({
      agents, onAgentChange, currentDocumentPath: 'Open.md', documentContextPaths: ['Open.md'],
    })))
    await pick('agent-model-control-agent-codex')
    expect(confirmLine()).toBeNull()
    expect(onAgentChange).toHaveBeenCalledWith('codex')
    await act(async () => root?.unmount())

    const attached = vi.fn()
    await mount(createElement(AgentChatPanel, props({
      agents, onAgentChange: attached, currentDocumentPath: 'Open.md', documentContextPaths: ['Open.md', 'Brief.md'],
    })))
    await pick('agent-model-control-agent-codex')
    expect(confirmLine()?.textContent).toContain('Switching to Codex starts a new chat')
    expect(attached).not.toHaveBeenCalled()
    await act(async () => root?.unmount())

    const branched = vi.fn()
    await mount(createElement(AgentChatPanel, props({
      agents, onAgentChange: branched,
      chatHistory: { replaced: [], branch: { title: 'Launch plan', transcript: [{ role: 'user', text: 'Plan the launch' }] } },
    })))
    await pick('agent-model-control-agent-codex')
    expect(confirmLine()?.textContent).toContain('Switching to Codex starts a new chat')
    expect(branched).not.toHaveBeenCalled()
  })

  it('says the chat stays in the history when the agent runs in a terminal', async () => {
    const onAgentChange = vi.fn()
    const withClaude = [...agents, { id: 'claude', name: 'Claude Code', kind: 'terminal', installed: true } as AgentStatus]
    await mount(createElement(AgentChatPanel, props({ agents: withClaude, onAgentChange, draft: 'half a thought' })))
    await pick('agent-model-control-agent-claude')
    expect(confirmLine()?.textContent).toContain('Switching to Claude Code starts a new chat; this one stays in the history with your message')
    expect(onAgentChange).not.toHaveBeenCalled()
  })

  it('leaves the model and the remembered agent as they were on Cancel, and sets them on Start', async () => {
    window.localStorage.removeItem('kition.agent.lastLocal')
    const onAgentChange = vi.fn()
    await mount(createElement(AgentChatPanel, props({ agents, onAgentChange, draft: 'half a thought' })))
    await pick('agent-model-control-agent-codex')
    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-switch-cancel"]')!.click())
    expect(window.localStorage.getItem('kition.agent.lastLocal')).toBeNull()
    await pick('agent-model-control-agent-codex')
    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-switch-start"]')!.click())
    expect(onAgentChange).toHaveBeenCalledWith('codex')
    expect(window.localStorage.getItem('kition.agent.lastLocal')).toBe('codex')
    await act(async () => root?.unmount())

    // Back to Kition Agent on one of its models: the model is chosen only once the switch goes ahead.
    const onModelChange = vi.fn()
    const toKition = vi.fn()
    await mount(createElement(AgentChatPanel, props({
      agents, agentId: 'codex', externalAgentName: 'Codex', onAgentChange: toKition, onModelChange, draft: 'half a thought',
    })))
    await pick('agent-model-control-model')
    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-switch-cancel"]')!.click())
    expect(onModelChange).not.toHaveBeenCalled()
    expect(toKition).not.toHaveBeenCalled()
    await pick('agent-model-control-model')
    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-switch-start"]')!.click())
    expect(toKition).toHaveBeenCalledWith('kition')
    expect(onModelChange).toHaveBeenCalledWith(model.key)
  })
})

describe('paste and references', () => {
  it('makes a long pasted text a chip and leaves a short one in the box', async () => {
    const onPasteText = vi.fn()
    await mount(createElement(AgentChatPanel, props({ onPasteText })))
    const paste = (text: string) => {
      const event = new Event('paste', { bubbles: true, cancelable: true }) as any
      event.clipboardData = { files: [], getData: () => text }
      let allowed = true
      act(() => { allowed = textarea().dispatchEvent(event) })
      return allowed
    }
    expect(paste('short')).toBe(true)
    expect(onPasteText).not.toHaveBeenCalled()
    const long = 'x'.repeat(2001)
    expect(paste(long)).toBe(false)
    expect(onPasteText).toHaveBeenCalledWith(long)

    await act(async () => root?.render(createElement(AgentChatPanel, props({ onPasteText, pastedTexts: [{ id: 'p1', text: long }], onRemovePastedText: vi.fn() }))))
    expect(container.querySelector('[data-testid="agent-composer-pasted"]')?.textContent).toBe('Pasted text')
  })

  it('names pasted images Image 1, Image 2', async () => {
    const onImportFiles = vi.fn().mockResolvedValue(['Attachments/screenshot.png', 'Attachments/screenshot-2.png'])
    let paths: string[] = []
    const onAddDocumentContext = vi.fn((path: string) => { paths = [...paths, path] })
    await mount(createElement(AgentChatPanel, props({ onImportFiles, onAddDocumentContext })))
    const event = new Event('paste', { bubbles: true, cancelable: true }) as any
    const image = new File(['png'], 'image.png', { type: 'image/png' })
    event.clipboardData = { files: [image, image], getData: () => '' }
    await act(async () => {
      textarea().dispatchEvent(event)
      await Promise.resolve()
    })
    expect(onImportFiles).toHaveBeenCalled()
    await act(async () => root?.render(createElement(AgentChatPanel, props({ onImportFiles, onAddDocumentContext, documentContextPaths: paths, attachedDocumentPaths: paths }))))
    const chips = Array.from(container.querySelectorAll('[data-testid="agent-composer-reference"]')).map((chip) => chip.textContent)
    expect(chips).toEqual(['Image 1', 'Image 2'])
  })

  it('lists @ references under Current selection, Open documents, Recent and Workspace files', async () => {
    window.localStorage.setItem('kition.agent.recent-mentions.v1', JSON.stringify(['Docs/Recent.md']))
    const doc = (path: string, title: string) => ({ kind: 'file', path, name: `${title}.md`, title, format: 'markdown' })
    await mount(createElement(AgentChatPanel, props({
      draft: '@',
      currentDocumentPath: 'Docs/Current.md',
      openDocumentPaths: ['Docs/Current.md', 'Docs/Open.md'],
      mentionableDocuments: [doc('Docs/Other.md', 'Other'), doc('Docs/Recent.md', 'Recent'), doc('Docs/Open.md', 'Open'), doc('Docs/Current.md', 'Current')],
    })))
    const headings = Array.from(container.querySelectorAll('.agent-mention-menu .kui-list-heading')).map((heading) => heading.textContent)
    expect(headings).toEqual(['Current selection', 'Open documents', 'Recent', 'Workspace files'])
    const rows = Array.from(container.querySelectorAll<HTMLElement>('[data-mention-path]')).map((row) => row.dataset.mentionPath)
    expect(rows).toEqual(['Docs/Current.md', 'Docs/Open.md', 'Docs/Recent.md', 'Docs/Other.md'])
    expect(container.querySelector('[data-mention-path="Docs/Other.md"] svg')).not.toBeNull()
    window.localStorage.removeItem('kition.agent.recent-mentions.v1')
  })
})
