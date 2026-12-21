import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { AgentSession } from '@/api/agent'
import { formatRelativeWorkspaceTime } from '@/features/workspace/lib/workspace'
import { WorkspaceAgentHistory, type AgentChatHistoryModel } from './WorkspaceAgentHistory'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true
// cmdk keeps the selected row in view; jsdom has no layout.
Element.prototype.scrollIntoView = vi.fn()

const now = new Date().toISOString()

const sessions: AgentSession[] = [
  { id: 1, user_id: 1, title: 'New chat', agent: 'kition', active_document_path: 'Docs/Budget.ksheet', created_at: now, updated_at: now },
  { id: 2, user_id: 1, title: 'Trip plan', agent: 'claude', created_at: now, updated_at: now },
  { id: 3, user_id: 1, title: 'Launch notes', agent: 'kition', created_at: now, updated_at: '2020-01-01T00:00:00.000Z' },
]

const titles: Record<number, string> = { 1: 'Quarterly budget', 2: 'Trip plan', 3: 'Launch notes' }
const contents: Record<number, string> = {
  1: 'Sum the budget lines.\nThe total is 4,200 euros after the travel costs.',
  2: 'Book the train to Lyon on Friday.',
  3: 'Write the release notes.',
}

let container: HTMLDivElement
let root: Root | null = null

function chats(overrides: Partial<AgentChatHistoryModel> = {}): AgentChatHistoryModel {
  return {
    titleOf: (session) => titles[session.id] ?? '',
    isPinned: (id) => id === 3,
    contentOf: (id) => contents[id] ?? '',
    rename: vi.fn(),
    togglePin: vi.fn(),
    remove: vi.fn(),
    loadContent: vi.fn(() => () => undefined),
    ...overrides,
  }
}

function render(props: Partial<Parameters<typeof WorkspaceAgentHistory>[0]> = {}) {
  const all = {
    open: true,
    onOpenChange: vi.fn(),
    anchor: createElement('button', { type: 'button' }, 'History'),
    sessions,
    activeSessionId: 2,
    chats: chats(),
    onSelectSession: vi.fn(),
    ...props,
  }
  act(() => root!.render(createElement(WorkspaceAgentHistory, all)))
  return all
}

const popover = () => document.querySelector<HTMLElement>('[data-testid="agent-history"]')
const rows = () => Array.from(document.querySelectorAll<HTMLElement>('[data-testid="agent-history-row"]'))
const titlesShown = () => rows().map((row) => row.querySelector('.workspace-agent-history-title')?.textContent)

function search(text: string) {
  const input = popover()!.querySelector<HTMLInputElement>('input')!
  const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!
  act(() => {
    setValue.call(input, text)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

function press(element: Element, key: string) {
  act(() => {
    element.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }))
  })
}

beforeEach(() => {
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  container.remove()
})

