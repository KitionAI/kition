import { act, createElement, Fragment } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { listKitDrafts, type KitsDraftComparison, type KitsDraftVersions, type KitsHeadlessDraft } from '@/api/kits'
import { HeadlessDraftBadge, HeadlessDraftReviewHost } from './HeadlessDraftReview'
import { openHeadlessDraftReview, refreshHeadlessDrafts, resetHeadlessDraftsForTest } from './headlessDrafts'

const PATH = 'reports/Budget.xlsx'

const api = vi.hoisted(() => ({
  drafts: [] as KitsHeadlessDraft[],
  comparison: null as KitsDraftComparison | null,
  stale: false,
  // The versions stored now, once a test sets them: an overwrite naming others is refused, as the runtime does.
  stored: null as KitsDraftVersions | null,
  reviewed: [] as Array<KitsDraftVersions | undefined>,
  merged: [] as Array<{ path: string; overwrite: boolean }>,
  discarded: [] as string[],
  // The answer of a discard waits for this.
  answers: null as Promise<void> | null,
  // What the merge could not keep with the file: the draft stays then.
  kept: null as string[] | null,
  // Why there is no comparison, as the runtime says it.
  refused: null as { reason: string; message: string } | null,
}))
vi.mock('@/api/kits', () => ({
  listKitDrafts: vi.fn(async () => api.drafts),
  compareKitDraft: async () => {
    if (api.refused) throw Object.assign(new Error(api.refused.message), { response: { status: 409, data: { data: { reason: api.refused.reason } } } })
    return api.stored ? { ...api.comparison, versions: api.stored } : api.comparison
  },
  mergeKitDraft: async (path: string, overwrite: boolean, versions?: KitsDraftVersions) => {
    if (overwrite) api.reviewed.push(versions)
    if ((api.stale && !overwrite) || (api.stored && JSON.stringify(versions) !== JSON.stringify(api.stored))) throw Object.assign(new Error('stale'), { response: { status: 409, data: { data: { reason: 'stale' } } } })
    api.merged.push({ path, overwrite })
    if (api.kept) return { path, merged: true, sha256: '0'.repeat(64), warnings: api.kept, draftKept: true }
    api.drafts = []
    return { path, merged: true, sha256: '0'.repeat(64) }
  },
  discardKitDraft: async (path: string) => {
    api.discarded.push(path)
    api.drafts = []
    await api.answers
    return { path, discarded: true }
  },
  kitDraftRefusal: (error: unknown) => (error as { response?: { data?: { data?: { reason?: string } } } }).response?.data?.data?.reason ?? null,
}))

const open = vi.hoisted(() => ({ document: null as null | { dirty: boolean; fileChanged: (version: string) => void } }))
vi.mock('./kitConnections', () => ({
  mountedKitDocument: () =>
    open.document ? { path: PATH, kitId: 'kit.sheet', connection: { state: async () => ({ dirty: open.document!.dirty, revision: 1, title: '' }), fileChanged: open.document.fileChanged } } : null,
}))
vi.mock('./kitionHost', () => ({ KITION_KIT_HOST: { stamp: async () => 'stamp-2' } }))

const notices = vi.hoisted(() => [] as Array<[string, string, string | undefined]>)
vi.mock('@/lib/notify', () => ({
  notify: {
    success: (title: string, options?: { description?: string }) => notices.push(['success', title, options?.description]),
    info: (title: string) => notices.push(['info', title, undefined]),
    warning: (title: string, options?: { description?: string }) => notices.push(['warning', title, options?.description]),
    error: (title: string, options?: { description?: string }) => notices.push(['error', title, options?.description]),
  },
}))

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

function draft(overrides: Partial<KitsHeadlessDraft> = {}): KitsHeadlessDraft {
  return { version: 'd'.repeat(64), path: PATH, kit: 'kit.sheet', mode: 'kdmState', state: 'ready', baseSha256: 'a'.repeat(64), created: 1, updated: 1, stale: false, changed: [], versions: { file: 'a'.repeat(64), data: 'none' }, ...overrides }
}

