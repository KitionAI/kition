import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const bridge = vi.hoisted(() => ({ ListFileOriginals: vi.fn(), CopyFileOriginal: vi.fn(), RevealChosenFile: vi.fn() }))
vi.mock('@/services/desktopClient/bridge', async (original) => ({ ...(await original<object>()), getDesktopBridge: () => bridge }))
const notify = vi.hoisted(() => ({ success: vi.fn(), error: vi.fn(), info: vi.fn() }))
vi.mock('@/lib/notify', () => ({ notify }))

import { FileOriginalsHost, FileOriginalsSection, requestFileOriginals } from './FileOriginals'

const original = { sha256: 'a'.repeat(64), size: 5 * 1024 * 1024, name: 'Report.docx', at: Date.UTC(2026, 11, 25, 12) }

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  bridge.ListFileOriginals.mockResolvedValue({ originals: [original] })
  bridge.CopyFileOriginal.mockResolvedValue({ name: 'Report (2026-12-25).docx', reveal: 'token-1' })
  bridge.RevealChosenFile.mockResolvedValue(true)
})
afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.clearAllMocks()
})

const byTestId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`)

describe('the file as it was before Kition', () => {
  it('is listed for the asked file and saved as a copy the person can find', async () => {
    await act(async () => root.render(createElement(FileOriginalsHost)))
    expect(byTestId('file-originals-dialog')).toBeNull()
    await act(async () => requestFileOriginals({ external: 'token-9' }, 'Report.docx'))
    expect(bridge.ListFileOriginals).toHaveBeenCalledWith({ external: 'token-9' })
    expect(byTestId('file-original')?.textContent).toContain('Report.docx')
    expect(byTestId('file-original')?.textContent).toContain('5.0 MB')
    await act(async () => byTestId('file-original-save')?.click())
    expect(bridge.CopyFileOriginal).toHaveBeenCalledWith({ external: 'token-9', sha256: original.sha256 })
    const [title, options] = notify.success.mock.calls[0] as [string, { action: { onClick: () => void } }]
    expect(title).toContain('Report (2026-12-25).docx')
    options.action.onClick()
    expect(bridge.RevealChosenFile).toHaveBeenCalledWith('token-1')
  })

  it('says that nothing is kept, and says that it could not be read, which is not the same', async () => {
    await act(async () => root.render(createElement(FileOriginalsHost)))
    bridge.ListFileOriginals.mockResolvedValue({ originals: [] })
    await act(async () => requestFileOriginals({ path: 'New.docx' }, 'New.docx'))
    expect(byTestId('file-originals-none')).not.toBeNull()
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    bridge.ListFileOriginals.mockRejectedValue(new Error('damaged'))
    await act(async () => requestFileOriginals({ path: 'Old.docx' }, 'Old.docx'))
    expect(byTestId('file-originals-none')).toBeNull()
    expect(byTestId('file-originals-dialog')?.querySelector('[role="alert"]')).not.toBeNull()
  })

  it('has a section in the version history only when something is kept', async () => {
    await act(async () => root.render(createElement(FileOriginalsSection, { path: 'Notes/Report.docx' })))
    expect(bridge.ListFileOriginals).toHaveBeenCalledWith({ path: 'Notes/Report.docx' })
    expect(byTestId('file-originals-section')).not.toBeNull()
    bridge.ListFileOriginals.mockResolvedValue({ originals: [] })
    await act(async () => root.render(createElement(FileOriginalsSection, { path: 'Notes/New.docx' })))
    expect(byTestId('file-originals-section')).toBeNull()
  })
})
