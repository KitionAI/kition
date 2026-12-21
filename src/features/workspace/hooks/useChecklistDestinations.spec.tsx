import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

/** The documents whose version history shows (open in an editor that keeps one). */
const history = vi.hoisted(() => ({ shows: new Set<string>(), requested: [] as string[], mountedLater: new Set<string>(), mounted: new Set<string>() }))
vi.mock('@/features/history/public', () => ({
  canShowDocumentHistory: (path: string) => history.shows.has(path),
  requestDocumentHistory: (path: string) => void history.requested.push(path),
}))
// A document in `mountedLater` gets its history once its editor opens (after `mounting`, when one
// is set); any other never opens in time.
const mounting = vi.hoisted(() => ({ wait: null as Promise<void> | null }))
vi.mock('@/features/kits/public', () => ({
  // The documents whose editor opened them (not a tab that says it could not open).
  mountedKitDocument: (path: string) => (history.mounted.has(path) ? { path } : null),
  whenKitDocumentMounted: async (path: string) => {
    if (mounting.wait) await mounting.wait
    if (!history.mountedLater.has(path)) return null
    history.shows.add(path)
    return { path }
  },
}))
const onboarding = vi.hoisted(() => ({ manifest: null as unknown }))
vi.mock('@/features/onboarding/public', () => ({
  fetchOnboardingManifest: async () => onboarding.manifest,
  onboardingPackFolder: (manifest: { folder: string }, pack: { folder: string }) => (manifest.folder ? `${manifest.folder}/${pack.folder}` : pack.folder),
}))
// Each format is edited by the kit of the same name, but `csv`, which a kit only views.
vi.mock('@/services/workspaceFormats', () => ({
  kitForWorkspaceFormat: (format: string, options?: { views?: boolean }) => (format === 'csv' && !options?.views ? undefined : { name: format }),
}))
const state = vi.hoisted(() => ({ openedKinds: [] as string[] }))
/** What the workspace did, in order. */
const calls = vi.hoisted(() => [] as string[])
vi.mock('@/services/desktopState', () => ({
  desktopStateSnapshot: () => ({ onboarding: { checklist: {}, openedKinds: state.openedKinds } }),
  refreshDesktopState: async () => ({ onboarding: { checklist: {}, openedKinds: state.openedKinds } }),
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

const ROOT = '/work/one'

function Probe({ nodes, activePath, rootPath }: { nodes: unknown[]; activePath: string; rootPath: string }) {
  useChecklistDestinations({
    rootPath,
    nodes: nodes as never,
    activePath,
    openDocument: async (path) => void calls.push(`open ${path}`),
    openAgent: (path) => void calls.push(`agent ${path}`),
    openNewMenu: () => void calls.push('new menu'),
  })
  return null
}

type Workspace = { nodes?: unknown[]; activePath?: string; rootPath?: string }

/** Shows the workspace: in a new root, or (`again`) in the one shown, as when another workspace opens. */
async function mount({ nodes = [file(NOTE, 'ink'), file(TABLE, 'grid')], activePath = '', rootPath = ROOT }: Workspace = {}, again = false) {
  await act(async () => {
    if (!again || !root) root = createRoot(document.createElement('div'))
    root.render(createElement(Probe, { nodes, activePath, rootPath }))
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
  history.mounted.clear()
  state.openedKinds = []
  mounting.wait = null
  onboarding.manifest = null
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
    history.mounted.add(NOTE)
    await mount({ activePath: NOTE })
    await pick('secondKind')
    expect(calls).toEqual(['kind ink', `open ${TABLE}`])
  })

  it('does not count the kind of the document in front when its editor could not open it', async () => {
    await mount({ activePath: NOTE })
    await pick('secondKind')
    expect(calls).not.toContain('kind ink')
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

  it('counts the kind in front before it opens the New menu, when every document is of a kind already opened', async () => {
    state.openedKinds = ['grid']
    history.mounted.add(NOTE)
    await mount({ activePath: NOTE })
    await pick('secondKind')
    expect(calls).toEqual(['kind ink', 'new menu'])
  })

  it('never offers a document only a viewer opens for an item that edits it', async () => {
    const SHEET = 'Data/Export.csv'
    await mount({ nodes: [file(SHEET, 'csv'), file(NOTE, 'ink')] })
    await pick('editAndSave')
    expect(calls).toEqual([`open ${NOTE}`])
  })

  it('offers the samples a valid manifest names first, and the workspace\'s documents when the manifest is broken', async () => {
    const SAMPLE = 'Getting Started/Examples/Budget.grid'
    onboarding.manifest = { folder: 'Getting Started', welcome: { filename: 'Missing.md' }, packs: [{ folder: 'Examples', firstRun: true, files: [{ filename: 'Budget.grid' }] }] }
    await mount({ nodes: [file(NOTE, 'ink'), file(SAMPLE, 'grid')] })
    await pick('openFile')
    expect(calls).toEqual([`open ${SAMPLE}`])

    for (const manifest of [{}, { welcome: 'x', packs: 'y' }, { packs: [null, { firstRun: true, files: [{}] }] }]) {
      calls.length = 0
      onboarding.manifest = manifest
      await pick('openFile')
      expect(calls, JSON.stringify(manifest)).toEqual([`open ${NOTE}`])
    }
  })

  it('drops the history it was waiting for when another workspace opens meanwhile', async () => {
    let mounted = () => {}
    mounting.wait = new Promise<void>((resolve) => { mounted = resolve })
    history.mountedLater.add(NOTE)
    await mount()
    await pick('history')
    expect(calls).toEqual([`open ${NOTE}`])
    // Another workspace, with a document of the same name, opens while the editor is awaited.
    await mount({ rootPath: '/work/two' }, true)
    await act(async () => {
      mounted()
      for (let round = 0; round < 5; round += 1) await new Promise((resolve) => setTimeout(resolve, 0))
    })
    expect(history.requested).toEqual([])
    expect(notices).toEqual([])
  })
})