const comparison: KitsDraftComparison = {
  path: PATH,
  kit: 'kit.sheet',
  mode: 'kdmState',
  state: 'ready',
  version: 'd'.repeat(64),
  stale: false,
  changed: [],
  versions: { file: 'a'.repeat(64), data: 'none' },
  diff: { created: [{ id: 'c1', type: 'Cell', fields: ['value'] }], changed: [], deleted: [], texts: [{ id: 'c1', field: 'value', before: '', after: 'Q3' }] },
  summary: { base: '1 sheet', draft: '1 sheet, 1 cell more' },
  previews: { base: 'QkFTRQ==' },
}

let root: Root
let host: HTMLElement
const byTestId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`)

async function showWorkspace(workspace: string) {
  await act(async () => root.render(
    createElement(Fragment, null, createElement(HeadlessDraftBadge, { path: PATH }), createElement(HeadlessDraftReviewHost, { workspace })),
  ))
}

async function render() {
  await showWorkspace('reports')
  await act(async () => refreshHeadlessDrafts())
}

describe('headless drafts in the workspace', () => {
  beforeEach(() => {
    Object.assign(api, { drafts: [draft()], comparison, stale: false, stored: null, reviewed: [], merged: [], discarded: [], answers: null, kept: null, refused: null })
    open.document = null
    notices.length = 0
    host = document.createElement('div')
    document.body.append(host)
    root = createRoot(host)
  })
  afterEach(() => {
    act(() => root.unmount())
    host.remove()
    resetHeadlessDraftsForTest()
  })

  it('marks a file with a draft and opens its review: both sides and what the merge adds', async () => {
    await render()
    const badge = byTestId('headless-draft-badge')
    expect(badge?.dataset.state).toBe('ready')
    await act(async () => badge?.click())
    await vi.waitFor(() => expect(byTestId('headless-draft-summary')).not.toBeNull())
    expect(byTestId('headless-draft-summary')?.textContent).toContain('1 object added')
    expect(byTestId('headless-draft-before')?.querySelector('img')).not.toBeNull()
    expect(byTestId('headless-draft-after')?.textContent).toContain('1 cell more')
    expect(document.body.textContent).toContain('Q3')
    expect(byTestId('headless-draft-stale')).toBeNull()
  })

  it('keeps the comparison through a failed refresh until a successful list confirms removal', async () => {
    await render()
    await act(async () => byTestId('headless-draft-badge')?.click())
    const review = byTestId('headless-draft-review')
    expect(review?.textContent).toContain('Q3')
    vi.mocked(listKitDrafts).mockRejectedValueOnce(new Error('unavailable'))
    await act(async () => refreshHeadlessDrafts())
    expect(byTestId('headless-draft-review')).toBe(review)
    expect(byTestId('headless-draft-badge')).not.toBeNull()
    await act(async () => refreshHeadlessDrafts())
    expect(byTestId('headless-draft-review')).toBe(review)
    api.drafts = []
    await act(async () => refreshHeadlessDrafts())
    expect(byTestId('headless-draft-review')).toBeNull()
    expect(byTestId('headless-draft-badge')).toBeNull()
    expect(api.merged).toEqual([])
    expect(api.discarded).toEqual([])
  })

  it('ignores an older empty list that arrives after the draft was shown again', async () => {
    await render()
    await act(async () => byTestId('headless-draft-badge')?.click())
    const pending = Promise.withResolvers<KitsHeadlessDraft[]>()
    vi.mocked(listKitDrafts).mockReturnValueOnce(pending.promise)
    const older = refreshHeadlessDrafts()
    await act(async () => refreshHeadlessDrafts())
    await act(async () => {
      pending.resolve([])
      await older
    })
    expect(byTestId('headless-draft-review')?.textContent).toContain('Q3')
    expect(byTestId('headless-draft-badge')).not.toBeNull()
  })

  it('does not bring back a removed draft when an earlier list arrives late', async () => {
    await render()
    const pending = Promise.withResolvers<KitsHeadlessDraft[]>()
    vi.mocked(listKitDrafts).mockReturnValueOnce(pending.promise)
    const older = refreshHeadlessDrafts()
    api.drafts = []
    await act(async () => refreshHeadlessDrafts())
    await act(async () => {
      pending.resolve([draft()])
      await older
    })
    expect(byTestId('headless-draft-badge')).toBeNull()
  })

  it('does not keep the previous workspace review when the new list fails', async () => {
    await render()
    await act(async () => byTestId('headless-draft-badge')?.click())
    expect(byTestId('headless-draft-review')).not.toBeNull()
    vi.mocked(listKitDrafts).mockRejectedValueOnce(new Error('unavailable'))
    await showWorkspace('other')
    expect(byTestId('headless-draft-review')).toBeNull()
    expect(byTestId('headless-draft-badge')).toBeNull()
  })

  it.each(['discard', 'merge'])('takes a draft away after the %s even when no list answers any more', async (decision) => {
    await render()
    await act(async () => byTestId('headless-draft-badge')?.click())
    const button = () => byTestId(`headless-draft-${decision}`) as HTMLButtonElement | null
    await vi.waitFor(() => expect(button()?.disabled).toBe(false))
    const [before, after] = [Promise.withResolvers<KitsHeadlessDraft[]>(), Promise.withResolvers<KitsHeadlessDraft[]>()]
    vi.mocked(listKitDrafts).mockReturnValueOnce(before.promise).mockReturnValueOnce(after.promise)
    const older = refreshHeadlessDrafts()
    await act(async () => button()?.click())
    await vi.waitFor(() => expect(byTestId('headless-draft-badge')).toBeNull())
    expect(byTestId('headless-draft-review')).toBeNull()
    // The list asked for before the decision still has the draft, and comes before the one asked for after it.
    await act(async () => {
      before.resolve([draft()])
      await older
    })
    expect(byTestId('headless-draft-badge')).toBeNull()
    await act(async () => after.reject(new Error('unavailable')))
    await vi.waitFor(() => expect(notices).toHaveLength(1))
    expect(notices[0][0]).not.toBe('error')
    expect(byTestId('headless-draft-badge')).toBeNull()
  })

  it('leaves the review of another draft open that the person opened before the next list came', async () => {
    const other = draft({ path: 'reports/Plan.xlsx' })
    api.drafts = [draft(), other]
    await render()
    await act(async () => byTestId('headless-draft-badge')?.click())
    await vi.waitFor(() => expect((byTestId('headless-draft-discard') as HTMLButtonElement | null)?.disabled).toBe(false))
    const after = Promise.withResolvers<KitsHeadlessDraft[]>()
    vi.mocked(listKitDrafts).mockReturnValueOnce(after.promise)
    await act(async () => byTestId('headless-draft-discard')?.click())
    await vi.waitFor(() => expect(byTestId('headless-draft-review')).toBeNull())
    await act(async () => openHeadlessDraftReview(other.path))
    await act(async () => after.resolve([other]))
    await vi.waitFor(() => expect(notices).toHaveLength(1))
    expect(document.body.textContent).toContain('Plan.xlsx')
    expect(byTestId('headless-draft-review')).not.toBeNull()
  })

  it('keeps a draft the agent made again while the discard of the one before it was answered', async () => {
    await render()
    await act(async () => byTestId('headless-draft-badge')?.click())
    await vi.waitFor(() => expect((byTestId('headless-draft-discard') as HTMLButtonElement | null)?.disabled).toBe(false))
    const answered = Promise.withResolvers<void>()
    api.answers = answered.promise
    await act(async () => byTestId('headless-draft-discard')?.click())
    await vi.waitFor(() => expect(api.discarded).toEqual([PATH]))
    api.drafts = [draft({ created: 2, updated: 2, version: 'e'.repeat(64) })]
    await act(async () => refreshHeadlessDrafts())
    vi.mocked(listKitDrafts).mockRejectedValueOnce(new Error('unavailable'))
    await act(async () => answered.resolve())
    await vi.waitFor(() => expect(notices).toHaveLength(1))
    expect(byTestId('headless-draft-badge')).not.toBeNull()
    expect(byTestId('headless-draft-review')).not.toBeNull()
  })

  it('keeps a draft the merge left when the next list fails', async () => {
    api.kept = ['Its comments could not be stored.']
    await render()
    await act(async () => byTestId('headless-draft-badge')?.click())
    await vi.waitFor(() => expect((byTestId('headless-draft-merge') as HTMLButtonElement | null)?.disabled).toBe(false))
    vi.mocked(listKitDrafts).mockRejectedValueOnce(new Error('unavailable'))
    await act(async () => byTestId('headless-draft-merge')?.click())
    await vi.waitFor(() => expect(notices[0]?.[0]).toBe('warning'))
    expect(byTestId('headless-draft-badge')).not.toBeNull()
  })

  it('does not keep a draft from before the list was watched again when the new list fails', async () => {
    const show = (watched: boolean) => act(async () => root.render(
      createElement(Fragment, null, createElement(HeadlessDraftBadge, { path: PATH }), watched ? createElement(HeadlessDraftReviewHost, { workspace: 'reports' }) : null),
    ))
    await show(true)
    await vi.waitFor(() => expect(byTestId('headless-draft-badge')).not.toBeNull())
    // The sidebar is closed: nothing follows the list, and another workspace may be open meanwhile.
    await show(false)
    expect(byTestId('headless-draft-badge')).not.toBeNull()
    vi.mocked(listKitDrafts).mockRejectedValueOnce(new Error('unavailable'))
    await show(true)
    await vi.waitFor(() => expect(byTestId('headless-draft-badge')).toBeNull())
    await act(async () => refreshHeadlessDrafts())
    expect(byTestId('headless-draft-badge')).not.toBeNull()
  })

  it('merges as the person decides, and a clean open editor reloads the file', async () => {
    const fileChanged = vi.fn()
    open.document = { dirty: false, fileChanged }
    await render()
    await act(async () => byTestId('headless-draft-badge')?.click())
    await vi.waitFor(() => expect((byTestId('headless-draft-merge') as HTMLButtonElement | null)?.disabled).toBe(false))
    await act(async () => byTestId('headless-draft-merge')?.click())
    await vi.waitFor(() => expect(api.merged).toEqual([{ path: PATH, overwrite: false }]))
    expect(fileChanged).toHaveBeenCalledWith('stamp-2')
    await vi.waitFor(() => expect(byTestId('headless-draft-review')).toBeNull())
    expect(byTestId('headless-draft-badge')).toBeNull()
    expect(notices[0]?.[0]).toBe('success')
  })

  it('asks before a merge would replace edits made to the file since the draft forked', async () => {
    api.stale = true
    await render()
    await act(async () => byTestId('headless-draft-badge')?.click())
    await vi.waitFor(() => expect((byTestId('headless-draft-merge') as HTMLButtonElement | null)?.disabled).toBe(false))
    await act(async () => byTestId('headless-draft-merge')?.click())
    await vi.waitFor(() => expect(byTestId('headless-draft-overwrite')).not.toBeNull())
    expect(byTestId('headless-draft-stale')).not.toBeNull()
    expect(api.merged).toEqual([])
    await act(async () => byTestId('headless-draft-overwrite')?.click())
    await vi.waitFor(() => expect(api.merged).toEqual([{ path: PATH, overwrite: true }]))
  })

  it('overwrites only the versions the person reviewed, and shows newer ones before asking again', async () => {
    const versions = (n: number): KitsDraftVersions => ({ file: String(n).repeat(64), data: String(n) })
    const overwrite = () => byTestId('headless-draft-overwrite') as HTMLButtonElement | null
    api.stale = true
    api.stored = versions(1)
    await render()
    await act(async () => byTestId('headless-draft-badge')?.click())
    await vi.waitFor(() => expect((byTestId('headless-draft-merge') as HTMLButtonElement | null)?.disabled).toBe(false))
    // The file's comments change after the comparison was made: the refused merge compares again.
    api.stored = versions(2)
    await act(async () => byTestId('headless-draft-merge')?.click())
    await vi.waitFor(() => expect(overwrite()?.disabled).toBe(false))
    // They change again before the person answers: nothing newer than what was shown is replaced.
    api.stored = versions(3)
    await act(async () => overwrite()?.click())
    await vi.waitFor(() => expect(api.reviewed).toEqual([versions(2)]))
    expect(api.merged).toEqual([])
    await vi.waitFor(() => expect(overwrite()?.disabled).toBe(false))
    await act(async () => overwrite()?.click())
    await vi.waitFor(() => expect(api.merged).toEqual([{ path: PATH, overwrite: true }]))
    expect(api.reviewed).toEqual([versions(2), versions(3)])
  })

  it('never replaces unsaved edits in an open editor', async () => {
    open.document = { dirty: true, fileChanged: vi.fn() }
    await render()
    await act(async () => byTestId('headless-draft-badge')?.click())
    await vi.waitFor(() => expect((byTestId('headless-draft-merge') as HTMLButtonElement | null)?.disabled).toBe(false))
    await act(async () => byTestId('headless-draft-merge')?.click())
    await vi.waitFor(() => expect(notices.some(([level]) => level === 'error')).toBe(true))
    expect(notices.find(([level]) => level === 'error')?.[2]).toContain('unsaved edits')
    expect(api.merged).toEqual([])
    expect(byTestId('headless-draft-review')).not.toBeNull()
  })

  it('discards the draft and leaves the file', async () => {
    await render()
    await act(async () => byTestId('headless-draft-badge')?.click())
    await act(async () => byTestId('headless-draft-discard')?.click())
    await vi.waitFor(() => expect(api.discarded).toEqual([PATH]))
    expect(api.merged).toEqual([])
    await vi.waitFor(() => expect(byTestId('headless-draft-badge')).toBeNull())
  })

  it('says what a merge could not keep with the file, and leaves the draft', async () => {
    api.kept = ['Its comments could not be stored.']
    await render()
    await act(async () => byTestId('headless-draft-badge')?.click())
    await vi.waitFor(() => expect((byTestId('headless-draft-merge') as HTMLButtonElement | null)?.disabled).toBe(false))
    await act(async () => byTestId('headless-draft-merge')?.click())
    await vi.waitFor(() => expect(notices).toEqual([['warning', 'The file is merged, but not all of the draft could be kept with it', 'Its comments could not be stored.']]))
    expect(byTestId('headless-draft-badge')).not.toBeNull()
  })

  it('names what a comparison needs, and compares again when the person has it', async () => {
    api.refused = { reason: 'not_installed', message: 'the headless executable of Sheet is not installed' }
    await render()
    await act(async () => byTestId('headless-draft-badge')?.click())
    await vi.waitFor(() => expect(byTestId('headless-draft-review')?.textContent).toContain('Download it in Settings, Kits'))
    expect(document.body.textContent).not.toContain('headless executable')
    expect((byTestId('headless-draft-merge') as HTMLButtonElement).disabled).toBe(true)
    api.refused = null
    await act(async () => byTestId('headless-draft-compare-again')?.click())
    await vi.waitFor(() => expect((byTestId('headless-draft-merge') as HTMLButtonElement | null)?.disabled).toBe(false))
    expect(byTestId('headless-draft-summary')).not.toBeNull()
  })

  it('says when the kit compares by summary and preview only', async () => {
    api.comparison = { ...comparison, mode: 'file', diff: null, diffUnavailable: 'a copy of the file has no KDM state history to compare' }
    await render()
    await act(async () => byTestId('headless-draft-badge')?.click())
    await vi.waitFor(() => expect(byTestId('headless-draft-no-diff')).not.toBeNull())
  })
})
