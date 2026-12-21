import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { KitCheckpoint } from '@kition/sdk/protocol'
import type { AgentDocumentChanges } from '../lib/agentTurnChanges'

const recorded = vi.hoisted(() => [] as string[])
vi.mock('@/services/desktopState', () => ({ recordChecklistItem: (item: string) => void recorded.push(item) }))
const kits = vi.hoisted(() => ({
  revealInKit: vi.fn(),
  whenKitDocumentMounted: vi.fn(async (path: string) => ({ path })),
  useAgentDraft: vi.fn(() => true),
  discardAgentDraft: vi.fn(async () => {}),
  reviewAgentDraft: vi.fn(),
}))
const history = vi.hoisted(() => ({
  documentCheckpoints: vi.fn(async (): Promise<KitCheckpoint[]> => []),
  currentDocumentVersion: vi.fn(async (): Promise<string | null> => null),
  restoreDocumentCheckpoint: vi.fn(async () => {}),
  requestDocumentHistory: vi.fn(),
}))
vi.mock('@/features/kits/public', () => kits)
vi.mock('@/features/history/public', () => history)

import { AgentTurnChanges } from './AgentTurnChanges'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const PATH = 'Notes/Plan.md'
const changes: AgentDocumentChanges = {
  path: PATH,
  mode: 'live',
  commands: ['text.setSize'],
  summaries: [],
  objects: [],
  changeCount: 1,
  parts: [],
  ranges: [],
  created: false,
  rewritten: false,
  firstAt: 4_000,
  lastAt: 5_000,
}
const cp = (id: string, time: number, origin: string, version: string): KitCheckpoint => ({ id, time, origin, version })

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.clearAllMocks()
  recorded.length = 0
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
})

async function undo(each: AgentDocumentChanges) {
  await act(async () => root.render(createElement(AgentTurnChanges, { changes: [each], locale: 'en-US', onOpen: vi.fn() })))
  await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-turn-change-undo"]')?.click())
}

describe("the AI's change and Getting Started", () => {
  it("checks off the AI item when the person undoes the AI's turn", async () => {
    history.documentCheckpoints.mockResolvedValue([cp('a2', 4_800, 'agent', 'v2'), cp('s1', 4_100, 'save', 'v1')])
    history.currentDocumentVersion.mockResolvedValue('v2')
    await undo(changes)
    expect(history.restoreDocumentCheckpoint).toHaveBeenCalled()
    expect(recorded).toEqual(['agentChange'])
  })

  it('checks nothing off when the undo is not made (the person edited after the turn)', async () => {
    history.documentCheckpoints.mockResolvedValue([cp('a2', 4_800, 'agent', 'v2'), cp('s1', 4_100, 'save', 'v1')])
    history.currentDocumentVersion.mockResolvedValue('v3')
    await undo(changes)
    expect(history.restoreDocumentCheckpoint).not.toHaveBeenCalled()
    expect(recorded).toEqual([])
  })

  it('leaves a discarded draft to the draft itself (discardAgentDraft records it)', async () => {
    await undo({ ...changes, mode: 'draft' })
    expect(kits.discardAgentDraft).toHaveBeenCalledWith(PATH)
    expect(recorded).toEqual([])
  })
})
