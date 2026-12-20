import { describe, expect, it, vi } from 'vitest'
import { openKitLink, resolveKitLink, type KitLinkOpener } from './kitLinks'

const FILES = ['notes/Plan.md', 'notes/plan.ktable', 'Plan.md', 'archive/Plan.md', 'Guides/Guide one.md', '.kition/Plan.md', 'pictures/a.png']

describe('resolveKitLink', () => {
  it('resolves a path from the document’s folder, or from the root with a leading slash', () => {
    expect(resolveKitLink({ path: 'Plan.md' }, 'notes/Today.md', FILES)).toEqual({ path: 'notes/Plan.md', exists: true })
    expect(resolveKitLink({ path: '../Guides/Guide one.md' }, 'notes/Today.md', FILES)).toEqual({ path: 'Guides/Guide one.md', exists: true })
    expect(resolveKitLink({ path: '/pictures/a.png' }, 'notes/Today.md', FILES)).toEqual({ path: 'pictures/a.png', exists: true })
    expect(resolveKitLink({ path: 'New.md' }, 'notes/Today.md', FILES)).toEqual({ path: 'notes/New.md', exists: false })
  })

  it('refuses a path above the workspace, in a hidden folder, or an id the index does not give', () => {
    expect(resolveKitLink({ path: '../../outside.md' }, 'notes/Today.md', FILES)).toBeNull()
    expect(resolveKitLink({ path: '/.kition/Plan.md' }, 'notes/Today.md', FILES)).toBeNull()
    expect(resolveKitLink({ fileId: 'd1' }, 'notes/Today.md', FILES)).toBeNull()
    expect(resolveKitLink({ fileId: 'd1' }, 'notes/Today.md', FILES, { 'archive/Plan.md': 'd2' })).toBeNull()
    expect(resolveKitLink({ name: '../Plan' }, 'notes/Today.md', FILES)).toBeNull()
  })

  it('finds a name in the document’s own folder first, then the shortest path, then code-point order (LR4)', () => {
    expect(resolveKitLink({ name: 'Plan' }, 'notes/Today.md', FILES)).toEqual({ path: 'notes/Plan.md', exists: true })
    expect(resolveKitLink({ name: 'Plan' }, 'notes/Today.ktable', FILES)).toEqual({ path: 'notes/Plan.md', exists: true })
    expect(resolveKitLink({ name: 'plan' }, 'Today.md', FILES)).toEqual({ path: 'Plan.md', exists: true })
    expect(resolveKitLink({ name: 'Plan' }, 'other/Today.ktable', FILES)).toEqual({ path: 'Plan.md', exists: true })
    expect(resolveKitLink({ name: 'Plan' }, 'other/Today.md', ['notes/deep/Plan.md', 'zz/Plan.md', 'archive/Plan.md'])).toEqual({ path: 'archive/Plan.md', exists: true })
    expect(resolveKitLink({ name: 'Plan' }, 'other/Today.md', ['b/Plan.md', 'B/Plan.md', 'a/b/Plan.md'])).toEqual({ path: 'B/Plan.md', exists: true })
    expect(resolveKitLink({ name: 'Plan' }, 'other/Today.md', ['\u00e9/Plan.md', '\u{1F600}/Plan.md', '\uff5e/Plan.md'])).toEqual({ path: '\u00e9/Plan.md', exists: true })
    expect(resolveKitLink({ name: 'Plan' }, 'other/Today.md', ['\u{1F600}/Plan.md', '\uff5e/Plan.md'])).toEqual({ path: '\uff5e/Plan.md', exists: true })
  })

  it('matches a name with an extension only on that extension, never in a hidden folder', () => {
    expect(resolveKitLink({ name: 'plan.KTABLE' }, 'Today.md', FILES)).toEqual({ path: 'notes/plan.ktable', exists: true })
    expect(resolveKitLink({ name: 'a.png' }, 'notes/Today.md', FILES)).toEqual({ path: 'pictures/a.png', exists: true })
    expect(resolveKitLink({ name: 'a.jpg' }, 'notes/Today.md', FILES)?.exists).toBe(false)
    expect(resolveKitLink({ name: 'Ideas' }, 'notes/Today.md', FILES)).toEqual({ path: 'notes/Ideas.md', exists: false })
    expect(resolveKitLink({ name: 'Plan' }, 'notes/Today.md', ['.kition/Plan.md'])).toEqual({ path: 'notes/Plan.md', exists: false })
  })

  it('names a missing target as the link does when it gives an extension, else with the document’s (OP4)', () => {
    expect(resolveKitLink({ name: 'logo.png' }, 'notes/Today.md', FILES)).toEqual({ path: 'notes/logo.png', exists: false })
    expect(resolveKitLink({ name: 'Budget.ktable' }, 'notes/Today.md', FILES)).toEqual({ path: 'notes/Budget.ktable', exists: false })
    expect(resolveKitLink({ name: 'v1.2' }, 'notes/Today.md', FILES)).toEqual({ path: 'notes/v1.2.md', exists: false })
    expect(resolveKitLink({ name: 'Mr. Smith' }, 'notes/Today.md', FILES)).toEqual({ path: 'notes/Mr. Smith.md', exists: false })
    expect(resolveKitLink({ name: 'Ideas' }, 'Today.md', FILES)).toEqual({ path: 'Ideas.md', exists: false })
  })
})

