import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { forgetUntitledDocument, openExternalDocument } from '@/features/kits/public'
import { UntitledPane, WorkspaceFileViewerPane } from './WorkspaceFileViewerPane'

const { copyImage, openFile, revealFolder, success, error } = vi.hoisted(() => ({
  copyImage: vi.fn(), openFile: vi.fn(), revealFolder: vi.fn(), success: vi.fn(), error: vi.fn(),
}))
vi.mock('@/services/desktop', () => ({
  copyImageToClipboard: copyImage, openWorkspaceFile: openFile, revealWorkspaceFolder: revealFolder, getDesktopBridge: () => window.kitionDesktop,
}))
vi.mock('@/services/workspaceFiles', () => ({
  resolveWorkspaceFileURL: (path: string) => `/workspace-files/${path.split('/').map(encodeURIComponent).join('/')}`,
}))
vi.mock('@/lib/notify', () => ({ notify: { success, error } }))

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root
const imagePath = 'Agent/images/Generated preview.png'

beforeEach(() => {
  vi.clearAllMocks()
  copyImage.mockResolvedValue(true)
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})
afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
})

async function render(active = true) {
  await act(async () => root.render(createElement(WorkspaceFileViewerPane, { path: imagePath, format: 'image', active })))
}
async function openMenu() {
  await act(async () => container.querySelector('img')!.dispatchEvent(
    new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 40, clientY: 80 }),
  ))
}
async function selectCopy() {
  await act(async () => document.querySelector<HTMLButtonElement>('[role="menuitem"]')!.click())
}

describe('WorkspaceFileViewerPane image clipboard', () => {
  it('copies the resolved image through the clipboard service and restores focus after selecting the menu item', async () => {
    await render()
    await openMenu()
    expect(document.querySelector('[role="menuitem"]')?.textContent).toBe('Copy image')
    await selectCopy()
    expect(copyImage).toHaveBeenCalledWith('/workspace-files/Agent/images/Generated%20preview.png')
    expect(success).toHaveBeenCalledWith('Image copied')
    expect(document.querySelector('[role="menu"]')).toBeNull()
    expect(document.activeElement).toBe(container.querySelector('img'))
  })

  it.each([false, new Error('Clipboard is unavailable')])('reports an unsuccessful clipboard write and allows retrying: %s', async (failure) => {
    if (failure instanceof Error) copyImage.mockRejectedValueOnce(failure)
    else copyImage.mockResolvedValueOnce(failure)
    await render()
    await openMenu()
    await selectCopy()
    expect(success).not.toHaveBeenCalled()
    expect(error).toHaveBeenCalledWith('Could not copy image', expect.any(Object))
    await openMenu()
    await selectCopy()
    expect(success).toHaveBeenCalledWith('Image copied')
  })

  it('dismisses the menu on Escape or when its image tab becomes inactive', async () => {
    await render()
    await act(async () => container.querySelector('img')!.dispatchEvent(
      new KeyboardEvent('keydown', { bubbles: true, key: 'F10', shiftKey: true }),
    ))
    expect(document.querySelector('[role="menu"]')).not.toBeNull()
    await act(async () => document.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key: 'Escape' })))
    expect(document.activeElement).toBe(container.querySelector('img'))
    expect(document.querySelector('[role="menu"]')).toBeNull()
    await openMenu()
    await render(false)
    expect(document.querySelector('[role="menu"]')).toBeNull()
    expect(copyImage).not.toHaveBeenCalled()
  })
})

