// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const notify = vi.hoisted(() => ({ success: vi.fn(), warning: vi.fn(), error: vi.fn(), info: vi.fn() }))
vi.mock('@/lib/notify', () => ({ notify }))

import { isTextDocument, kitSendCopy, unpackBeforeOpening } from './kitPackages'

const t = () => (key: string, options?: Record<string, unknown>) => `${key}${options ? ` ${JSON.stringify(options)}` : ''}`

beforeEach(() => {
  for (const each of Object.values(notify)) each.mockReset()
})

afterEach(() => {
  delete window.kitionDesktop
})

describe('Send a Copy', () => {
  it('packs Kition\'s own text formats as a plain ZIP, and every other file in its own extension', () => {
    expect(isTextDocument('notes/Trip.md')).toBe(true)
    expect(isTextDocument('notes/read me.txt')).toBe(true)
    expect(isTextDocument('site/index.html')).toBe(true)
    expect(isTextDocument('Report.kexample')).toBe(false)
    expect(isTextDocument('Slides.pptx')).toBe(false)
  })

  it('is not offered without the desktop app', () => {
    expect(kitSendCopy({ path: 'a.md', kitId: 'kit.example', t, beforePacking: async () => {} })).toBeUndefined()
  })

  it('saves the editor first, packs the file as its format says, and tells what was saved', async () => {
    const order: string[] = []
    const SendWorkspaceCopy = vi.fn(async () => {
      order.push('pack')
      return { path: '/Users/me/Trip.zip', name: 'Trip.zip', assets: 1, missing: [] }
    })
    window.kitionDesktop = { SendWorkspaceCopy }
    const send = kitSendCopy({ path: 'notes/Trip.md', kitId: 'kit.example', t, beforePacking: async () => { order.push('save') } })
    await expect(send!()).resolves.toBe(true)
    expect(order).toEqual(['save', 'pack'])
    expect(SendWorkspaceCopy).toHaveBeenCalledWith({ path: 'notes/Trip.md', kit: 'kit.example', text: true, dialog_title: 'kitEditor.sendCopy.title' })
    expect(notify.success).toHaveBeenCalledWith('kitEditor.sendCopy.saved {"name":"Trip.zip"}')
  })

  it('answers not done when the person cancels, and warns about attachments the workspace lacks', async () => {
    const SendWorkspaceCopy = vi.fn()
      .mockResolvedValueOnce({ path: null, name: 'Report.kexample', assets: 0, missing: [] })
      .mockResolvedValueOnce({ path: '/tmp/Report.kexample', name: 'Report.kexample', assets: 1, missing: ['a'.repeat(64)] })
    window.kitionDesktop = { SendWorkspaceCopy }
    const send = kitSendCopy({ path: 'Report.kexample', kitId: 'kit.example', t, beforePacking: async () => {} })!
    await expect(send()).resolves.toBe(false)
    expect(SendWorkspaceCopy).toHaveBeenLastCalledWith(expect.objectContaining({ text: false }))
    expect(notify.success).not.toHaveBeenCalled()
    await expect(send()).resolves.toBe(true)
    expect(notify.warning).toHaveBeenCalledWith('kitEditor.sendCopy.missing {"name":"Report.kexample","count":1}')
  })

  it('carries the files the document links, as its kit reported them, and counts the ones not found', async () => {
    const SendWorkspaceCopy = vi.fn().mockResolvedValue({ path: '/tmp/Cut.kfilm', name: 'Cut.kfilm', assets: 0, missing: [], linked: 1, unlinked: ['../clips/gone.mov'] })
    window.kitionDesktop = { SendWorkspaceCopy }
    const send = kitSendCopy({ path: 'films/Cut.kfilm', kitId: 'kit.film', t, links: () => ['../clips/a.mov', '../clips/gone.mov'], beforePacking: async () => {} })!
    await expect(send()).resolves.toBe(true)
    expect(SendWorkspaceCopy).toHaveBeenCalledWith({ path: 'films/Cut.kfilm', kit: 'kit.film', text: false, links: ['../clips/a.mov', '../clips/gone.mov'], dialog_title: 'kitEditor.sendCopy.title' })
    expect(notify.warning).toHaveBeenCalledWith('kitEditor.sendCopy.missing {"name":"Cut.kfilm","count":1}')
  })

  it('offers Show in Finder for the saved copy, by the token the shell gave', async () => {
    const RevealChosenFile = vi.fn(async () => true)
    window.kitionDesktop = { SendWorkspaceCopy: async () => ({ path: '/Users/me/Trip.zip', reveal: 'token-1', name: 'Trip.zip', assets: 1, missing: [] }), RevealChosenFile }
    const send = kitSendCopy({ path: 'notes/Trip.md', kitId: 'kit.example', t, beforePacking: async () => {} })!
    await expect(send()).resolves.toBe(true)
    const [message, options] = notify.success.mock.calls[0]
    expect(message).toBe('kitEditor.sendCopy.saved {"name":"Trip.zip"}')
    expect(options).toMatchObject({ duration: 8000, action: { label: 'kitEditor.sendCopy.reveal' } })
    options.action.onClick()
    expect(RevealChosenFile).toHaveBeenCalledWith('token-1')
  })

  it('asks for the label of the system\'s file manager', async () => {
    Object.assign(window, { __KITION_DESKTOP__: { platform: 'win32' } })
    try {
      window.kitionDesktop = { SendWorkspaceCopy: async () => ({ path: 'C:/Trip.zip', reveal: 'token-1', name: 'Trip.zip', assets: 1, missing: [] }), RevealChosenFile: async () => true }
      await kitSendCopy({ path: 'notes/Trip.md', kitId: 'kit.example', t, beforePacking: async () => {} })!()
      expect(notify.success.mock.calls[0][1]).toMatchObject({ action: { label: 'kitEditor.sendCopy.reveal {"context":"win32"}' } })
    } finally {
      delete (window as any).__KITION_DESKTOP__
    }
  })

  it('reports a copy that could not be made', async () => {
    window.kitionDesktop = { SendWorkspaceCopy: async () => { throw new Error('disk full') } }
    const send = kitSendCopy({ path: 'Report.kexample', kitId: 'kit.example', t, beforePacking: async () => {} })!
    await expect(send()).resolves.toBe(false)
    expect(notify.error).toHaveBeenCalledWith('kitEditor.sendCopy.failed {"reason":"disk full"}')
  })
})

