import { act, createElement, Fragment } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { KitsDraftComparison } from '@/api/kits'
import { discardAgentDraft } from './agentDrafts'
import { HeadlessDraftBadge, HeadlessDraftReviewHost } from './HeadlessDraftReview'
import { closeHeadlessDraftReview, refreshHeadlessDrafts, resetHeadlessDraftsForTest } from './headlessDrafts'

const PATH = 'reports/Budget.xlsx'
const versions = { file: 'a'.repeat(64), data: 'none' }

/** The runtime: one draft at `version`, which a merge or a discard has to name. */
const runtime = vi.hoisted(() => ({ version: 'one', there: true, done: [] as string[] }))
vi.mock('@/api/kits', () => {
  const decide = (what: string) => (version?: string) => {
    if (version !== runtime.version) throw Object.assign(new Error('stale'), { reason: 'stale' })
    runtime.done.push(`${what} ${version}`)
    runtime.there = false
    return {}
  }
  return {
    // The list says nothing of the change: it is read every few seconds only.
    listKitDrafts: async () => (runtime.there ? [{ version: 'one', path: PATH, kit: 'kit.sheet', mode: 'kdmState', state: 'ready', baseSha256: versions.file, created: 1, updated: 1, stale: false, changed: [], versions }] : []),
    compareKitDraft: async (): Promise<KitsDraftComparison> => ({ path: PATH, kit: 'kit.sheet', mode: 'kdmState', state: 'ready', version: runtime.version, stale: false, changed: [], versions, diff: { created: [], changed: [], deleted: [], texts: [{ id: 'c1', field: 'value', before: '', after: { excerpt: '…the part that changed…', length: 4_000 } }] }, summary: { base: 'the file', draft: `the draft ${runtime.version}` } }),
    mergeKitDraft: async (_path: string, _overwrite: boolean, _versions: unknown, version?: string) => decide('merged')(version),
    discardKitDraft: async (_path: string, version?: string) => decide('discarded')(version),
    kitDraftRefusal: (error: { reason?: string }) => error.reason ?? null,
  }
})
vi.mock('./kitConnections', () => ({ mountedKitDocument: () => null }))
vi.mock('@/lib/notify', () => ({ notify: { success: vi.fn(), info: vi.fn(), error: vi.fn() } }))

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let host: HTMLElement
const byTestId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`)

beforeEach(async () => {
  Object.assign(runtime, { version: 'one', there: true, done: [] })
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () => root.render(createElement(Fragment, null, createElement(HeadlessDraftBadge, { path: PATH }), createElement(HeadlessDraftReviewHost))))
  await act(async () => refreshHeadlessDrafts())
  await act(async () => byTestId('headless-draft-badge')?.click())
  await vi.waitFor(() => expect(byTestId('headless-draft-review')?.textContent).toContain('the draft one'))
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  resetHeadlessDraftsForTest()
})

describe('a draft the agent changes while the person reviews it', () => {
  it.each(['merge', 'discard'])('is shown again before the person decides (%s)', async (decision) => {
    runtime.version = 'two'
    await act(async () => byTestId(`headless-draft-${decision}`)?.click())
    await vi.waitFor(() => expect(byTestId('headless-draft-review')?.textContent).toContain('the draft two'))
    expect(runtime.done).toEqual([])
    // It is not the file that changed: nothing asks to replace edits.
    expect(byTestId('headless-draft-overwrite')).toBeNull()
    await act(async () => byTestId(`headless-draft-${decision}`)?.click())
    await vi.waitFor(() => expect(runtime.done).toEqual([decision === 'merge' ? 'merged two' : 'discarded two']))
  })
})

describe("the chat's Discard", () => {
  beforeEach(() => act(async () => closeHeadlessDraftReview(PATH)))

  it('drops the draft that was listed', async () => {
    await act(async () => { expect(await discardAgentDraft(PATH)).toBe('discarded') })
    expect(runtime.done).toEqual(['discarded one'])
    expect(byTestId('headless-draft-badge')).toBeNull()
  })

  it('leaves one the agent changed or made again since, and shows it', async () => {
    runtime.version = 'two'
    await act(async () => { expect(await discardAgentDraft(PATH)).toBe('stale') })
    expect(runtime.done).toEqual([])
    await vi.waitFor(() => expect(byTestId('headless-draft-review')?.textContent).toContain('the draft two'))
  })
})

describe('a long text the draft changed', () => {
  it('shows the part of it around the change', () => {
    expect(byTestId('headless-draft-review')?.querySelector('ins')?.textContent).toBe('…the part that changed…')
  })
})
