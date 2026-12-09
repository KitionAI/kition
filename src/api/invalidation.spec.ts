import { QueryClient } from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const watcher = vi.hoisted(() => ({
  handler: null as null | ((change: { path: string; eventType: 'add' | 'change' | 'unlink' }) => void),
  unsubscribe: vi.fn(),
}))

vi.mock('@/services/desktop', () => ({
  subscribeWorkspaceDocumentExternalChanges: vi.fn((handler) => {
    watcher.handler = handler
    return watcher.unsubscribe
  }),
}))

import { queryKeys } from './queryKeys'
import { installKitsWithAnOutline } from '@/test/kitWithOutline'
import {
  installWorkspaceInvalidation,
  invalidateForWorkspaceChange,
  setInvalidationWorkspaceRoot,
  WORKSPACE_RELOAD_EVENT,
} from './invalidation'

installKitsWithAnOutline()

const ROOT = '/workspace/demo'

function seed(client: QueryClient) {
  const keys = {
    tree: queryKeys.workspaceTree(ROOT),
    table: queryKeys.documentByPath(ROOT, 'a/b.ktable'),
    note: queryKeys.documentByPath(ROOT, 'notes/today.md'),
    otherRootTree: queryKeys.workspaceTree('/workspace/other'),
  }
  for (const key of Object.values(keys)) client.setQueryData(key, { seeded: true })
  return keys
}

function isInvalidated(client: QueryClient, key: readonly unknown[]) {
  return client.getQueryState(key)?.isInvalidated === true
}

let client: QueryClient

beforeEach(() => {
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  setInvalidationWorkspaceRoot(ROOT)
  watcher.handler = null
  watcher.unsubscribe.mockClear()
})

afterEach(() => {
  client.clear()
})

describe('invalidateForWorkspaceChange', () => {
  it('a changed file whose kit has an outline invalidates that document only, and tells the tree to read its outline again', async () => {
    const keys = seed(client)
    const heard = vi.fn()
    window.addEventListener('kition:kit-file:changed', heard)

    await invalidateForWorkspaceChange(client, { path: 'a/b.ktable', eventType: 'change' })
    window.removeEventListener('kition:kit-file:changed', heard)

    expect(heard).toHaveBeenCalledOnce()
    expect(isInvalidated(client, keys.table)).toBe(true)
    expect(isInvalidated(client, keys.note)).toBe(false)
    expect(isInvalidated(client, keys.tree)).toBe(false)
    expect(isInvalidated(client, keys.otherRootTree)).toBe(false)
  })

  it('an added or removed file also invalidates the tree listing', async () => {
    const keys = seed(client)

    await invalidateForWorkspaceChange(client, { path: 'notes/today.md', eventType: 'unlink' })

    expect(isInvalidated(client, keys.note)).toBe(true)
    expect(isInvalidated(client, keys.tree)).toBe(true)
    expect(isInvalidated(client, keys.table)).toBe(false)
  })
})

describe('installWorkspaceInvalidation', () => {
  it('wires the watcher and the reload event, and disposes them', async () => {
    const keys = seed(client)
    const dispose = installWorkspaceInvalidation(client)
    expect(watcher.handler).not.toBeNull()

    watcher.handler?.({ path: 'a/b.ktable', eventType: 'add' })
    await Promise.resolve()
    expect(isInvalidated(client, keys.table)).toBe(true)

    client.setQueryData(keys.otherRootTree, { seeded: true })
    window.dispatchEvent(new CustomEvent(WORKSPACE_RELOAD_EVENT))
    await Promise.resolve()
    expect(isInvalidated(client, keys.tree)).toBe(true)
    expect(isInvalidated(client, keys.otherRootTree)).toBe(false)

    dispose()
    expect(watcher.unsubscribe).toHaveBeenCalledTimes(1)
    client.setQueryData(keys.tree, { seeded: true })
    window.dispatchEvent(new CustomEvent(WORKSPACE_RELOAD_EVENT))
    await Promise.resolve()
    expect(isInvalidated(client, keys.tree)).toBe(false)
  })
})