describe('opening a package', () => {
  it('unpacks a package in place and tells the workspace the file changed', async () => {
    const changed = vi.fn()
    window.addEventListener('kition:kit-file:changed', changed)
    window.kitionDesktop = { UnpackWorkspacePackage: vi.fn(async () => ({ unpacked: true as const, kit: 'kit.example', assets: 2, added: 2 })) }
    await expect(unpackBeforeOpening('Report.kexample', t)).resolves.toBe(true)
    expect(changed).toHaveBeenCalledOnce()
    window.kitionDesktop = { UnpackWorkspacePackage: vi.fn(async () => ({ unpacked: false as const })) }
    await expect(unpackBeforeOpening('Other.kexample', t)).resolves.toBe(false)
    expect(changed).toHaveBeenCalledOnce()
    window.removeEventListener('kition:kit-file:changed', changed)
    expect(notify.warning).not.toHaveBeenCalled()
  })

  it('says where the linked files are that could not go where the document looks for them', async () => {
    window.kitionDesktop = { UnpackWorkspacePackage: vi.fn(async () => ({ unpacked: true as const, kit: 'kit.film', assets: 0, added: 0, linked: [], aside: ['films/Cut files/a.mov', 'films/Cut files/b.mov'] })) }
    await expect(unpackBeforeOpening('films/Cut.kfilm', t)).resolves.toBe(true)
    expect(notify.warning).toHaveBeenCalledWith('kitEditor.linkedAside {"name":"Cut.kfilm","folder":"films/Cut files","count":2}', { duration: 15_000 })
  })
})
