import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { KitConnection } from '@kition/sdk/host'

const recorded = vi.hoisted(() => [] as string[])
vi.mock('@/services/desktopState', () => ({ recordChecklistItem: (item: string) => void recorded.push(item) }))
vi.mock('@/lib/notify', () => ({ notify: { success: () => undefined, info: () => undefined, error: () => undefined } }))
const headless = vi.hoisted(() => ({ discardHeadlessDraft: vi.fn(async () => {}) }))
vi.mock('./headlessDrafts', async (importOriginal) => ({ ...(await importOriginal<typeof import('./headlessDrafts')>()), ...headless }))

import { discardAgentDraft } from './agentDrafts'
import { KitDraftControls } from './KitDraftReview'
import { setKitDraft } from './kitDrafts'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const PATH = 'talks/Launch.pptx'
const summary = { created: [], changed: [], deleted: [], texts: [] }

function fakeConnection() {
  const draft = {
    state: vi.fn(),
    ready: vi.fn(),
    reopen: vi.fn(),
    compare: vi.fn(async () => ({ summary, before: null, after: null })),
    merge: vi.fn(async () => {
      setKitDraft(PATH, { state: 'none', revision: null })
      return { merged: true, summary }
    }),
    discard: vi.fn(async () => {
      setKitDraft(PATH, { state: 'none', revision: null })
      return { state: 'none' as const, revision: null }
    }),
  }
  return { draft } as unknown as KitConnection & { draft: typeof draft }
}

let root: Root
let host: HTMLElement
const byTestId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`)

beforeEach(() => {
  recorded.length = 0
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  setKitDraft(PATH, { state: 'none', revision: null })
})

describe("the agent's draft and Getting Started", () => {
  it("checks off the AI item when the person merges the agent's draft (keeps the change)", async () => {
    const connection = fakeConnection()
    await act(async () => root.render(createElement(KitDraftControls, { connection, kitId: 'kit.slide', path: PATH, active: true })))
    await act(async () => setKitDraft(PATH, { state: 'ready', revision: 2 }))
    await act(async () => byTestId('kit-draft-review')?.click())
    await vi.waitFor(() => expect((byTestId('kit-draft-merge') as HTMLButtonElement | null)?.disabled).toBe(false))
    await act(async () => byTestId('kit-draft-merge')?.click())
    await vi.waitFor(() => expect(recorded).toEqual(['agentChange']))
    expect(connection.draft.merge).toHaveBeenCalled()
  })

  it("checks it off when the person discards the agent's draft (undoes the change)", async () => {
    const connection = fakeConnection()
    await act(async () => root.render(createElement(KitDraftControls, { connection, kitId: 'kit.slide', path: PATH, active: true })))
    await act(async () => setKitDraft(PATH, { state: 'ready', revision: 2 }))
    await act(async () => byTestId('kit-draft-discard')?.click())
    await vi.waitFor(() => expect(recorded).toEqual(['agentChange']))
  })

  it("checks it off when AI Chat's Discard draft drops a draft kept beside the file", async () => {
    await discardAgentDraft('Notes/Plan.md')
    expect(headless.discardHeadlessDraft).toHaveBeenCalledWith('Notes/Plan.md')
    expect(recorded).toEqual(['agentChange'])
  })
})