describe('resolveKitLink with a fileId (LR4: the path decides)', () => {
  const INDEX = { 'archive/Plan.md': 'f-moved', 'notes/Plan.md': 'f-plan', '.kition/Plan.md': 'f-hidden', 'gone.md': 'f-gone' }

  it('lets an existing path win over the fileId', () => {
    expect(resolveKitLink({ path: 'Plan.md', fileId: 'f-moved' }, 'notes/Today.md', FILES, INDEX)).toEqual({ path: 'notes/Plan.md', exists: true })
    expect(resolveKitLink({ name: 'Plan', fileId: 'f-moved' }, 'notes/Today.md', FILES, INDEX)).toEqual({ path: 'notes/Plan.md', exists: true })
  })

  it('follows a target renamed or moved within Kition by its index id when the path names no file', () => {
    expect(resolveKitLink({ path: 'Old plan.md', fileId: 'f-moved' }, 'notes/Today.md', FILES, INDEX)).toEqual({ path: 'archive/Plan.md', exists: true })
    expect(resolveKitLink({ name: 'Old plan', fileId: 'f-moved' }, 'notes/Today.md', FILES, INDEX)).toEqual({ path: 'archive/Plan.md', exists: true })
    expect(resolveKitLink({ fileId: 'f-moved' }, 'notes/Today.md', FILES, INDEX)).toEqual({ path: 'archive/Plan.md', exists: true })
  })

  it('ignores an id the index does not give, one of a hidden or missing file, and keeps the path’s answer', () => {
    expect(resolveKitLink({ path: 'Old plan.md', fileId: 'f-other-host' }, 'notes/Today.md', FILES, INDEX)).toEqual({ path: 'notes/Old plan.md', exists: false })
    expect(resolveKitLink({ path: 'Old plan.md', fileId: 'f-hidden' }, 'notes/Today.md', FILES, INDEX)).toEqual({ path: 'notes/Old plan.md', exists: false })
    expect(resolveKitLink({ path: 'Old plan.md', fileId: 'f-gone' }, 'notes/Today.md', FILES, INDEX)).toEqual({ path: 'notes/Old plan.md', exists: false })
  })
})

describe('openKitLink', () => {
  const opener = (overrides: Partial<KitLinkOpener> = {}): KitLinkOpener & { opened: unknown[] } => {
    const opened: unknown[] = []
    return { opened, files: async () => FILES, fileIds: vi.fn(async () => ({ 'archive/Plan.md': 'f-moved' })), create: vi.fn(async () => true), open: (path, view) => void opened.push({ path, view }), ...overrides }
  }
  const reason = (error: unknown) => (error as { data?: { reason?: string } }).data?.reason

  it('opens the linked file with its view', async () => {
    const host = opener()
    expect(await openKitLink('notes/Today.md', { link: { name: 'Plan' }, view: { heading: ['Goals'] }, placement: 'tab' }, host)).toEqual({ opened: true })
    expect(host.opened).toEqual([{ path: 'notes/Plan.md', view: { heading: ['Goals'] } }])
    expect(host.create).not.toHaveBeenCalled()
  })

  it('answers not-found for a missing file unless asked to create it, and no-kit when no kit makes it', async () => {
    const host = opener()
    expect(reason(await openKitLink('notes/Today.md', { link: { name: 'Ideas' }, placement: 'tab' }, host).catch((error: unknown) => error))).toBe('not-found')
    expect(await openKitLink('notes/Today.md', { link: { name: 'Ideas' }, placement: 'beside', create: { kit: 'kit.note' } }, host)).toEqual({ opened: true })
    expect(host.create).toHaveBeenCalledWith('notes/Ideas.md', 'kit.note')
    expect(await openKitLink('notes/Today.md', { link: { name: 'logo.png' }, placement: 'tab', create: {} }, host)).toEqual({ opened: true })
    expect(host.create).toHaveBeenCalledWith('notes/logo.png', undefined)
    expect(host.opened).toEqual([{ path: 'notes/Ideas.md', view: undefined }, { path: 'notes/logo.png', view: undefined }])
    const none = opener({ create: async () => false })
    expect(reason(await openKitLink('notes/Today.md', { link: { path: 'Ideas.xyz' }, placement: 'tab', create: {} }, none).catch((error: unknown) => error))).toBe('no-kit')
    expect(reason(await openKitLink('notes/Today.md', { link: { fileId: 'd1' }, placement: 'tab' }, host).catch((error: unknown) => error))).toBe('not-found')
  })

  it('opens a renamed target by its fileId, and reads the index only for a link that has one', async () => {
    const host = opener()
    expect(await openKitLink('notes/Today.md', { link: { path: 'Old plan.md', fileId: 'f-moved' }, placement: 'tab' }, host)).toEqual({ opened: true })
    expect(host.opened).toEqual([{ path: 'archive/Plan.md', view: undefined }])
    expect(host.create).not.toHaveBeenCalled()
    const plain = opener()
    await openKitLink('notes/Today.md', { link: { name: 'Plan' }, placement: 'tab' }, plain)
    expect(plain.fileIds).not.toHaveBeenCalled()
  })
})
