import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

/** The documents whose version history shows (open in an editor that keeps one). */
const history = vi.hoisted(() => ({ shows: new Set<string>(), requested: [] as string[], mountedLater: new Set<string>() }))
vi.mock('@/features/history/public', () => ({
  canShowDocumentHistory: (path: string) => history.shows.has(path),
  requestDocumentHistory: (path: string) => void history.requested.push(path),
}))
// A document in `mountedLater` gets its history once its editor opens; any other never opens in time.
vi.mock('@/features/kits/public', () => ({
  whenKitDocumentMounted: async (path: string) => {
    if (!history.mountedLater.has(path)) return null
    history.shows.add(path)
    return { path }
  },
}))
vi.mock('@/features/onboarding/public', () => ({ fetchOnboardingManifest: async () => null, onboardingPackFolder: () => '' }))
// Each format is opened by the kit of the same name.
vi.mock('@/services/workspaceFormats', () => ({ kitForWorkspaceFormat: (format: string) => ({ name: format }) }))
const state = vi.hoisted(() => ({ openedKinds: [] as string[] }))
/** What the workspace did, in order. */
const calls = vi.hoisted(() => [] as string[])
vi.mock('@/services/desktopState', () => ({
  desktopStateSnapshot: () => ({ onboarding: { checklist: {}, openedKinds: state.openedKinds } }),
  recordOpenedKind: async (kind: string) => void calls.push(`kind ${kind}`),
}))
const notices = vi.hoisted(() => [] as string[])
vi.mock('@/lib/notify', () => ({ notify: { info: (title: string) => void notices.push(title) } }))

import { goToChecklistItem } from '@/features/checklist/public'
import { useChecklistDestinations } from './useChecklistDestinations'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const file = (path: string, format: string) => ({ path, name: path.split('/').pop(), type: 'file', format })
const NOTE = 'Notes/Plan.ink'
const TABLE = 'Data/Budget.grid'

let root: Root | null = null

async function mount({ nodes = [file(NOTE, 'ink'), file(TABLE, 'grid')], activePath = '' } = {}) {
  function Probe() {
    useChecklistDestinations({
      nodes: nodes as never,
      activePath,
      openDocument: async (path) => void calls.push(`open ${path}`),
      openAgent: (path) => void calls.push(`agent ${path}`),
      openNewMenu: () => void calls.push('new menu'),
    })
    return null
  }
  await act(async () => {
    root = createRoot(document.createElement('div'))
    root.render(createElement(Probe))
  })
}

async function pick(item: Parameters<typeof goToChecklistItem>[0]) {
  let taken = false
  await act(async () => {
    taken = goToChecklistItem(item)
    for (let round = 0; round < 5; round += 1) await new Promise((resolve) => setTimeout(resolve, 0))
  })
  return taken
}

beforeEach(() => {
  calls.length = 0
  notices.length = 0
  history.shows.clear()
  history.mountedLater.clear()
  history.requested.length = 0
  state.openedKinds = []
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
})

describe("where the workspace takes the person for a Getting Started item", () => {
  it('takes every item but the command palette, which is the window\'s', async () => {
    await mount()
    expect(await pick('commandPalette')).toBe(false)
    expect(calls).toEqual([])
    expect(await pick('openFile')).toBe(true)
    expect(calls).toEqual([`open ${NOTE}`])
  })

  it('shows the history of a document whose history shows now, rather than one that has none', async () => {
    history.shows.add(TABLE)
    await mount()
    await pick('history')
    expect(calls).toEqual([`open ${TABLE}`])
    expect(history.requested).toEqual([TABLE])
    expect(notices).toEqual([])
  })

  it('shows the history once the editor of the document it opened is open', async () => {
    history.mountedLater.add(NOTE)
    await mount()
    await pick('history')
    expect(calls).toEqual([`open ${NOTE}`])
    expect(history.requested).toEqual([NOTE])
  })

  it('says so when the document it opened has no history (its kit keeps none, or it did not open in time)', async () => {
    await mount()
    await pick('history')
    expect(calls).toEqual([`open ${NOTE}`])
    expect(history.requested).toEqual([])
    expect(notices).toEqual(['This document has no version history'])
  })

  it('counts the kind of the document in front before it opens one of another kind', async () => {
    await mount({ activePath: NOTE })
    await pick('secondKind')
    expect(calls).toEqual(['kind ink', `open ${TABLE}`])
  })

  it('opens AI Chat with the document, and the New menu in a workspace with no document', async () => {
    await mount()
    await pick('agentChange')
    expect(calls).toEqual([`open ${NOTE}`, `agent ${NOTE}`])
    await act(async () => root?.unmount())
    calls.length = 0
    await mount({ nodes: [] })
    await pick('editAndSave')
    expect(calls).toEqual(['new menu'])
  })
})
