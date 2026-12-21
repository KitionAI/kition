/**
 * The + menu draws into the chat panel's layer, outside the composer: a window-placed menu drawn inside the
 * composer's blurred backdrop would be placed in the composer's coordinates. Its button stays the footer's own
 * `agent-context-add` item.
 */
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { AgentContextAddMenu } from './AgentContextAddMenu'
import { AgentMenuLayer } from './agentMenuLayer'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let panel: HTMLDivElement
let composer: HTMLDivElement
let root: Root | null = null

beforeEach(() => {
  panel = document.createElement('div')
  composer = document.createElement('div')
  composer.className = 'agent-chat-composer'
  panel.appendChild(composer)
  document.body.appendChild(panel)
  root = createRoot(composer)
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  panel.remove()
})

describe('the + menu inside a chat panel', () => {
  it('opens in the panel layer, outside the composer, and gives the focus back to +', async () => {
    const onRequestDocumentReference = vi.fn()
    await act(async () => root!.render(createElement(
      AgentMenuLayer.Provider,
      { value: panel },
      createElement(AgentContextAddMenu, { localSourceCount: 0, onRequestDocumentReference }),
    )))

    const trigger = composer.querySelector<HTMLButtonElement>('.agent-context-add > .agent-context-add__trigger')!
    expect(trigger.getAttribute('aria-expanded')).toBe('false')
    await act(async () => trigger.click())

    const menu = panel.querySelector('[data-testid="agent-context-add-menu"]')
    expect(menu).not.toBeNull()
    expect(composer.contains(menu)).toBe(false)
    expect(trigger.getAttribute('aria-expanded')).toBe('true')

    const item = menu!.querySelector<HTMLButtonElement>('[role="menuitem"]')!
    expect(item.textContent).toContain('Workspace document')
    await act(async () => item.click())
    expect(onRequestDocumentReference).toHaveBeenCalledOnce()
    expect(panel.querySelector('[data-testid="agent-context-add-menu"]')).toBeNull()
    expect(document.activeElement).toBe(trigger)
  })

  it('closes on Escape and on a second press of +', async () => {
    await act(async () => root!.render(createElement(
      AgentMenuLayer.Provider,
      { value: panel },
      createElement(AgentContextAddMenu, { localSourceCount: 0, onRequestDocumentReference: vi.fn() }),
    )))
    const trigger = composer.querySelector<HTMLButtonElement>('.agent-context-add__trigger')!

    await act(async () => trigger.click())
    const item = panel.querySelector<HTMLButtonElement>('[role="menuitem"]')!
    await act(async () => {
      item.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    })
    expect(panel.querySelector('[data-testid="agent-context-add-menu"]')).toBeNull()

    await act(async () => trigger.click())
    expect(panel.querySelector('[data-testid="agent-context-add-menu"]')).not.toBeNull()
    await act(async () => {
      trigger.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }))
      trigger.click()
    })
    expect(panel.querySelector('[data-testid="agent-context-add-menu"]')).toBeNull()
  })
})
