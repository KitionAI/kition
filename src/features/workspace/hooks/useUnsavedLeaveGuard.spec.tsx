import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { forgetUntitledDocument, openUntitledDocument, registerUntitledSave, UNTITLED_OPEN_EVENT, untitledDocument, untitledDocumentPlaced } from '@/features/kits/kition/untitledDocuments'
import { registerBridgeEditor } from '@/features/kits/kition/kitBridge'
import type { UnsavedCloseChoice } from '@/features/workspace/components/UnsavedCloseDialog'
import { mayLeaveDesktop } from '@/services/desktopLeave'
import { installUpdate } from '@/services/desktopUpdates'
import { useUnsavedLeaveGuard } from './useUnsavedLeaveGuard'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const UpdatesInstall = vi.fn(async () => undefined)
let root: Root | null = null
let container: HTMLDivElement | null = null
const opened: string[] = []

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
  opened.splice(0).forEach(forgetUntitledDocument)
  delete (globalThis as { kitionDesktop?: unknown }).kitionDesktop
  UpdatesInstall.mockClear()
})

async function guard(choice: UnsavedCloseChoice) {
  const ask = vi.fn(async (): Promise<UnsavedCloseChoice> => choice)
  function Probe() {
    useUnsavedLeaveGuard(ask)
    return null
  }
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container!)
    root.render(createElement(Probe))
  })
  return ask
}

/** A document a kit made, open in a tab of its own and never saved. */
function openKitMadeDocument(name: string) {
  const ids: string[] = []
  const heard = (event: Event) => ids.push((event as CustomEvent<{ id: string }>).detail.id)
  window.addEventListener(UNTITLED_OPEN_EVENT, heard)
  try {
    expect(openUntitledDocument({ bytes: new TextEncoder().encode('%PDF-1.7'), name })).toBe(true)
  } finally {
    window.removeEventListener(UNTITLED_OPEN_EVENT, heard)
  }
  opened.push(...ids)
  return ids[0]!
}

describe('quitting from outside the window with a document not saved', () => {
  it('brings the window to the front with the question, and only then', async () => {
    const WindowAction = vi.fn(async () => undefined)
    Object.assign(globalThis, { kitionDesktop: { WindowAction } })
    const ask = await guard('cancel')
    await expect(mayLeaveDesktop('quit')).resolves.toBe(true)
    expect(WindowAction).not.toHaveBeenCalled()
    openKitMadeDocument('Report.pdf')
    await expect(mayLeaveDesktop('quit')).resolves.toBe(false)
    expect(ask).toHaveBeenCalledOnce()
    expect(WindowAction.mock.calls).toEqual([['front']])
  })
})

describe('quitting with edits in a new document that was saved outside the workspace', () => {
  it('asks about the file it is now, not the name it was made with', async () => {
    Object.assign(globalThis, { kitionDesktop: { WindowAction: async () => undefined } })
    const id = openKitMadeDocument('Shop.pdf')
    const stop = registerUntitledSave(id, async () => true, () => true)
    try {
      untitledDocumentPlaced(untitledDocument(id)!, 'Client final.pdf', new ArrayBuffer(1), { external: 'file-1', version: 'v1' })
      const ask = await guard('cancel')
      await expect(mayLeaveDesktop('quit')).resolves.toBe(false)
      expect(ask).toHaveBeenCalledExactlyOnceWith({ kind: 'window', names: ['Client final'] })
    } finally {
      stop()
    }
  })
})

describe('what is edited while the documents are saved', () => {
  it('is asked about again, and is not when the person drops it', async () => {
    const WindowAction = vi.fn(async () => undefined)
    Object.assign(globalThis, { kitionDesktop: { WindowAction } })
    let edits = 1
    const save = vi.fn(async () => {
      // The person types on while the first save is on its way.
      edits = save.mock.calls.length === 1 ? 1 : 0
      return true
    })
    const stop = registerBridgeEditor({ path: 'Notes/Plan.md', dirty: () => edits > 0, save } as never)
    try {
      const ask = await guard('save')
      await expect(mayLeaveDesktop('quit')).resolves.toBe(true)
      expect(save).toHaveBeenCalledTimes(2)
      expect(ask).toHaveBeenCalledTimes(2)

      edits = 1
      ask.mockClear()
      ask.mockResolvedValue('discard')
      await expect(mayLeaveDesktop('quit')).resolves.toBe(true)
      expect(ask).toHaveBeenCalledOnce()
    } finally {
      stop()
    }
  })
})

describe('restarting into an update with documents not saved', () => {
  it('asks about a document a kit made and never saved, and installs nothing when the person stays', async () => {
    Object.assign(globalThis, { kitionDesktop: { UpdatesInstall } })
    openKitMadeDocument('Report, pages 2-3.pdf')
    const ask = await guard('cancel')
    await expect(installUpdate()).resolves.toBe('stayed')
    expect(ask).toHaveBeenCalledWith({ kind: 'window', names: ['Report, pages 2-3'] })
    expect(UpdatesInstall).not.toHaveBeenCalled()
  })

  it('saves it when the person chooses Save, and installs only once it was saved', async () => {
    Object.assign(globalThis, { kitionDesktop: { UpdatesInstall } })
    const id = openKitMadeDocument('Report.pdf')
    const save = vi.fn(async () => false)
    const stop = registerUntitledSave(id, save)
    try {
      await guard('save')
      await expect(installUpdate()).resolves.toBe('stayed')
      expect(save).toHaveBeenCalledOnce()
      expect(UpdatesInstall).not.toHaveBeenCalled()
      save.mockResolvedValue(true)
      await expect(installUpdate()).resolves.toBe('installed')
      expect(UpdatesInstall).toHaveBeenCalledOnce()
    } finally {
      stop()
    }
  })
})
