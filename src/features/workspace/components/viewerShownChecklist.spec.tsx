import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/services/desktop', () => ({ copyImageToClipboard: vi.fn(), openWorkspaceFile: vi.fn(), revealWorkspaceFolder: vi.fn() }))
vi.mock('@/services/workspaceFiles', () => ({ resolveWorkspaceFileURL: (path: string) => `/workspace-files/${path}` }))
vi.mock('@/lib/notify', () => ({ notify: { success: vi.fn(), error: vi.fn() } }))
// No kit edits these formats here: the read-only Viewer shows them.
vi.mock('./kits/kitEditors', () => ({ kitEditorFor: () => null }))

import { whenViewerShown } from '@/features/workspace/lib/viewerShown'
import { WorkspaceFileViewerPane } from './WorkspaceFileViewerPane'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  // A file named `Missing…` is not there.
  vi.spyOn(globalThis, 'fetch').mockImplementation(async (url) =>
    String(url).includes('Missing') ? new Response('', { status: 404 }) : new Response('hello'))
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.restoreAllMocks()
})

const show = (path: string, format: string) =>
  act(async () => root.render(createElement(WorkspaceFileViewerPane, { path, format: format as never, active: true })))

describe('the read-only Viewer and Getting Started', () => {
  it('says a text file shows once its text was read, and never one it could not read', async () => {
    const plan = whenViewerShown({ path: 'Notes/Plan.txt' }, 1000)
    await show('Notes/Plan.txt', 'text')
    await expect(plan).resolves.toBe(true)

    const missing = whenViewerShown({ path: 'Data/Missing.csv' }, 200)
    await show('Data/Missing.csv', 'csv')
    await vi.waitFor(() => expect(container.querySelector('[data-testid="file-viewer-text"]')).toBeNull())
    await expect(missing).resolves.toBe(false)
  })

  it('says a picture shows once it loaded, not when it could not be loaded, and no longer once it is closed', async () => {
    const broken = whenViewerShown({ path: 'Pictures/Missing.png' }, 200)
    await show('Pictures/Missing.png', 'image')
    await act(async () => container.querySelector('img')!.dispatchEvent(new Event('error')))
    await expect(broken).resolves.toBe(false)

    const picture = whenViewerShown({ path: 'Pictures/Logo.png' }, 1000)
    await show('Pictures/Logo.png', 'image')
    await act(async () => container.querySelector('img')!.dispatchEvent(new Event('load')))
    await expect(picture).resolves.toBe(true)
    await expect(whenViewerShown({ path: 'Pictures/Logo.png' }, 0)).resolves.toBe(true)

    await act(async () => root.render(null))
    await expect(whenViewerShown({ path: 'Pictures/Logo.png' }, 0)).resolves.toBe(false)
  })

  it('ends a wait when the one who waits no longer wants it', async () => {
    const wait = new AbortController()
    const shown = whenViewerShown({ path: 'Notes/Plan.txt' }, 10_000, wait.signal)
    wait.abort()
    await expect(shown).resolves.toBe(false)
  })
})