describe('WorkspaceFileViewerPane read-only Viewer', () => {
  async function renderFile(path: string, format: string) {
    await act(async () => root.render(createElement(WorkspaceFileViewerPane, { path, format, active: true })))
  }
  const actions = () => Array.from(container.querySelectorAll('.workspace-file-viewer__actions button')).map((button) => button.textContent || button.getAttribute('aria-label'))

  it('gives every file the same toolbar, a picture with zoom and copy as well', async () => {
    await render()
    expect(container.querySelector('.workspace-file-viewer__name')?.textContent).toBe('Generated preview')
    expect(Array.from(container.querySelectorAll('.workspace-file-viewer__format-chip')).at(-1)?.textContent).toBe('Read only')
    expect(actions()).toEqual(['Zoom out', 'Fit', 'Zoom in', 'Copy image', 'Open in system', 'Show in Finder'])

    await renderFile('Media/Clip.mp4', 'video')
    expect(container.querySelector('video')?.getAttribute('src')).toBe('/workspace-files/Media/Clip.mp4')
    expect(actions().slice(-2)).toEqual(['Open in system', 'Show in Finder'])
    expect(actions()).not.toContain('Zoom in')
  })

  it('names File Explorer on Windows', async () => {
    Object.assign(window, { __KITION_DESKTOP__: { platform: 'win32' } })
    try {
      await render()
      expect(actions().slice(-1)).toEqual(['Show in File Explorer'])
    } finally {
      delete (window as any).__KITION_DESKTOP__
    }
  })

  it('switches a picture between fit and actual size', async () => {
    await render()
    const image = container.querySelector('img')!
    Object.defineProperty(image, 'naturalWidth', { value: 400 })
    Object.defineProperty(image, 'naturalHeight', { value: 200 })
    await act(async () => image.dispatchEvent(new Event('load')))
    const zoom = container.querySelector<HTMLButtonElement>('[data-testid="file-viewer-zoom"]')!
    await act(async () => zoom.click())
    expect(zoom.textContent).toBe('100%')
    expect(image.style.width).toBe('400px')
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Zoom in"]')!.click())
    expect(zoom.textContent).toBe('125%')
    expect(image.style.width).toBe('500px')
    await act(async () => zoom.click())
    expect(zoom.textContent).toBe('Fit')
    expect(image.style.width).toBe('')
  })

  it('plays a sound in the pane', async () => {
    await renderFile('Media/Voice.mp3', 'audio')
    expect(container.querySelector('audio')?.getAttribute('src')).toBe('/workspace-files/Media/Voice.mp3')
  })

  it('shows a text file as text, and a file that cannot be read as a card with the system app', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(new Response('line one\nline two'))
    await renderFile('Notes/log.txt', 'text')
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)) })
    expect(fetchMock).toHaveBeenCalledWith('/workspace-files/Notes/log.txt')
    expect(container.querySelector('[data-testid="file-viewer-text"]')?.textContent).toBe('line one\nline two')

    fetchMock.mockRejectedValueOnce(new Error('offline'))
    await renderFile('Notes/other.txt', 'text')
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)) })
    expect(container.querySelector('[data-testid="file-viewer-text"]')).toBeNull()
    expect(container.querySelector('.workspace-file-viewer__primary')?.textContent).toBe('Open in system')
    fetchMock.mockRestore()
  })

  it('offers the system app for a file it cannot show', async () => {
    await renderFile('Archive/data.bin', 'binary')
    expect(container.querySelector('.workspace-file-viewer__placeholder-path')?.textContent).toBe('Archive/data.bin')
    expect(container.querySelector('.workspace-file-viewer__primary')?.textContent).toBe('Open in system')
  })

  it('says that a file of an earlier Kition no longer opens, that it is unchanged, and where it is', async () => {
    await renderFile('Brand/Logo.kvector', 'retired')
    const card = container.querySelector('[data-testid="file-retired"]')
    expect(card?.textContent).toContain('Kition no longer opens .kvector files')
    expect(card?.textContent).toContain('unchanged')
    expect(card?.textContent).toContain('Brand/Logo.kvector')
    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="file-retired-reveal"]')!.click())
    expect(revealFolder).toHaveBeenCalledExactlyOnceWith('Brand')
    expect(openFile).not.toHaveBeenCalled()
  })

  it('shows where such a file is outside the workspace too', async () => {
    const reveal = vi.fn().mockResolvedValueOnce(true).mockResolvedValueOnce(false)
    window.kitionDesktop = { RevealExternalFile: reveal, ForgetExternalFile: async () => {} }
    const { id } = openExternalDocument({ token: 'outside-1', name: 'Brand.ai', bytes: new ArrayBuffer(0) })
    try {
      await act(async () => root.render(createElement(UntitledPane, { untitledId: id, name: 'Brand.ai', format: 'retired', active: true })))
      expect(container.querySelector('[data-testid="file-retired"]')?.textContent).toContain('Kition no longer opens .ai files')
      const click = () => act(async () => container.querySelector<HTMLButtonElement>('[data-testid="file-retired-reveal"]')!.click())
      await click()
      expect(reveal).toHaveBeenCalledWith('outside-1')
      expect(error).not.toHaveBeenCalled()
      await click()
      expect(error).toHaveBeenCalledExactlyOnceWith('“Brand.ai” is not there any more. It was moved, renamed or deleted.')
      expect(revealFolder).not.toHaveBeenCalled()
    } finally {
      forgetUntitledDocument(id)
      delete window.kitionDesktop
    }
  })

  it('says in the interface language which file the system app could not open, with the reason under it', async () => {
    openFile.mockRejectedValueOnce(new Error('no application is set for .bin'))
    await renderFile('Archive/data.bin', 'binary')
    await act(async () => container.querySelector<HTMLButtonElement>('.workspace-file-viewer__primary')!.click())
    expect(openFile).toHaveBeenCalledWith('Archive/data.bin')
    expect(error).toHaveBeenCalledWith('Could not open data.bin', { description: 'no application is set for .bin' })
  })
})
