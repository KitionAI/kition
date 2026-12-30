import { act, createElement, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import type { KitCheckpoint } from '@kition/sdk/protocol'

import type { AgentSessionEventsSessionEvent } from '@/api/generated/agent-session-events'
import { installKitCatalog, type KitManifest } from '@/lib/kitCatalog'
import { applySessionEvent, emptyAgentSessionView } from '../lib/agentSessionView'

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
vi.mock('@/features/settings/hooks/useDesktopSettings', () => ({
  useDesktopSettings: () => ({ settings: { general: { language: 'en', debug: false } } }),
}))

import { AgentConversation } from './AgentConversation'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

// A kit no build ships, so nothing here leans on a real kit's manifest.
const INK: KitManifest = {
  id: 'kit.ink',
  name: 'Ink',
  engine: { module: 'ink_engine', class: 'InkFile' },
  formats: [{ id: 'ink', extensions: ['kink'], role: 'edit' }],
  agent: { prefix: 'ink' },
}
beforeAll(() => installKitCatalog([INK]))

type Body = { type: string } & Record<string, unknown>
const PATH = 'Decks/Launch.kink'

/** A one-turn log whose events are one second apart from `at` 1 000. */
function viewOf(bodies: Body[], reply = '') {
  const list = [
    { type: 'turn/start', turn: 1 },
    { type: 'step/start', turn: 1, step: 1 },
    { type: 'user/message', content: [{ type: 'text', text: 'Make the title larger' }], source: { kind: 'user' } },
    ...bodies,
    ...(reply ? [{ type: 'assistant/message', content: reply, model: 'm', stopReason: 'end_turn' }] : []),
    { type: 'turn/end', turn: 1, reason: 'completed' },
  ].map((body, index) => ({ seq: index, at: (index + 1) * 1000, ...body }) as AgentSessionEventsSessionEvent)
  return list.reduce(applySessionEvent, emptyAgentSessionView())
}

const kitRun = (args: Record<string, unknown>, output: Record<string, unknown> = {}): Body[] => [
  { type: 'tool/call', callId: 'k1', name: 'ink_run', arguments: { path: PATH, ...args } },
  { type: 'tool/result', callId: 'k1', name: 'ink_run', isError: false, content: [], value: { name: 'ink_run', summary: 'Ran 2 commands', output } },
]
const liveRun = kitRun(
  { target: { page: 1 }, steps: [{ command: 'page.setBackground' }, { command: 'text.setSize' }] },
  { completed: [], changes: { created: [], changed: [{ id: 'title', type: 'Text' }, { id: 'p1', type: 'Page' }], moved: [], deleted: [] } },
)
// The run's call is at 4 000 and its result at 5 000.
const cp = (id: string, time: number, origin: string, version: string): KitCheckpoint => ({ id, time, origin, version })

describe('the changes card of a turn', () => {
  let container: HTMLDivElement
  let root: Root

  beforeEach(() => {
    vi.clearAllMocks()
    container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
  })

  afterEach(async () => {
    await act(async () => root.unmount())
    container.remove()
  })

  async function mount(props: Partial<ComponentProps<typeof AgentConversation>>) {
    const handlers = { onOpenPath: vi.fn(), onOpenArtifact: vi.fn(), onLocatePath: vi.fn() }
    await act(async () => root.render(createElement(AgentConversation, { view: viewOf(liveRun), busy: false, ...handlers, ...props })))
    return handlers
  }

  const card = () => container.querySelector('[data-testid="agent-turn-change"]')!
  const button = (id: string) => container.querySelector<HTMLButtonElement>(`[data-testid="agent-turn-change-${id}"]`)!

  it('names each document by its file name, where and how much changed, and what ran', async () => {
    await mount({})
    expect(container.querySelectorAll('[data-testid="agent-turn-change"]')).toHaveLength(1)
    expect(card().querySelector('.agent-turn-change-name')?.textContent).toBe('Launch.kink')
    expect(card().querySelector('.agent-turn-change-name')?.getAttribute('title')).toBe(PATH)
    expect(card().querySelector('[data-kit-icon="ink"]')).not.toBeNull()
    expect(card().querySelector('.agent-turn-change-scope')?.textContent).toBe('Page 1 · 2 changes')
    expect(card().querySelector('.agent-turn-change-summary')?.textContent).toBe('Ran page.setBackground, text.setSize')
    expect(button('undo').textContent).toBe('Undo this turn')
  })

  it('locates the changed object: reveals it in the kit and opens the document', async () => {
    const { onLocatePath, onOpenPath } = await mount({})
    await act(async () => button('locate').click())
    expect(kits.revealInKit).toHaveBeenCalledWith(PATH, { objectId: 'title', page: 1 })
    expect(onLocatePath).toHaveBeenCalledWith(PATH)
    expect(onOpenPath).not.toHaveBeenCalled()
  })

  it('compares the turn in the version history, from its "before" to its "after"', async () => {
    history.documentCheckpoints.mockResolvedValue([cp('a2', 4_800, 'agent', 'v2'), cp('s1', 4_100, 'save', 'v1')])
    await mount({})
    await act(async () => button('compare').click())
    expect(kits.whenKitDocumentMounted).toHaveBeenCalledWith(PATH)
    expect(history.requestDocumentHistory).toHaveBeenCalledWith(PATH, { before: 's1', after: 'a2' })
  })

  it('undoes the turn while the document is as the turn left it', async () => {
    history.documentCheckpoints.mockResolvedValue([cp('a2', 4_800, 'agent', 'v2'), cp('s1', 4_100, 'save', 'v1')])
    history.currentDocumentVersion.mockResolvedValue('v2')
    await mount({})
    await act(async () => button('undo').click())
    expect(history.restoreDocumentCheckpoint).toHaveBeenCalledWith(PATH, expect.objectContaining({ id: 's1' }), "Undo the AI's turn")
    expect(container.querySelector('[data-testid="agent-turn-change-note"]')?.textContent).toContain('Undone.')
    expect(container.querySelector('[data-testid="agent-turn-change-undo"]')).toBeNull()
  })

  it('offers Compare only, and says why, once the person edited the document after the turn', async () => {
    history.documentCheckpoints.mockResolvedValue([cp('a2', 4_800, 'agent', 'v2'), cp('s1', 4_100, 'save', 'v1')])
    history.currentDocumentVersion.mockResolvedValue('v3')
    await mount({})
    await act(async () => button('undo').click())
    expect(history.restoreDocumentCheckpoint).not.toHaveBeenCalled()
    expect(container.querySelector('[data-testid="agent-turn-change-note"]')?.textContent)
      .toBe('You edited this document after the AI; compare instead.')
    expect(container.querySelector('[data-testid="agent-turn-change-undo"]')).toBeNull()
    expect(button('compare')).not.toBeNull()
  })

  it('discards the draft for a turn that wrote to the agent\'s draft', async () => {
    await mount({ view: viewOf(kitRun({ draft: true, steps: [{ command: 'text.setSize' }] }, { draft: true })) })
    expect(card().getAttribute('data-mode')).toBe('draft')
    expect(button('undo').textContent).toBe('Discard draft')
    await act(async () => button('undo').click())
    expect(kits.discardAgentDraft).toHaveBeenCalledWith(PATH)
    expect(history.restoreDocumentCheckpoint).not.toHaveBeenCalled()
    await act(async () => button('compare').click())
    expect(kits.reviewAgentDraft).toHaveBeenCalledWith(PATH)
  })

  it('says that the agent changed the draft since, and does not call it discarded', async () => {
    vi.mocked(kits.discardAgentDraft).mockResolvedValueOnce('stale' as never)
    await mount({ view: viewOf(kitRun({ draft: true, steps: [{ command: 'text.setSize' }] }, { draft: true })) })
    await act(async () => button('undo').click())
    expect(container.querySelector('[data-testid="agent-turn-change-note"]')).toBeNull()
    expect(button('undo').textContent).toBe('Discard draft')
  })

  it('shows no card while the turn still runs', async () => {
    await mount({ busy: true, view: { ...viewOf(liveRun), turns: viewOf(liveRun).turns.map((turn) => ({ ...turn, end: undefined })) } })
    expect(container.querySelector('[data-testid="agent-turn-changes"]')).toBeNull()
  })

  it('shows a document the reply names as a chip with its kit icon and file name that locates it', async () => {
    const { onLocatePath, onOpenPath } = await mount({ view: viewOf(liveRun, `I enlarged the title in \`${PATH}\`.`) })
    const chip = container.querySelector<HTMLButtonElement>('.agent-message.is-assistant .agent-inline-path')!
    expect(chip.textContent).toBe('Launch.kink')
    expect(chip.getAttribute('title')).toBe(PATH)
    expect(chip.querySelector('img.agent-inline-path-icon')?.getAttribute('src')).toContain('kit-icons/ink-small.svg')
    expect(container.querySelector('.agent-message.is-assistant')?.textContent).not.toContain('@')
    await act(async () => chip.click())
    expect(kits.revealInKit).toHaveBeenCalledWith(PATH, { objectId: 'title', page: 1 })
    expect(onLocatePath).toHaveBeenCalledWith(PATH)
    expect(onOpenPath).not.toHaveBeenCalled()
  })

  it('shows an object the reply links to as a chip named by the link that locates that object', async () => {
    const reply = `I moved [the photo](<${PATH}#objectId=photo&page=2>) next to the title.`
    const { onLocatePath, onOpenPath } = await mount({ view: viewOf(liveRun, reply) })
    const chip = container.querySelector<HTMLButtonElement>('.agent-message.is-assistant .agent-inline-path')!
    expect(chip.textContent).toBe('the photo')
    expect(chip.getAttribute('title')).toBe(PATH)
    expect(chip.querySelector('img.agent-inline-path-icon')?.getAttribute('src')).toContain('kit-icons/ink-small.svg')
    await act(async () => chip.click())
    expect(kits.revealInKit).toHaveBeenCalledExactlyOnceWith(PATH, { objectId: 'photo', page: 2 })
    expect(onLocatePath).toHaveBeenCalledExactlyOnceWith(PATH)
    expect(onOpenPath).not.toHaveBeenCalled()
  })

  it('opens a linked object of a document this turn did not change', async () => {
    const { onLocatePath } = await mount({ view: viewOf([], 'It is on [slide 3](Decks/Other.kink#slide=3).') })
    await act(async () => container.querySelector<HTMLButtonElement>('.agent-inline-path')!.click())
    expect(kits.revealInKit).toHaveBeenCalledExactlyOnceWith('Decks/Other.kink', { slide: 3 })
    expect(onLocatePath).toHaveBeenCalledExactlyOnceWith('Decks/Other.kink')
  })
})