describe('WorkspaceAgentHistory', () => {
  it('is a dialog named Agent history, pinned chats first, each row with its agent, title, document and time', () => {
    render()
    expect(popover()?.getAttribute('role')).toBe('dialog')
    expect(popover()?.getAttribute('aria-label')).toBe('Agent history')
    const headings = Array.from(popover()!.querySelectorAll('[cmdk-group-heading]')).map((heading) => heading.textContent)
    expect(headings).toEqual(['Pinned', 'Today'])
    expect(titlesShown()).toEqual(['Launch notes', 'Quarterly budget', 'Trip plan'])

    const budget = rows()[1]
    expect(budget.querySelector('.agent-monogram')?.getAttribute('data-agent')).toBe('kition')
    expect(budget.querySelector('.workspace-agent-history-document')?.textContent).toBe('Budget.ksheet')
    expect(budget.querySelector('small')?.textContent).toBe('now')
    expect(rows()[2].querySelector('.agent-monogram')?.getAttribute('data-agent')).toBe('claude')
    expect(rows()[2].classList.contains('is-active')).toBe(true)
  })

  it('finds a chat by its title, the match highlighted', () => {
    const model = chats()
    render({ chats: model })
    search('trip')
    expect(titlesShown()).toEqual(['Trip plan'])
    expect(rows()[0].querySelector('mark')?.textContent).toBe('Trip')
    expect(rows()[0].querySelector('[data-testid="agent-history-snippet"]')).toBeNull()
    // A search reads the messages of the chats not read yet.
    expect(model.loadContent).toHaveBeenCalledWith(expect.any(Set))
  })

  it('stops reading messages when the history closes, reads again for the chats listed now, and forgets failed reads on close', () => {
    const stop = vi.fn()
    const model = chats({ loadContent: vi.fn(() => stop) })
    const props = render({ chats: model })
    search('train')
    expect(model.loadContent).toHaveBeenCalledTimes(1)
    const failed = vi.mocked(model.loadContent).mock.calls[0][0]

    // The chats changed: the reading of the old list stops and one of the new list starts, with the same failures.
    const loadListedNow = vi.fn((_failed: Set<number>) => stop)
    render({ ...props, chats: { ...model, loadContent: loadListedNow } })
    expect(stop).toHaveBeenCalledTimes(1)
    expect(loadListedNow).toHaveBeenCalledWith(failed)

    render({ ...props, open: false })
    expect(stop).toHaveBeenCalledTimes(2)
    const reopened = chats({ loadContent: vi.fn(() => stop) })
    render({ ...props, open: true, chats: reopened })
    search('train')
    expect(vi.mocked(reopened.loadContent).mock.calls[0][0]).not.toBe(failed)
  })

  it('finds a chat by its messages, with the words around the match', () => {
    render()
    search('4,200 EUROS')
    expect(titlesShown()).toEqual(['Quarterly budget'])
    const snippet = rows()[0].querySelector('[data-testid="agent-history-snippet"]')
    expect(snippet?.querySelector('mark')?.textContent).toBe('4,200 euros')
    expect(snippet?.textContent).toContain('The total is 4,200 euros after the travel costs.')
  })

  it('says so when no chat matches', () => {
    render()
    search('no such words')
    expect(rows()).toHaveLength(0)
    expect(popover()?.textContent).toContain('No matching chats.')
  })

  it('opens a chat from its row', () => {
    const props = render()
    act(() => rows()[2].click())
    expect(props.onSelectSession).toHaveBeenCalledWith(sessions[1])
  })

  it('renames a chat in its row: Enter keeps the name, Esc ends the rename and leaves the history open', () => {
    const model = chats()
    const props = render({ chats: model })
    act(() => rows()[1].querySelector<HTMLButtonElement>('button[aria-label="Rename"]')!.click())
    const field = document.querySelector<HTMLInputElement>('[data-testid="agent-history-rename"]')!
    expect(field.value).toBe('Quarterly budget')
    expect(props.onSelectSession).not.toHaveBeenCalled()

    const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!
    act(() => {
      setValue.call(field, 'Budget 2027')
      field.dispatchEvent(new Event('input', { bubbles: true }))
    })
    press(field, 'Enter')
    expect(model.rename).toHaveBeenCalledWith(1, 'Budget 2027')
    expect(document.querySelector('[data-testid="agent-history-rename"]')).toBeNull()

    act(() => rows()[1].querySelector<HTMLButtonElement>('button[aria-label="Rename"]')!.click())
    press(document.querySelector('[data-testid="agent-history-rename"]')!, 'Escape')
    expect(model.rename).toHaveBeenCalledTimes(1)
    expect(props.onOpenChange).not.toHaveBeenCalled()
    expect(document.querySelector('[data-testid="agent-history-rename"]')).toBeNull()
  })

  it('runs a focused row action on Enter or Space instead of opening the chat', () => {
    const model = chats()
    const props = render({ chats: model })
    const action = (label: string) => {
      const button = rows()[1].querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)!
      act(() => button.focus())
      return button
    }
    press(action('Pin'), 'Enter')
    expect(model.togglePin).toHaveBeenCalledTimes(1)
    press(action('Pin'), ' ')
    expect(model.togglePin).toHaveBeenCalledTimes(2)
    expect(model.togglePin).toHaveBeenLastCalledWith(1)
    press(action('Delete'), 'Enter')
    expect(model.remove).toHaveBeenCalledTimes(1)
    expect(model.remove).toHaveBeenCalledWith(sessions[0])
    press(action('Delete'), ' ')
    expect(model.remove).toHaveBeenCalledTimes(2)
    press(action('Rename'), ' ')
    expect(document.querySelector('[data-testid="agent-history-rename"]')).not.toBeNull()
    press(document.querySelector('[data-testid="agent-history-rename"]')!, 'Escape')
    press(action('Rename'), 'Enter')
    expect(document.querySelector('[data-testid="agent-history-rename"]')).not.toBeNull()
    press(document.querySelector('[data-testid="agent-history-rename"]')!, 'Escape')
    expect(model.rename).not.toHaveBeenCalled()
    expect(props.onSelectSession).not.toHaveBeenCalled()
    // Enter on the row itself still opens it.
    press(popover()!.querySelector('input')!, 'Enter')
    expect(props.onSelectSession).toHaveBeenCalledTimes(1)
  })

  it('pins, unpins and deletes a chat from its row without opening it', () => {
    const model = chats()
    const props = render({ chats: model })
    const pin = rows()[1].querySelector<HTMLButtonElement>('button[aria-label="Pin"]')!
    expect(pin.getAttribute('aria-pressed')).toBe('false')
    act(() => pin.click())
    expect(model.togglePin).toHaveBeenCalledWith(1)
    const unpin = rows()[0].querySelector<HTMLButtonElement>('button[aria-label="Unpin"]')!
    expect(unpin.getAttribute('aria-pressed')).toBe('true')

    act(() => rows()[2].querySelector<HTMLButtonElement>('button[aria-label="Delete"]')!.click())
    expect(model.remove).toHaveBeenCalledWith(sessions[1])
    expect(props.onSelectSession).not.toHaveBeenCalled()
  })

  it('shows a localized title for a chat that has none yet, and its rename starts empty', () => {
    const model = chats({ titleOf: () => '' })
    render({ chats: model, sessions: [sessions[1]] })
    expect(titlesShown()).toEqual(['New chat'])

    act(() => rows()[0].querySelector<HTMLButtonElement>('button[aria-label="Rename"]')!.click())
    const field = document.querySelector<HTMLInputElement>('[data-testid="agent-history-rename"]')!
    expect(field.value).toBe('')
    // Enter on nothing typed keeps no title; the field stays for a name.
    press(field, 'Enter')
    expect(model.rename).not.toHaveBeenCalled()
  })

  it('says when a chat was last used in the interface language', () => {
    const at = Date.parse('2026-12-21T12:00:00.000Z')
    const ago = (seconds: number) => new Date(at - seconds * 1000).toISOString()
    expect(formatRelativeWorkspaceTime(ago(10), 'en-US', at)).toBe('now')
    expect(formatRelativeWorkspaceTime(ago(5 * 60), 'en-US', at)).toBe('5 minutes ago')
    expect(formatRelativeWorkspaceTime(ago(30 * 3600), 'en-US', at)).toBe('yesterday')
    expect(formatRelativeWorkspaceTime(ago(30 * 3600), 'fr-FR', at)).toBe('hier')
    expect(formatRelativeWorkspaceTime(ago(3 * 3600), 'zh-CN', at)).toBe('3小时前')
    expect(formatRelativeWorkspaceTime(ago(3 * 86400), 'es-ES', at)).toBe('hace 3 días')
  })
})
