// @vitest-environment jsdom
import { act, createElement, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import { forgetUntitledDocument, openExternalDocument } from '@/features/kits/public'
import { UntitledPane, WorkspaceFileViewerPane } from './WorkspaceFileViewerPane'

vi.mock('@/services/desktop', () => ({ copyImageToClipboard: vi.fn(), openWorkspaceFile: vi.fn(), revealWorkspaceFolder: vi.fn(), getDesktopBridge: () => undefined }))
vi.mock('@/services/workspaceFiles', () => ({ resolveWorkspaceFileURL: (path: string) => `/workspace-files/${path}` }))
// A kit's editor that refuses every file, as Design does an SVG in UTF-16: the pane shows what it was given for that.
vi.mock('./kits/kitEditors', () => ({ kitEditorFor: () => ({ kit: 'design' }) }))
vi.mock('./kits/KitFilePane', () => ({
  KitFilePane: ({ refused }: { refused?: ReactNode }) => refused ?? null,
  UntitledKitPane: ({ refused }: { refused?: ReactNode }) => refused ?? null,
}))

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})
afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.restoreAllMocks()
})

const notice = () => container.querySelector('[data-testid="file-viewer-notice"]')?.textContent

it('shows a picture its editor refused read-only, and says so', async () => {
  await act(async () => root.render(createElement(WorkspaceFileViewerPane, { path: 'art/Logo.svg', format: 'design', active: true })))
  expect(container.querySelector('img')?.getAttribute('src')).toBe('/workspace-files/art/Logo.svg')
  expect(notice()).toBe('The editor could not open this picture, so it is shown here read-only.')
})

it('does so for a picture outside the workspace', async () => {
  Object.assign(URL, { createObjectURL: () => 'blob:logo', revokeObjectURL: () => {} })
  const { id } = openExternalDocument({ token: 'outside-svg', name: 'Logo.svg', bytes: new ArrayBuffer(4) })
  try {
    await act(async () => root.render(createElement(UntitledPane, { untitledId: id, name: 'Logo.svg', format: 'design', active: true })))
    expect(container.querySelector('img')?.getAttribute('src')).toBe('blob:logo')
    expect(notice()).toBe('The editor could not open this picture, so it is shown here read-only.')
  } finally {
    forgetUntitledDocument(id)
  }
})

it('leaves a file that is no picture to the editor alone', async () => {
  await act(async () => root.render(createElement(WorkspaceFileViewerPane, { path: 'art/Poster.kdesign', format: 'design', active: true })))
  expect(container.textContent).toBe('')
})
