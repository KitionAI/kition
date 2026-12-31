import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

type Opened = {
  /** The frame the kit was mounted in: a kit page answers one handshake, so each open needs its own. */
  element: unknown
  readOnly: boolean
  /** The file's bytes the kit was opened with (empty: the KDM state alone is the document). */
  bytes: ArrayBuffer
  /** What `host/kdmStateRead` answered as the kit opened. */
  stored: { snapshot: ArrayBuffer; blobs: ArrayBuffer; fileStamp: string } | null
  closed: boolean
  write: (params: { path: string; bytes: ArrayBuffer; mode: 'save' | 'export' | 'create'; expected?: string | null }) => Promise<{ path: string; version: string }>
  read: (params: { path: string; offset?: number; length?: number }) => Promise<{ bytes: ArrayBuffer; version: string; size: number }>
  stamp: (params: { path: string }) => Promise<{ version: string | null }>
  shortcuts: string[]
  shortcut: (key: { key: string; code: string; meta: boolean; ctrl: boolean; shift: boolean; alt: boolean }) => void
}

const encode = (text: string) => new TextEncoder().encode(text).buffer as ArrayBuffer

/** The file: a slide file's titles as JSON. */
const fileState = { titles: ['Title', 'Agenda'], stamp: 'v1' }
/** The KDM state saved with the file, as the host's document store keeps it. */
const store: { kdmState: { snapshot: ArrayBuffer; blobs: ArrayBuffer; fileStamp: string } | null } = { kdmState: null }
/** The checkpoint the next KDM state write records, as the version history answers it; none when absent. */
/** `conflict`: another writer committed since the editor read, so each write is refused. */
const history: { checkpoint: { id: string; time: number; origin: string; version: string } | null; conflict: boolean } = { checkpoint: null, conflict: false }

/** Every kit opened, oldest first. */
const opened: Opened[] = []
/** Every theme Kition sent an open kit after its handshake (`ui/theme`), oldest first. */
const themes: Array<{ colorScheme: string }> = []
/** Every language Kition sent an open kit after its handshake (`ui/locale`), oldest first. */
const locales: string[] = []

type FakeOptions = {
  document: { path: string; bytes: ArrayBuffer; version?: string | null; readOnly?: boolean }
  shortcuts: string[]
  handlers: {
    write: Opened['write']
    read: Opened['read']
    stamp: Opened['stamp']
    shortcut: Opened['shortcut']
    kdmStateRead: (params: { path: string }) => Promise<{ snapshot: ArrayBuffer; blobs: ArrayBuffer; fileStamp: string } | null>
  }
}

/** A kit as the standard's kits open a document: it asks for the KDM state saved with the file, then opens. */
async function openFakeKit(element: unknown, options: FakeOptions): Promise<Opened> {
  const { document, handlers } = options
  const stored = await handlers.kdmStateRead({ path: document.path })
  return {
    element,
    readOnly: Boolean(document.readOnly),
    bytes: document.bytes,
    stored,
    closed: false,
    write: handlers.write,
    read: handlers.read,
    stamp: handlers.stamp,
    shortcuts: options.shortcuts,
    shortcut: handlers.shortcut,
  }
}

// The rest of @kition/sdk/host (KitFiles' helpers, KitRpcError) stays real: only mounting is faked.
vi.mock('@kition/sdk/host', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@kition/sdk/host')>()),
  mountKit: vi.fn(async (element: unknown, options: FakeOptions) => {
    const kit = await openFakeKit(element, options)
    opened.push(kit)
    return {
      capabilities: kitLists.capabilities,
      close: () => {
        kit.closed = true
      },
      setLocale: (locale: string) => {
        locales.push(locale)
      },
      setTheme: (theme: { colorScheme: string }) => {
        themes.push(theme)
      },
      focus: () => undefined,
      ai: { run: (_steps: unknown, save: boolean) => kitDoes.run(kit, save) },
      save: () => kitDoes.save(kit),
    }
  }),
}))

/** The capabilities the fake kit lists. */
const kitLists = vi.hoisted(() => ({ capabilities: ['kdm-state'] }))
/** What the fake kit does when the agent runs steps on it, or when Kition asks it to save. */
const kitDoes = vi.hoisted(() => {
  const save = async (kit: { write: (params: { path: string; bytes: ArrayBuffer; mode: 'save' }) => Promise<unknown> }) => {
    await kit.write({ path: 'Shared/Poster.test', bytes: new ArrayBuffer(0), mode: 'save' })
    return { saved: true }
  }
  const run = async (_kit: unknown, _save: boolean) => ({ completed: [], saved: false })
  return { defaults: { save, run }, save, run }
})

/** The workspace files that exist (`stamp` answers null for any other path). */
const existing = new Set(['Shared/Poster.test', 'Shared/Poster.mp4'])
/** Workspace files the kit file service finds missing (`stampKitFile` answers null). */
const missingKitFiles = new Set(['Gone.ktest', 'Shared/Gone.ktest'])
/** The paths read through each of Kition's two file services: its own, and the one kits read through (rule LR2). */
const reads: { host: string[]; kit: string[] } = { host: [], kit: [] }
vi.mock('./kitionHost', () => ({
  KITION_KIT_HOST: {
    read: async (path: string) => {
      reads.host.push(path)
      return { bytes: encode(JSON.stringify(fileState.titles)), stamp: fileState.stamp }
    },
    stamp: async (path: string) => {
      reads.host.push(path)
      return existing.has(path) ? fileState.stamp : null
    },
    lend: () => null,
  },
  readKitFile: async (path: string) => {
    reads.kit.push(path)
    return { bytes: encode('lent'), stamp: 'lent-1' }
  },
  stampKitFile: async (path: string) => {
    reads.kit.push(path)
    return missingKitFiles.has(path) ? null : 'lent-1'
  },
  readKitKdmState: async (path: string, _kitId: string, held?: { current?: unknown }) => {
    if (held) held.current = { fileId: path, generation: 4 }
    return store.kdmState
  },
  writeKitKdmState: async (path: string, _kitId: string, kdmState: { snapshot: ArrayBuffer; blobs: ArrayBuffer; fileStamp: string }, options?: { held?: { current?: unknown } }) => {
    if (history.conflict) throw new Error('DOCUMENT_DATA_CONFLICT: generation 5 is stored')
    store.kdmState = kdmState
    stateWrites.push(path)
    stateWritesOver.push(options?.held?.current)
    return history.checkpoint ? { checkpoint: history.checkpoint } : {}
  },
}))

/** The documents whose KDM state was written, oldest first. */
const stateWrites: string[] = []
/** The stored data each of those writes went over (`undefined`: whatever is stored). */
const stateWritesOver: unknown[] = []
const writes: Array<{ path: string; document?: string }> = []
vi.mock('@/api/kits', () => ({ notifyKitFileChanged: () => undefined, writeKitFile: vi.fn(async (path: string, _bytes: Uint8Array, options?: { document?: string }) => void writes.push({ path, ...options })) }))
/** The editors KitFrame offered the agent's bridge, oldest first. */
const bridgeEditors = vi.hoisted(() => [] as Array<{ capabilities?: readonly string[]; follow?: unknown; dirty: () => boolean; save?: (by: 'agent' | 'person') => Promise<boolean>; run: (steps: Array<{ command: string }>, save: boolean) => Promise<unknown>; beforeAgentWrite?: () => Promise<void> }>)
/** The workspace files open in another tab with unsaved edits. */
const openUnsaved = vi.hoisted(() => new Set<string>())
vi.mock('./kitBridge', () => ({
  openWithUnsavedEdits: (path: string) => openUnsaved.has(path),
  registerBridgeEditor: (editor: (typeof bridgeEditors)[number]) => {
    bridgeEditors.push(editor)
    return () => undefined
  },
  reportBridgeChange: () => undefined,
}))
/** The Getting Started items checked off, in order. */
const checkedOff = vi.hoisted(() => [] as string[])
vi.mock('@/services/desktopState', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/services/desktopState')>()),
  recordSavedEdit: async (_now?: Date, item?: string | null) => void (item && checkedOff.push(item)),
}))
/** The checkpoint before an agent's write: Kition's own, unless a test does it (`checkpointing.does`). */
const checkpointing = vi.hoisted(() => ({ does: null as null | ((save: () => Promise<unknown>) => Promise<void>) }))
vi.mock('./kitCheckpoints', async (importOriginal) => {
  const original = await importOriginal<typeof import('./kitCheckpoints')>()
  return {
    ...original,
    checkpointBeforeAgentWrite: (...args: Parameters<typeof original.checkpointBeforeAgentWrite>) =>
      (checkpointing.does ? checkpointing.does(args[2]) : original.checkpointBeforeAgentWrite(...args)),
  }
})
vi.mock('./kitTestBridge', () => ({ registerKitTestFrame: () => () => undefined }))
vi.mock('./pickWorkspaceFile', async (original) => ({ ...(await original<typeof import('./pickWorkspaceFile')>()), pickWorkspaceFile: async () => null }))

vi.mock('./kitConnections', () => ({ registerKitConnection: vi.fn(() => () => undefined), markKitDocumentShown: vi.fn() }))

const external = vi.hoisted(() => ({ opened: [] as string[] }))
vi.mock('@/services/desktop', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/services/desktop')>()),
  openExternalURL: vi.fn(async (url: string) => void external.opened.push(url)),
  // The workspace the picker lists: the document, a file of its kind beside it and one elsewhere, Kition's store, another kind.
  listWorkspaceDocuments: vi.fn(async () => ({
    items: [
      { path: 'Shared', name: 'Shared', type: 'folder', children: [
        { path: 'Shared/Poster.test', name: 'Poster.test', type: 'file' },
        { path: 'Shared/Kit.test', name: 'Kit.test', type: 'file' },
      ] },
      { path: 'Libraries', name: 'Libraries', type: 'folder', children: [{ path: 'Libraries/Brand.test', name: 'Brand.test', type: 'file' }] },
      { path: '.kition', name: '.kition', type: 'folder', children: [{ path: '.kition/Copy.test', name: 'Copy.test', type: 'file' }] },
      { path: 'Notes.md', name: 'Notes.md', type: 'file' },
    ],
  })),
}))

// `.ktest` files are the test kit's own format (Save as Kition Document writes one beside the document).
vi.mock('@/services/workspaceFormats', async (importOriginal) => {
  const original = await importOriginal<typeof import('@/services/workspaceFormats')>()
  return {
    ...original,
    inferWorkspaceItemFormat: (path: string) => (path.endsWith('.ktest') ? 'ktest' : original.inferWorkspaceItemFormat(path)),
    kitForWorkspaceFormat: (format: string, options?: { views?: boolean }) => (format === 'ktest' ? { id: 'kit.test', name: 'test', title: 'Test' } : original.kitForWorkspaceFormat(format, options)),
  }
})

import { filesCapabilities, mountKit, openFileSession } from '@kition/sdk/host'
import { PORTAL_ACCOUNT_STORAGE_KEY } from '@/services/portalAccount'
import { setCurrentLocale } from '@/i18n'
import { KitFrame } from './KitFrame'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true
;(globalThis as { __APP_VERSION__?: string }).__APP_VERSION__ = 'test'

const KIT = { kitId: 'kit.test', dir: 'test-ui' }
const PATH = 'Shared/Poster.test'

let container: HTMLDivElement
let root: Root | null = null

async function settle() {
  for (let round = 0; round < 5; round += 1) await act(async () => new Promise((resolve) => setTimeout(resolve, 0)))
}

async function mount(props: Partial<Parameters<typeof KitFrame>[0]> = {}) {
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(KitFrame, { kit: KIT, path: PATH, active: true, ...props }))
  })
  await settle()
}

beforeEach(() => {
  opened.length = 0
  themes.length = 0
  locales.length = 0
  writes.length = 0
  stateWrites.length = 0
  stateWritesOver.length = 0
  reads.host.length = 0
  reads.kit.length = 0
  fileState.titles = ['Title', 'Agenda']
  store.kdmState = null
  history.checkpoint = null
  history.conflict = false
  kitLists.capabilities = ['kdm-state']
  external.opened.length = 0
})

/** The handlers Kition gave the kit it mounted last. */
const lastHandlers = () => (vi.mocked(mountKit).mock.calls.at(-1)?.[1] as unknown as { handlers: Record<string, ((params: unknown) => Promise<unknown>) | undefined> }).handlers

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
  document.documentElement.classList.remove('dark')
})

describe('KitFrame', () => {
  it('opens a kit in the scheme Kition shows and tells it each switch between light and dark (UI-H6)', async () => {
    document.documentElement.classList.add('dark')
    await mount()
    const options = vi.mocked(mountKit).mock.calls.at(-1)?.[1] as unknown as { theme: { colorScheme: string } }
    expect(options.theme.colorScheme).toBe('dark')
    expect(themes).toEqual([])

    await act(async () => document.documentElement.classList.remove('dark'))
    await settle()
    expect(themes.map((theme) => theme.colorScheme)).toEqual(['light'])

    await act(async () => root?.unmount())
    root = null
    document.documentElement.classList.add('dark')
    await settle()
    expect(themes.map((theme) => theme.colorScheme)).toEqual(['light'])
  })

  it('keeps the open kit connected when the person switches the language, and tells it the new one', async () => {
    await mount()
    expect(opened).toHaveLength(1)
    const options = vi.mocked(mountKit).mock.calls.at(-1)?.[1] as unknown as { locale: string }
    expect(options.locale).toBe('en-US')

    try {
      await act(async () => setCurrentLocale('fr-FR'))
      await settle()
      expect(opened).toHaveLength(1)
      expect(opened[0]!.closed).toBe(false)
      expect(locales.at(-1)).toBe('fr-FR')
    } finally {
      await act(async () => setCurrentLocale('en-US'))
    }
    expect(opened).toHaveLength(1)
    expect(locales.at(-1)).toBe('en-US')
  })

  it('opens files a link names through the workspace, and offers no opening without it', async () => {
    const onOpenLink = vi.fn(async () => ({ opened: true }))
    await mount({ onOpenLink })
    const params = { link: { name: 'Plan' }, view: { heading: ['Goals'] }, placement: 'tab' }
    expect(await lastHandlers().open!(params)).toEqual({ opened: true })
    expect(onOpenLink).toHaveBeenCalledWith(params)
    await act(async () => root?.unmount())
    await mount()
    expect(lastHandlers().open).toBeUndefined()
  })

  it('shows a file the kit exported in its own format in this tab when the kit opens it, and opens any other as a link', async () => {
    const onOpenLink = vi.fn(async () => ({ opened: true }))
    const shown: unknown[] = []
    const listen = (event: Event) => void shown.push((event as CustomEvent).detail)
    window.addEventListener('kition:workspace:open-path', listen)
    try {
      await mount({ onOpenLink })
      const { path } = await opened[0].write({ mode: 'export', path: 'Shared/Poster.ktest', bytes: encode('native') })
      expect(path).toBe('Shared/Poster.ktest')
      // Another kit's export, and the same file asked beside, open as links.
      const other = await opened[0].write({ mode: 'export', path: 'Shared/Poster.mp4', bytes: encode('movie') })
      await lastHandlers().open!({ link: { path: `/${other.path}` }, placement: 'tab' })
      await lastHandlers().open!({ link: { path: 'Poster.ktest' }, placement: 'beside' })
      expect(onOpenLink).toHaveBeenCalledTimes(2)
      expect(await lastHandlers().open!({ link: { path: 'Poster.ktest' }, placement: 'tab' })).toEqual({ opened: true })
      await settle()
      expect(onOpenLink).toHaveBeenCalledTimes(2)
      expect(shown).toEqual([{ path: 'Shared/Poster.ktest', savedFrom: PATH }])
      // An edit after the export: the new file no longer holds the document as shown, so it opens beside it.
      lastHandlers().changed!({ dirty: true, revision: 7, title: 'Poster' })
      await lastHandlers().open!({ link: { path: 'Poster.ktest' }, placement: 'tab' })
      await settle()
      expect(onOpenLink).toHaveBeenCalledTimes(3)
      expect(shown).toHaveLength(1)
    } finally {
      window.removeEventListener('kition:workspace:open-path', listen)
    }
  })

  it('links workspace files where they are (links/pick): only visible files of accept, not the document, nothing imported or copied', async () => {
    await mount()
    const asked = lastHandlers().pickLinks!({ purpose: 'library', accept: ['test'], multiple: false })
    await settle()
    const picker = document.querySelector('[data-testid="kit-file-picker"]')
    expect(picker?.getAttribute('data-mode')).toBe('link')
    const entries = [...document.querySelectorAll('[data-testid="kit-file-picker-entry"]')]
    expect(entries.map((entry) => entry.textContent)).toEqual(['Brand.testLibraries', 'Kit.testShared'])
    expect(document.querySelector('[data-testid="kit-file-picker-import"]')).toBeNull()
    await act(async () => (entries[0] as HTMLButtonElement).click())
    await act(async () => (document.querySelector('[data-testid="kit-file-picker-confirm"]') as HTMLButtonElement).click())
    expect(await asked).toEqual([{ path: 'Libraries/Brand.test', version: 'lent-1' }])
    expect(writes).toEqual([])

    const cancelled = lastHandlers().pickLinks!({ purpose: 'library', accept: ['test'] })
    await settle()
    await act(async () => (document.querySelector('[data-testid="kit-file-picker-cancel"]') as HTMLButtonElement).click())
    expect(await cancelled).toEqual([])
  })

  it("offers the workspace's File menu flows and asset store as host services, and a preview only asset.get", async () => {
    const fileActions = { newDocument: vi.fn(async () => false), rename: vi.fn(async () => 'Renamed.test'), move: vi.fn(async () => true), reveal: vi.fn(async () => true), delete: vi.fn(async () => true) }
    await mount({ fileActions })
    const services = (vi.mocked(mountKit).mock.calls.at(-1)?.[1] as unknown as { handlers: { services: Record<string, (params: unknown) => Promise<unknown>> } }).handlers.services
    expect(Object.keys(services).sort()).toEqual(['asset.get', 'asset.put', 'file.delete', 'file.move', 'file.new', 'file.rename', 'file.reveal', 'file.saveAs'])
    expect(await services['file.new']({})).toEqual({ done: false })
    expect(await services['file.rename']({ name: 'Renamed' })).toEqual({ name: 'Renamed.test' })
    expect(fileActions.rename).toHaveBeenCalledWith('Renamed')
    expect(await services['file.delete']({})).toEqual({ done: true })
    await act(async () => root?.unmount())
    await mount({ fileActions, preview: { snapshot: new ArrayBuffer(0), blobs: new ArrayBuffer(0) } })
    expect(Object.keys((vi.mocked(mountKit).mock.calls.at(-1)?.[1] as unknown as { handlers: { services: Record<string, unknown> } }).handlers.services)).toEqual(['asset.get'])
  })

  it('unpacks a sent copy before the kit opens it, and offers Send a Copy for a workspace file in the desktop app', async () => {
    const UnpackWorkspacePackage = vi.fn(async (_request: { path: string }) => ({ unpacked: false as const }))
    const SendWorkspaceCopy = vi.fn(async () => ({ path: '/tmp/Poster.test', name: 'Poster.test', assets: 1, missing: [] }))
    window.kitionDesktop = { UnpackWorkspacePackage, SendWorkspaceCopy }
    try {
      await mount()
      expect(UnpackWorkspacePackage).toHaveBeenCalledWith({ path: PATH })
      expect(UnpackWorkspacePackage.mock.invocationCallOrder[0]).toBeLessThan(vi.mocked(mountKit).mock.invocationCallOrder.at(-1)!)
      const services = lastHandlers().services as unknown as Record<string, (params: unknown) => Promise<unknown>>
      expect(await services['file.sendCopy']({})).toEqual({ done: true })
      expect(SendWorkspaceCopy).toHaveBeenCalledWith({ path: PATH, kit: KIT.kitId, text: false, dialog_title: expect.any(String) })
      await act(async () => root?.unmount())
      await mount({ preview: { snapshot: new ArrayBuffer(0), blobs: new ArrayBuffer(0) } })
      expect(UnpackWorkspacePackage).toHaveBeenCalledOnce()
    } finally {
      delete window.kitionDesktop
    }
  })

  it('offers no links/pick to a preview', async () => {
    await mount({ preview: { snapshot: new ArrayBuffer(0), blobs: new ArrayBuffer(0) } })
    expect(lastHandlers().pickLinks).toBeUndefined()
  })

  it('opens a web address in the browser only once the person confirmed it, showing its site', async () => {
    await mount()
    const asked = lastHandlers().openUrl!({ url: 'https://bücher.example/docs' })
    await settle()
    const dialog = document.querySelector('[data-testid="kit-open-url-dialog"]')
    expect(dialog?.querySelector('[data-testid="kit-open-url-host"]')?.textContent).toBe('bücher.example')
    expect(dialog?.querySelector('[data-testid="kit-open-url-ascii"]')?.textContent).toContain('xn--bcher-kva.example')
    expect(external.opened).toEqual([])
    await act(async () => (document.querySelector('[data-testid="kit-open-url-open"]') as HTMLButtonElement).click())
    expect(await asked).toEqual({ opened: true })
    expect(external.opened).toEqual(['https://bücher.example/docs'])

    const declined = lastHandlers().openUrl!({ url: 'https://example.com' })
    await settle()
    await act(async () => (document.querySelector('[data-testid="kit-open-url-cancel"]') as HTMLButtonElement).click())
    expect(await declined).toEqual({ opened: false })
    expect(external.opened).toHaveLength(1)
    expect(document.querySelector('[data-testid="kit-open-url-dialog"]')).toBeNull()
  })

  it('opens the document again in a new page, since a kit page answers one handshake', async () => {
    await mount()
    expect(opened).toHaveLength(1)
    await act(async () => root!.render(createElement(KitFrame, { kit: KIT, path: 'Shared/Kit.test', active: true })))
    await settle()
    expect(opened).toHaveLength(2)
    expect(opened[0]!.closed).toBe(true)
    expect(opened[1]!.element).toBeInstanceOf(HTMLIFrameElement)
    expect(opened[1]!.element).not.toBe(opened[0]!.element)
    expect(container.querySelector('[data-testid="kit-opening"]')).toBeNull()
  })

  it('shows a file its kit cannot open the way Kition can, and the failure when the file is not at fault', async () => {
    const refused = createElement('p', { 'data-testid': 'shown-otherwise' })
    vi.mocked(mountKit).mockRejectedValueOnce(new Error('too-large: the SVG is larger than 64 MB'))
    await mount({ refused })
    expect(container.querySelector('[data-testid="shown-otherwise"]')).not.toBeNull()
    await act(async () => root?.unmount())
    vi.mocked(mountKit).mockRejectedValueOnce(new Error('Failed to fetch'))
    await mount({ refused })
    expect(container.querySelector('[data-testid="shown-otherwise"]')).toBeNull()
    expect(container.textContent).toContain('Poster.test')
  })

  it('names the file it could not open, says it was not changed, and opens it again on request', async () => {
    vi.mocked(mountKit).mockRejectedValueOnce(new Error('codec: unrecognized image format'))
    await mount()
    const notice = container.querySelector('[data-testid="kit-open-failed"]')
    expect(notice?.getAttribute('role')).toBe('alert')
    expect(notice?.querySelector('h2')?.textContent).toBe('Could not open Poster.test')
    expect(notice?.textContent).toContain('The file may be damaged or not a valid TEST file. It has not been changed.')
    expect(notice?.querySelector('[data-testid="file-notice-detail"]')?.textContent).toBe('codec: unrecognized image format')
    expect(opened).toHaveLength(0)

    await act(async () => (container.querySelector('[data-testid="kit-open-retry"]') as HTMLButtonElement).click())
    await settle()
    expect(container.querySelector('[data-testid="kit-open-failed"]')).toBeNull()
    expect(opened).toHaveLength(1)
  })

  it('keeps the raw reason out of sight, under Technical details', async () => {
    vi.mocked(mountKit).mockRejectedValueOnce(new Error('codec: unrecognized image format'))
    await mount()
    const details = container.querySelector('[data-testid="kit-open-failed"] details')
    expect(details?.hasAttribute('open')).toBe(false)
    expect(details?.querySelector('summary')?.textContent).toBe('Technical details')
    expect(details?.querySelector('[data-testid="file-notice-detail"]')?.textContent).toBe('codec: unrecognized image format')
  })

  it("does not call the file damaged when Kition's file service cannot be reached", async () => {
    vi.mocked(mountKit).mockRejectedValueOnce(new TypeError('Failed to fetch'))
    await mount()
    const notice = container.querySelector('[data-testid="kit-open-failed"]')
    expect(notice?.textContent).toContain("Kition can't reach its file service right now. The file has not been changed.")
    expect(notice?.textContent).not.toContain('may be damaged')
  })

  it('does not call the file damaged when the editor itself could not start', async () => {
    vi.mocked(mountKit).mockRejectedValueOnce(new Error("failed to fetch Wasm: 500 Internal Server Error fetching '/kits/test-ui/engine/test_bg.wasm'"))
    await mount()
    const notice = container.querySelector('[data-testid="kit-open-failed"]')
    expect(notice?.textContent).toContain("The editor for TEST files couldn't start. The file has not been changed.")
    expect(notice?.textContent).not.toContain('may be damaged')
  })

  it('says a file is larger than the kit opens, with the limit, instead of calling it damaged', async () => {
    vi.mocked(mountKit).mockRejectedValueOnce(new Error('too-large: the page is 11.3 MB; the HTML kit opens pages of at most 8 MB'))
    await mount()
    const notice = container.querySelector('[data-testid="kit-open-failed"]')
    expect(notice?.textContent).toContain('This file is larger than 8 MB, the most the TEST editor opens. It has not been changed.')
    expect(notice?.textContent).not.toContain('may be damaged')
  })

  it("has the kit forward Kition's palette key, Cmd+., and keep Cmd+K for itself", async () => {
    await mount()
    expect(opened[0].shortcuts).toContain('Cmd+.')
    expect(opened[0].shortcuts).not.toContain('Cmd+K')
    const keys: Array<{ key: string; metaKey: boolean }> = []
    const listen = (event: KeyboardEvent) => keys.push({ key: event.key, metaKey: event.metaKey })
    window.addEventListener('keydown', listen)
    try {
      // A forwarded key reaches Kition's window as if pressed there (Shell opens the palette on Mod+.).
      opened[0].shortcut({ key: '.', code: 'Period', meta: true, ctrl: false, shift: false, alt: false })
    } finally {
      window.removeEventListener('keydown', listen)
    }
    expect(keys).toEqual([{ key: '.', metaKey: true }])
  })

  it('keeps what the person hides for the kit, for the next document it opens, and offers it on no past version', async () => {
    const last = () => vi.mocked(mountKit).mock.calls.at(-1)?.[1] as unknown as { ui: { personal?: unknown }; handlers: { customize?: (params: unknown) => void } }
    try {
      await mount({ kit: { kitId: 'kit.hides', dir: 'hides-ui' } })
      expect(last().ui.personal).toBeUndefined()
      last().handlers.customize!({ personal: { hide: ['menu:Help'] } })
      await act(async () => root?.unmount())
      root = null
      container?.remove()
      await mount({ kit: { kitId: 'kit.hides', dir: 'hides-ui' }, preview: { snapshot: encode('past'), blobs: encode('blobs') } })
      expect(last().ui.personal).toEqual({ hide: ['menu:Help'] })
      expect(last().handlers.customize).toBeUndefined()
    } finally {
      window.localStorage.removeItem('kition.kit-personal.kit.hides')
    }
  })

  it("allows the kit editor only the Menus and Classic display modes, opening an editable document in the kit's own Menus or else Classic, and a read-only one as the frame opens it", async () => {
    // Each package's kit.json: `ui.display` Menus, Single line, none, and no manifest at all.
    const manifests: Record<string, unknown> = { 'menus-ui': { ui: { display: 'menus' } }, 'line-ui': { ui: { display: 'line' } }, 'plain-ui': { ui: {} } }
    vi.stubGlobal('fetch', async (url: string) => {
      const dir = /^\/kits\/([^/]+)\/kit\.json$/.exec(url)?.[1]
      const manifest = dir ? manifests[dir] : undefined
      return manifest ? new Response(JSON.stringify(manifest), { status: 200 }) : new Response('', { status: 404 })
    })
    const lastUi = () => (vi.mocked(mountKit).mock.calls.at(-1)?.[1] as unknown as { ui?: unknown }).ui
    const open = async (props: Partial<Parameters<typeof KitFrame>[0]>) => {
      await act(async () => root?.unmount())
      root = null
      container?.remove()
      await mount(props)
      return lastUi()
    }
    try {
      expect(await open({ kit: { kitId: 'kit.menus', dir: 'menus-ui' } })).toEqual({ modes: { allowed: ['menus', 'classic'], default: 'menus' } })
      expect(await open({ kit: { kitId: 'kit.line', dir: 'line-ui' } })).toEqual({ modes: { allowed: ['menus', 'classic'], default: 'classic' } })
      expect(await open({ kit: { kitId: 'kit.plain', dir: 'plain-ui' } })).toEqual({ modes: { allowed: ['menus', 'classic'], default: 'classic' } })
      expect(await open({ kit: { kitId: 'kit.missing', dir: 'missing-ui' } })).toEqual({ modes: { allowed: ['menus', 'classic'], default: 'classic' } })
      // Read-only (a past version), even of a kit that defaults to Classic: no preset, the frame opens it in Menus.
      expect(await open({ kit: { kitId: 'kit.line', dir: 'line-ui' }, preview: { snapshot: encode('past'), blobs: encode('blobs') } })).toEqual({ modes: { allowed: ['menus', 'classic'] } })
      expect(opened.at(-1)?.readOnly).toBe(true)
    } finally {
      vi.unstubAllGlobals()
    }
  })

  it('lets the kit editor ask for the microphone, and for no other device', async () => {
    await mount()
    const allow = container.querySelector('[data-testid="kit-frame-window"]')?.getAttribute('allow') ?? ''
    expect(allow.split(';').map((feature) => feature.trim()).sort()).toEqual(['clipboard-read', 'clipboard-write', 'fullscreen', 'microphone'])
  })

  it('hands the kit the KDM state saved with its file, whatever the file stamp (UI-R1)', async () => {
    store.kdmState = { snapshot: encode('saved'), blobs: new ArrayBuffer(0), fileStamp: 'v0' }
    await mount()
    expect(opened[0].stored).toEqual(store.kdmState)
    expect(opened[0].bytes.byteLength).toBeGreaterThan(0)
    expect(opened[0].readOnly).toBe(false)
  })

  it("shows a past version read-only from its snapshot alone, under the file's stamp, and saves nothing", async () => {
    store.kdmState = { snapshot: encode('saved'), blobs: new ArrayBuffer(0), fileStamp: 'v1' }
    const preview = { snapshot: encode('past'), blobs: encode('blobs') }
    await mount({ preview })
    const [kit] = opened
    expect(kit.readOnly).toBe(true)
    expect(kit.bytes.byteLength).toBe(0)
    expect(kit.stored).toEqual({ snapshot: preview.snapshot, blobs: preview.blobs, fileStamp: fileState.stamp })
    await expect(kit.write({ path: PATH, bytes: new ArrayBuffer(1), mode: 'save' })).rejects.toThrow(/read-only/)
    expect(writes).toEqual([])
    expect(lastHandlers().kdmStateWrite).toBeDefined()
    await lastHandlers().kdmStateWrite!({ path: PATH, snapshot: encode('x'), blobs: new ArrayBuffer(0), fileStamp: 'v1', version: new ArrayBuffer(0) })
    expect(store.kdmState?.snapshot).toEqual(encode('saved'))
  })

  it('saves only the document the frame opened, and names it to the runtime', async () => {
    await mount()
    const kit = opened[0]
    // Another file of the same kind, other kits' files, and a path that climbs out to another file.
    for (const other of ['Shared/Other.test', 'Shared/Cover.psd', 'Report.docx', 'Shared/./Poster.test/../Other.test']) {
      await expect(kit.write({ path: other, bytes: new ArrayBuffer(1), mode: 'save' })).rejects.toThrow(/not this editor's document|outside the workspace/)
    }
    expect(writes).toEqual([])
    await expect(kit.write({ path: PATH, bytes: new ArrayBuffer(1), mode: 'save' })).resolves.toMatchObject({ path: PATH })
    expect(writes).toEqual([{ path: PATH, document: PATH }])
  })

  it('tells the proactive surfaces of a person\'s save its version history recorded, and of the editor shown', async () => {
    const { subscribeProactiveMoments } = await import('@/features/proactive/public')
    const told: unknown[] = []
    const stop = subscribeProactiveMoments((moment) => told.push(moment))
    const kdmState = { path: PATH, snapshot: encode('x'), blobs: new ArrayBuffer(0), fileStamp: 'v1', version: new ArrayBuffer(0) }
    const save = () => opened[0].write({ path: PATH, bytes: new ArrayBuffer(1), mode: 'save' })
    try {
      await mount()
      expect(told).toContainEqual({ type: 'editorOpened' })
      told.length = 0
      // The desktop keeps document data, and the save's KDM state write records a checkpoint.
      window.kitionDesktop = { WriteDocumentStore: vi.fn() } as never
      history.checkpoint = { id: 'c1', time: 1, origin: 'save', version: 'v' }
      await save()
      await lastHandlers().kdmStateWrite!(kdmState)
      expect(told).toEqual([{ type: 'documentCheckpointSaved', path: PATH }])

      told.length = 0
      // A KDM state write with no save before it (a commenter's), and an export: nothing.
      await lastHandlers().kdmStateWrite!(kdmState)
      await opened[0].write({ mode: 'export', path: 'Shared/Poster.ktest', bytes: encode('native') })
      // A save whose write recorded no checkpoint: nothing.
      history.checkpoint = null
      await save()
      await lastHandlers().kdmStateWrite!(kdmState)
      // The agent's save: its turn has its own moment.
      history.checkpoint = { id: 'c2', time: 2, origin: 'agent', version: 'w' }
      act(() => { lastHandlers().changed!({ dirty: true, revision: 8, by: 'agent' }) })
      await save()
      await lastHandlers().kdmStateWrite!(kdmState)
      expect(told).toEqual([])
    } finally {
      stop()
      delete (window as { kitionDesktop?: unknown }).kitionDesktop
    }
  })

  it('tells no save of a version history the browser preview does not keep', async () => {
    const { subscribeProactiveMoments } = await import('@/features/proactive/public')
    const told: unknown[] = []
    const stop = subscribeProactiveMoments((moment) => told.push(moment))
    try {
      await mount()
      told.length = 0
      history.checkpoint = { id: 'c1', time: 1, origin: 'save', version: 'v' }
      await opened[0].write({ path: PATH, bytes: new ArrayBuffer(1), mode: 'save' })
      await expect(lastHandlers().kdmStateWrite!({ path: PATH, snapshot: encode('x'), blobs: new ArrayBuffer(0), fileStamp: 'v1', version: new ArrayBuffer(0) })).rejects.toThrow('DOCUMENT_DATA_NOT_KEPT')
      expect(told).toEqual([])
    } finally {
      stop()
    }
  })

  it("tells the kit why a save failed in plain words, not the system's error", async () => {
    await mount()
    const { writeKitFile } = await import('@/api/kits')
    vi.mocked(writeKitFile).mockRejectedValueOnce(Object.assign(new Error('No space left on device (os error 28)'), { response: { status: 507, data: {} } }))
    await expect(opened[0].write({ path: PATH, bytes: new ArrayBuffer(1), mode: 'save' })).rejects.toThrow(
      /^There is no space left on this disk\. Free up some space, then save again\.$/,
    )
  })

  it('saves over the version its editor holds only', async () => {
    await mount()
    await opened[0].write({ path: PATH, bytes: new ArrayBuffer(1), mode: 'save', expected: 'v7' })
    expect(writes).toEqual([{ path: PATH, document: PATH, expected: 'v7' }])
  })

  // Case issue-encrypted-save-keeps-a-plain-copy.
  it('says of a save that it gives the file its password', async () => {
    await mount()
    await opened[0].write(Object.assign({ protects: true }, { path: PATH, bytes: new ArrayBuffer(1), mode: 'save' as const, expected: 'v7' }))
    expect(writes).toEqual([{ path: PATH, document: PATH, expected: 'v7', protects: true }])
  })

  it('answers a save over a file that was moved or deleted as a conflict, and makes the file anew only when the edits are kept', async () => {
    await mount()
    const save = (expected: string | null) => opened[0].write({ path: PATH, bytes: new ArrayBuffer(1), mode: 'save', expected })
    existing.delete(PATH)
    try {
      const { writeKitFile } = await import('@/api/kits')
      vi.mocked(writeKitFile).mockRejectedValueOnce(Object.assign(new Error('changed'), { response: { status: 409, data: {} } }))
      // The editor asks the person then, and saves no more by itself.
      await expect(save('v7')).rejects.toMatchObject({ code: -32000, data: { reason: 'conflict' } })
      expect(writes).toEqual([])
      // Over no version: a new file, which replaces none that came there meanwhile.
      await save(null)
      expect(writes).toEqual([{ path: PATH }])
    } finally {
      existing.add(PATH)
    }
    await save(null)
    expect(writes.at(-1)).toMatchObject({ path: PATH, document: PATH })
  })

  it('writes exports and new files as new files only, never naming a document', async () => {
    await mount()
    await opened[0].write({ path: 'Shared/Poster.mp4', bytes: new ArrayBuffer(1), mode: 'export' })
    expect(writes).toEqual([{ path: 'Shared/Poster 2.mp4' }])
  })

  it("reads the document and other workspace files, but never Kition's store or hidden paths", async () => {
    await mount()
    const kit = opened[0]
    reads.host.length = 0
    for (const hidden of ['.kition/data/index.json', '.kition/drafts/a/draft.bin', 'Shared/.hidden/cover.png', '.git/config', 'Shared/.env']) {
      await expect(kit.read({ path: hidden })).rejects.toThrow(/not readable by a kit/)
      await expect(kit.stamp({ path: hidden })).rejects.toThrow(/not readable by a kit/)
    }
    await expect(kit.read({ path: '../outside.png' })).rejects.toThrow(/outside the workspace/)
    expect(reads).toEqual({ host: [], kit: [] })
    // Files beside the document, and elsewhere in the workspace (media a project links), through the lent-file service.
    await expect(kit.read({ path: 'Shared/cover.png', offset: 1, length: 2 })).resolves.toMatchObject({ size: 4, version: 'lent-1' })
    await expect(kit.stamp({ path: 'Clips/intro.mp4' })).resolves.toEqual({ version: 'lent-1' })
    // The document itself, through Kition's own service, wherever it is.
    await expect(kit.read({ path: PATH })).resolves.toMatchObject({ version: 'v1' })
    expect(reads).toEqual({ host: [PATH], kit: ['Shared/cover.png', 'Clips/intro.mp4'] })
  })

  it('describes a workspace file to the kit: whether it exists and which kit opens it, never Kition\'s store or hidden paths (describe-file)', async () => {
    await mount()
    const describeFile = (path: string) => lastHandlers().describe!({ path })
    reads.host.length = 0
    reads.kit.length = 0
    for (const hidden of ['.kition/data/index.json', 'Shared/.hidden/cover.ktest', '.git/config']) {
      await expect(describeFile(hidden)).rejects.toThrow(/not readable by a kit/)
    }
    await expect(describeFile('../outside.ktest')).rejects.toThrow(/outside the workspace/)
    expect(reads).toEqual({ host: [], kit: [] })
    // A file elsewhere in the workspace, through the kit file service: there, or gone, with the kit that opens it.
    await expect(describeFile('Clips/Intro.ktest')).resolves.toEqual({ exists: true, kit: { name: 'test', title: 'Test' } })
    await expect(describeFile('Shared/Gone.ktest')).resolves.toEqual({ exists: false, kit: { name: 'test', title: 'Test' } })
    // A file no kit of this build opens has no kit.
    await expect(describeFile('Shared/data.unknownext')).resolves.toEqual({ exists: true })
    // The document itself, through Kition's own service.
    await expect(describeFile(PATH)).resolves.toMatchObject({ exists: true })
    expect(reads).toEqual({ host: [PATH], kit: ['Clips/Intro.ktest', 'Shared/Gone.ktest', 'Shared/data.unknownext'] })
  })
})

describe('KitCommon host', () => {
  const options = () => vi.mocked(mountKit).mock.calls.at(-1)![1]
  beforeEach(() => {
    vi.stubGlobal('fetch', async () => Response.json({ files: { create: ['pdf'], print: true } }))
  })
  afterEach(() => {
    delete window.kitionDesktop
    localStorage.removeItem(PORTAL_ACCOUNT_STORAGE_KEY)
    vi.unstubAllGlobals()
  })

  it('reveals the actual export written by this frame', async () => {
    const reveal = vi.fn().mockResolvedValue('')
    window.kitionDesktop = { RevealWorkspaceFolder: reveal }
    await mount()
    const files = options().files!
    expect(filesCapabilities(files)).toContain('files-reveal')
    const session = openFileSession({ ...files, gesture: () => true })
    try {
      const { path } = await opened[0].write({ mode: 'export', path: 'Shared/Poster.mp4', bytes: encode('movie') })
      expect(path).toBe('Shared/Poster 2.mp4')
      await expect(session.serve('files/reveal', { path })).resolves.toEqual({ revealed: true })
      expect(reveal).toHaveBeenCalledWith({ path })
      await expect(session.serve('files/reveal', { path: 'Shared/Kit.test' })).rejects.toMatchObject({ data: { reason: 'file-not-granted' } })
      expect(reveal).toHaveBeenCalledTimes(1)
    } finally {
      await session.end()
    }
  })

  it('asks the file tree to read the folder again after an export, and not after a save', async () => {
    const reloads: unknown[] = []
    const listen = (event: Event) => void reloads.push((event as CustomEvent).detail)
    window.addEventListener('kition:workspace-reload', listen)
    try {
      await mount()
      await opened[0].write({ mode: 'save', path: PATH, bytes: encode('saved') })
      expect(reloads).toEqual([])
      const { path } = await opened[0].write({ mode: 'export', path: 'Shared/Poster.pdf', bytes: encode('pdf') })
      expect(path).toBe('Shared/Poster.pdf')
      expect(reloads).toEqual([{ treeOnly: true }])
    } finally {
      window.removeEventListener('kition:workspace-reload', listen)
    }
  })

  it('reveals a file written outside the workspace using only the chosen token', async () => {
    const reveal = vi.fn(async () => true)
    const forget = vi.fn(async () => {})
    const write = vi.fn(async () => true)
    window.kitionDesktop = {
      RevealWorkspaceFolder: vi.fn(async () => ''), WriteChosenFile: write, RevealChosenFile: reveal, ForgetChosenFiles: forget,
      ChooseKitFiles: async () => ({ canceled: false, chosen: [{ token: 'chosen-1', name: 'Poster.pdf' }] }),
    }
    await mount()
    const session = openFileSession({ ...options().files!, gesture: () => true })
    try {
      const choosing = session.serve('files/pick', { purpose: 'Export', mode: 'save', accept: ['pdf'], suggestedName: 'Poster.pdf' })
      await settle()
      await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="kit-file-picker-import"]')!.click())
      const { files } = await choosing as { files: { handle: string }[] }
      const handle = files[0].handle
      const bytes = encode('PDF bytes')
      await session.serve('files/write', { handle, bytes, offset: 0, final: true })
      expect(write).toHaveBeenCalledWith('chosen-1', new Uint8Array(bytes), true)
      await expect(session.serve('files/reveal', { handle })).resolves.toEqual({ revealed: true })
      expect(reveal).toHaveBeenCalledWith('chosen-1')
      reveal.mockResolvedValueOnce(false)
      await expect(session.serve('files/reveal', { handle })).resolves.toEqual({ revealed: false })
    } finally {
      await session.end()
      await act(async () => root!.unmount())
      root = null
    }
    expect(forget).toHaveBeenCalledWith(['chosen-1'])
  })

  it('opens the frame with the signed-in comment author and configured name', async () => {
    localStorage.setItem(PORTAL_ACCOUNT_STORAGE_KEY, JSON.stringify({ access_token: 'test', user_id: 42, user_email: 'river@example.test', expires_at: Date.now() + 60000 }))
    window.kitionDesktop = { LocalDisplayName: async () => 'River Lee' }
    await mount()
    expect(options().document.comments).toEqual({ me: 'user:42', name: 'River Lee', canComment: true })
  })

  it('keeps the local comment author when the person changes their display name', async () => {
    const status = { installation_id: 'test-install', official_build: false, available: false, build_channel: 'community', state: 'unavailable', diagnostics: { code: '', title: '', message: '', detail: '', support_id: '', retryable: false, next_action: '' } }
    window.kitionDesktop = { BootstrapStatus: async () => status, LocalDisplayName: async () => 'River Lee' }
    const { kitCommentIdentity } = await import('@/services/documentComments')
    const first = await kitCommentIdentity(false)
    window.kitionDesktop.LocalDisplayName = async () => 'River Cook'
    expect((await kitCommentIdentity(false)).me).toBe(first.me)
    expect(first.name).toBe('River Lee')
    expect((await kitCommentIdentity(false)).name).toBe('River Cook')
    status.installation_id = 'other-install'
    expect((await kitCommentIdentity(false)).me).not.toBe(first.me)
  })

  it('asks before Save As, writes the given bytes and opens the chosen workspace file', async () => {
    await mount()
    const saveAs = options().handlers.services?.['file.saveAs']
    expect(saveAs).toBeTypeOf('function')
    const params = { name: 'Second.test', format: 'test', bytes: encode('current unsaved revision') }
    const cancelled = saveAs!(params)
    await settle()
    await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="kit-file-picker-cancel"]')!.click())
    expect(await cancelled).toEqual({ path: null })
    expect(writes).toEqual([])
    const open = vi.fn()
    window.addEventListener('kition:workspace:open-path', open)
    try {
      const saved = saveAs!(params)
      await settle()
      await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="kit-file-picker-confirm"]')!.click())
      expect(await saved).toEqual({ path: 'Shared/Second.test' })
      expect((await import('@/api/kits')).writeKitFile).toHaveBeenCalledWith('Shared/Second.test', new Uint8Array(params.bytes), {})
      await settle()
      expect(open.mock.calls[0][0].detail.path).toBe('Shared/Second.test')
    } finally {
      window.removeEventListener('kition:workspace:open-path', open)
    }
  })

  it("stores an untitled document's data with the file its first save made, before the tab becomes the file's", async () => {
    const { openUntitledDocument, UNTITLED_OPEN_EVENT, UNTITLED_SAVED_EVENT } = await import('./untitledDocuments')
    let id = ''
    window.addEventListener(UNTITLED_OPEN_EVENT, (event) => { id = (event as CustomEvent<{ id: string }>).detail.id }, { once: true })
    expect(openUntitledDocument({ bytes: new Uint8Array([1]), name: 'New.ktest' })).toBe(true)
    const tab = vi.fn()
    window.addEventListener(UNTITLED_SAVED_EVENT, tab)
    window.kitionDesktop = { WriteDocumentStore: vi.fn() } as never
    try {
      await mount({ path: 'New.ktest', untitled: { id } })
      const saved = opened[0].write({ path: 'New.ktest', bytes: new ArrayBuffer(1), mode: 'save' })
      await settle()
      await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="kit-file-picker-confirm"]')!.click())
      const { path } = await saved
      expect(writes.map((write) => write.path)).toEqual([path])
      await settle()
      expect(tab).not.toHaveBeenCalled()
      await lastHandlers().kdmStateWrite!({ path: 'New.ktest', snapshot: encode('x'), blobs: new ArrayBuffer(0), fileStamp: 'v1', version: new ArrayBuffer(0) })
      expect(stateWrites).toEqual([path])
      await settle()
      expect(tab.mock.calls.map(([event]) => (event as CustomEvent).detail)).toEqual([{ id, path }])
    } finally {
      window.removeEventListener(UNTITLED_SAVED_EVENT, tab)
      delete (window as { kitionDesktop?: unknown }).kitionDesktop
    }
  })

  it('opens a file from outside the workspace at its version on disk, and saves over no version another app wrote', async () => {
    const { forgetUntitledDocument, openExternalDocument } = await import('./untitledDocuments')
    const disk = { text: 'on disk', version: 'v1' }
    window.kitionDesktop = {
      StampExternalFile: async () => disk.version,
      ReadExternalFile: async () => encode(disk.text),
      WriteExternalFile: async (_token, bytes, expected) => {
        if (expected !== disk.version) throw new Error('WORKSPACE_SAVE_CONFLICT')
        Object.assign(disk, { text: new TextDecoder().decode(bytes), version: 'v2' })
        return disk.version
      },
    }
    const { id } = openExternalDocument({ token: 'outside', name: 'Room.ktest', bytes: encode('as first read') })
    const save = (text: string, expected: string) => opened[0]!.write({ path: 'Room.ktest', bytes: encode(text), mode: 'save', expected })
    try {
      await mount({ path: 'Room.ktest', untitled: { id } })
      const options = vi.mocked(mountKit).mock.calls.at(-1)?.[1] as unknown as FakeOptions
      expect([new TextDecoder().decode(options.document.bytes), options.document.version]).toEqual(['on disk', 'v1'])
      expect(await save('mine', 'v1')).toEqual({ path: 'Room.ktest', version: 'v2' })
      // Another app writes the file: the editor sees another version, a reload reads it, and a save is refused.
      Object.assign(disk, { text: 'theirs', version: 'v3' })
      expect(await opened[0]!.stamp({ path: 'Room.ktest' })).toEqual({ version: 'v3' })
      expect(new TextDecoder().decode((await opened[0]!.read({ path: 'Room.ktest' })).bytes)).toBe('theirs')
      await expect(save('mine again', 'v2')).rejects.toThrow()
      expect(disk.text).toBe('theirs')
    } finally {
      delete window.kitionDesktop
      forgetUntitledDocument(id)
    }
  })

  // Case issue-encrypted-save-keeps-a-plain-copy.
  it('says of a save outside the workspace that it gives the file its password', async () => {
    const { forgetUntitledDocument, openExternalDocument } = await import('./untitledDocuments')
    const told: unknown[] = []
    window.kitionDesktop = {
      StampExternalFile: async () => 'v1',
      ReadExternalFile: async () => encode('on disk'),
      WriteExternalFile: async (_token, _bytes, _expected, protects) => (told.push(protects), 'v1'),
    }
    const { id } = openExternalDocument({ token: 'outside', name: 'Room.ktest', bytes: encode('on disk') })
    try {
      await mount({ path: 'Room.ktest', untitled: { id } })
      const save = { path: 'Room.ktest', bytes: encode('encrypted'), mode: 'save' as const, expected: 'v1' }
      await opened[0]!.write(Object.assign({ protects: true }, save))
      await opened[0]!.write(save)
      expect(told).toEqual([true, false])
    } finally {
      delete window.kitionDesktop
      forgetUntitledDocument(id)
    }
  })

  it('refuses to say whether a file is beside a document outside the workspace, where it does not look', async () => {
    const { forgetUntitledDocument, openExternalDocument } = await import('./untitledDocuments')
    const { id } = openExternalDocument({ token: 'outside', name: 'Room.ktest', bytes: encode('as first read') })
    try {
      await mount({ path: 'Room.ktest', untitled: { id } })
      const describeFile = (path: string) => lastHandlers().describe!({ path })
      await expect(describeFile('Gone.ktest')).rejects.toMatchObject({ data: { reason: 'not-allowed' } })
      // Files the person chose in the workspace: one is there, and one is gone, which is still a file of its kit.
      const kit = { name: 'test', title: 'Test' }
      await expect(describeFile('Clips/Intro.ktest')).resolves.toEqual({ exists: true, kit })
      await expect(describeFile('Shared/Gone.ktest')).resolves.toEqual({ exists: false, kit })
    } finally {
      forgetUntitledDocument(id)
    }
  })

  it("stores an untitled document's data over the data the file it replaces had, not over data stored since", async () => {
    const { openUntitledDocument, UNTITLED_OPEN_EVENT } = await import('./untitledDocuments')
    let id = ''
    window.addEventListener(UNTITLED_OPEN_EVENT, (event) => { id = (event as CustomEvent<{ id: string }>).detail.id }, { once: true })
    openUntitledDocument({ bytes: new Uint8Array([1]), name: 'Taken.ktest' })
    window.kitionDesktop = { WriteDocumentStore: vi.fn() } as never
    existing.add('Taken.ktest')
    try {
      await mount({ path: 'Taken.ktest', untitled: { id } })
      const saved = opened[0].write({ path: 'Taken.ktest', bytes: new ArrayBuffer(1), mode: 'save' })
      await settle()
      await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="kit-file-picker-confirm"]')!.click())
      expect((await saved).path).toBe('Taken.ktest')
      expect(writes).toEqual([{ path: 'Taken.ktest', document: 'Taken.ktest' }])
      await lastHandlers().kdmStateWrite!({ path: 'Taken.ktest', snapshot: encode('x'), blobs: new ArrayBuffer(0), fileStamp: 'v1', version: new ArrayBuffer(0) })
      expect(stateWrites).toEqual(['Taken.ktest'])
      expect(stateWritesOver).toEqual([{ fileId: 'Taken.ktest', generation: 4 }])
    } finally {
      existing.delete('Taken.ktest')
      delete (window as { kitionDesktop?: unknown }).kitionDesktop
    }
  })

  it('saves an untitled document over no file that is open with unsaved edits, and says why', async () => {
    const { openUntitledDocument, UNTITLED_OPEN_EVENT, UNTITLED_SAVED_EVENT } = await import('./untitledDocuments')
    let id = ''
    window.addEventListener(UNTITLED_OPEN_EVENT, (event) => { id = (event as CustomEvent<{ id: string }>).detail.id }, { once: true })
    openUntitledDocument({ bytes: new Uint8Array([1]), name: 'Taken.ktest' })
    // The tabs that became a file's: another test's document may still be on its way.
    const tabs: string[] = []
    const tab = (event: Event) => void tabs.push((event as CustomEvent<{ id: string }>).detail.id)
    window.addEventListener(UNTITLED_SAVED_EVENT, tab)
    window.kitionDesktop = { WriteDocumentStore: vi.fn() } as never
    existing.add('Taken.ktest')
    openUnsaved.add('Taken.ktest')
    try {
      await mount({ path: 'Taken.ktest', untitled: { id } })
      const save = async () => {
        const saved = opened[0].write({ path: 'Taken.ktest', bytes: new ArrayBuffer(1), mode: 'save' }).then(({ path }) => path, (error: Error) => error.message)
        await settle()
        await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="kit-file-picker-confirm"]')!.click())
        return saved
      }
      expect(await save()).toBe('The chosen file is open with unsaved edits. Save or close it first.')
      expect(writes).toEqual([])
      await settle()
      expect(tabs).not.toContain(id)
      // Its edits saved or let go, the same choice replaces it.
      openUnsaved.clear()
      expect(await save()).toBe('Taken.ktest')
      expect(writes).toEqual([{ path: 'Taken.ktest', document: 'Taken.ktest' }])
    } finally {
      window.removeEventListener(UNTITLED_SAVED_EVENT, tab)
      openUnsaved.clear()
      existing.delete('Taken.ktest')
      delete (window as { kitionDesktop?: unknown }).kitionDesktop
    }
  })

  it("asks before a new document replaces a file its workspace listing does not show, and says when that file changed since", async () => {
    const { openUntitledDocument, UNTITLED_OPEN_EVENT } = await import('./untitledDocuments')
    let id = ''
    window.addEventListener(UNTITLED_OPEN_EVENT, (event) => { id = (event as CustomEvent<{ id: string }>).detail.id }, { once: true })
    openUntitledDocument({ bytes: new Uint8Array([1]), name: 'taken.ktest' })
    // `Taken.ktest` where names have no case, or a file made since the listing: the file system finds one.
    existing.add('taken.ktest')
    const stamp = Object.getOwnPropertyDescriptor(fileState, 'stamp')!
    try {
      await mount({ path: 'taken.ktest', untitled: { id } })
      const saved = opened[0].write({ path: 'taken.ktest', bytes: new ArrayBuffer(1), mode: 'save' }).then(({ path }) => path, (error: Error) => error.message)
      await settle()
      expect(document.querySelector('[data-testid="kit-file-picker-replaces"]')?.textContent).toContain('taken.ktest')
      let version = 2
      Object.defineProperty(fileState, 'stamp', { configurable: true, get: () => `v${version++}` })
      await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="kit-file-picker-confirm"]')!.click())
      expect(await saved).toBe('The chosen file changed after you chose it, so it was not replaced. Save again to replace it as it is now.')
      expect(writes).toEqual([])
    } finally {
      Object.defineProperty(fileState, 'stamp', stamp)
      existing.delete('taken.ktest')
    }
  })

  it('asks again before a new document replaces a file that was saved while the question was open', async () => {
    const { openUntitledDocument, UNTITLED_OPEN_EVENT } = await import('./untitledDocuments')
    let id = ''
    window.addEventListener(UNTITLED_OPEN_EVENT, (event) => { id = (event as CustomEvent<{ id: string }>).detail.id }, { once: true })
    openUntitledDocument({ bytes: new Uint8Array([1]), name: 'Asked.ktest' })
    existing.add('Asked.ktest')
    try {
      await mount({ path: 'Asked.ktest', untitled: { id } })
      const save = async (meanwhile?: () => void) => {
        const saved = opened[0].write({ path: 'Asked.ktest', bytes: new ArrayBuffer(1), mode: 'save' }).then(({ path }) => path, (error: Error) => error.message)
        await settle()
        expect(document.querySelector('[data-testid="kit-file-picker-replaces"]')?.textContent).toContain('Asked.ktest')
        meanwhile?.()
        await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="kit-file-picker-confirm"]')!.click())
        return saved
      }
      // Its other tab saves it while the person reads the question.
      expect(await save(() => { fileState.stamp = 'v2' })).toContain('Save again to replace it as it is now.')
      expect(writes).toEqual([])
      expect(await save()).toBe('Asked.ktest')
      expect(writes.map((write) => write.document)).toEqual(['Asked.ktest'])
    } finally {
      fileState.stamp = 'v1'
      existing.delete('Asked.ktest')
    }
  })

  it('never saves a new document over the file in a folder when the person chose the one with a backslash in its name', async () => {
    const { forgetUntitledDocument, openUntitledDocument, UNTITLED_OPEN_EVENT } = await import('./untitledDocuments')
    let id = ''
    window.addEventListener(UNTITLED_OPEN_EVENT, (event) => { id = (event as CustomEvent<{ id: string }>).detail.id }, { once: true })
    openUntitledDocument({ bytes: new Uint8Array([1]), name: 'Shop.ktest' })
    const files = ['Art/Shop.ktest', 'Art\\Shop.ktest']
    files.forEach((path) => existing.add(path))
    window.kitionDesktop = { ChooseKitFiles: async () => ({ canceled: false, chosen: [{ workspace: 'Art\\Shop.ktest' }] }) }
    try {
      await mount({ path: 'Shop.ktest', untitled: { id } })
      const saved = opened[0].write({ path: 'Shop.ktest', bytes: new ArrayBuffer(1), mode: 'save' }).then(() => 'saved', () => 'not saved')
      await settle()
      await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="kit-file-picker-import"]')!.click())
      await settle()
      expect(writes).toEqual([])
      // The picker is still there, and says why.
      expect(document.querySelector('[data-testid="kit-file-picker-space"]')?.textContent).toContain('backslash')
      await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="kit-file-picker-cancel"]')!.click())
      expect(await saved).toBe('not saved')
    } finally {
      files.forEach((path) => existing.delete(path))
      forgetUntitledDocument(id)
    }
  })

  it('saves a new document where the person put it outside the workspace, from then on without asking', async () => {
    const { forgetUntitledDocument, openExternalDocument, openUntitledDocument, untitledHasEdits, UNTITLED_OPEN_EVENT } = await import('./untitledDocuments')
    const tabs: Array<{ id: string; title?: string }> = []
    const tab = (event: Event) => void tabs.push((event as CustomEvent<{ id: string; title?: string }>).detail)
    window.addEventListener(UNTITLED_OPEN_EVENT, tab)
    const disk: string[] = []
    const text = (bytes: Uint8Array) => new TextDecoder().decode(bytes)
    const choose = vi.fn(async () => ({ canceled: false, chosen: [{ token: 'place-1', name: 'My shop.ktest' }] }))
    window.kitionDesktop = {
      ChooseKitFiles: choose,
      WriteChosenFile: async (token, bytes, keep) => { disk.push(`${token} ${text(bytes)} ${keep}`); return true },
      KeepWrittenFile: async () => ({ external: 'file-1', version: 'v1' }),
      WriteExternalFile: async (token, bytes, expected) => { disk.push(`${token} ${text(bytes)} over ${expected}`); return 'v2' },
      ForgetExternalFile: async () => {},
    }
    openUntitledDocument({ bytes: new Uint8Array(encode('made')), name: 'Shop.ktest' })
    const { id } = tabs[0]!
    try {
      await mount({ path: 'Shop.ktest', untitled: { id } })
      expect(untitledHasEdits(id)).toBe(true)
      const saved = opened[0].write({ path: 'Shop.ktest', bytes: encode('first'), mode: 'save' })
      await settle()
      await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="kit-file-picker-import"]')!.click())
      expect(await saved).toEqual({ path: 'Shop.ktest', version: 'v1' })
      expect(tabs.at(-1)).toMatchObject({ id, title: 'My shop.ktest' })
      // Its edits are saved: its tab closes without a question, and the next save goes to the same file.
      expect(untitledHasEdits(id)).toBe(false)
      expect(await opened[0].write({ path: 'Shop.ktest', bytes: encode('second'), mode: 'save', expected: 'v1' })).toEqual({ path: 'Shop.ktest', version: 'v2' })
      expect(disk).toEqual(['place-1 first true', 'file-1 second over v1'])
      expect(choose).toHaveBeenCalledTimes(1)
      // Opened from the system meanwhile, it is this tab.
      expect(openExternalDocument({ token: 'file-1', name: 'My shop.ktest', bytes: encode('second') }).id).toBe(id)
    } finally {
      window.removeEventListener(UNTITLED_OPEN_EVENT, tab)
      forgetUntitledDocument(id)
    }
  })

  it('writes a new document over no file the person was not asked about', async () => {
    const { openUntitledDocument, UNTITLED_OPEN_EVENT } = await import('./untitledDocuments')
    const { writeKitFile } = await import('@/api/kits')
    let id = ''
    window.addEventListener(UNTITLED_OPEN_EVENT, (event) => { id = (event as CustomEvent<{ id: string }>).detail.id }, { once: true })
    openUntitledDocument({ bytes: new Uint8Array([1]), name: 'Late.ktest' })
    try {
      await mount({ path: 'Late.ktest', untitled: { id } })
      const saved = opened[0].write({ path: 'Late.ktest', bytes: new ArrayBuffer(1), mode: 'save' }).then(({ path }) => path, (error: Error) => error.message)
      await settle()
      expect(document.querySelector('[data-testid="kit-file-picker-replaces"]')).toBeNull()
      // Another program makes a file of that name while the picker is open; the runtime writes a new file over none.
      existing.add('Late.ktest')
      vi.mocked(writeKitFile).mockImplementationOnce(async (path, _bytes, options) => {
        if (!options?.document) throw new Error(`\`${path}\` exists; a new file never replaces one`)
        writes.push({ path, ...options })
      })
      await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="kit-file-picker-confirm"]')!.click())
      expect(await saved).toBe('A file with this name is already there, and it was not replaced. Your changes are kept; save again to choose another name, or to replace that file.')
      expect(writes).toEqual([])
    } finally {
      existing.delete('Late.ktest')
    }
  })

  it("stores a Save As's data over the data the file it replaces had, not over data stored since", async () => {
    window.kitionDesktop = { WriteDocumentStore: vi.fn() } as never
    kitDoes.save = async (kit) => {
      await kit.write({ path: PATH, bytes: new ArrayBuffer(1), mode: 'save' })
      await lastHandlers().kdmStateWrite!({ path: PATH, snapshot: encode('x'), blobs: new ArrayBuffer(0), fileStamp: 'v1', version: new ArrayBuffer(0) })
      return { saved: true }
    }
    try {
      await mount()
      window.dispatchEvent(new Event('kition:workspace:save-as'))
      await settle()
      const name = document.querySelector<HTMLInputElement>('[data-testid="kit-file-picker-name"]')!
      await act(async () => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(name, 'Kit.test')
        name.dispatchEvent(new Event('input', { bubbles: true }))
      })
      expect(document.querySelector('[data-testid="kit-file-picker-replaces"]')).not.toBeNull()
      await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="kit-file-picker-confirm"]')!.click())
      await settle()
      expect(writes).toEqual([{ path: 'Shared/Kit.test', document: 'Shared/Kit.test' }])
      expect(stateWrites).toEqual(['Shared/Kit.test'])
      expect(stateWritesOver).toEqual([{ fileId: 'Shared/Kit.test', generation: 4 }])
    } finally {
      kitDoes.save = kitDoes.defaults.save
      delete (window as { kitionDesktop?: unknown }).kitionDesktop
    }
  })

  it('asks before Save As from the Desktop File menu without a kit service request', async () => {
    await mount()
    window.dispatchEvent(new Event('kition:workspace:save-as'))
    await settle()
    expect(document.querySelector('[data-testid="kit-file-picker"]')?.getAttribute('data-mode')).toBe('save')
    await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="kit-file-picker-cancel"]')!.click())
    expect(writes).toEqual([])
  })

  it('gives the frame Mod+P and prints its PDF in the system dialog', async () => {
    const print = vi.fn().mockResolvedValue(false)
    window.kitionDesktop = { PrintPdf: print }
    await mount()
    const files = options().files!
    expect(filesCapabilities(files)).toContain('print')
    const session = openFileSession({ ...files, gesture: () => true })
    try {
      const pdf = encode('%PDF-1.7')
      await expect(session.serve('files/print', { bytes: pdf, mime: 'application/pdf', title: 'Poster' })).resolves.toEqual({ printed: false })
      expect(print).toHaveBeenCalledWith(new Uint8Array(pdf), 'Poster')
      expect(options().shortcuts).not.toContain('Cmd+P')
    } finally {
      await session.end()
    }
  })
})

describe('KitFrame and Getting Started', () => {
  type Changed = (next: { dirty: boolean; revision: number; by: 'agent' | 'person' }) => void
  const changed = () => lastHandlers().changed as unknown as Changed
  const editor = () => bridgeEditors.at(-1)!

  beforeEach(() => {
    checkedOff.length = 0
    bridgeEditors.length = 0
    kitDoes.run = kitDoes.defaults.run
    kitDoes.save = kitDoes.defaults.save
    checkpointing.does = null
  })

  it('checks off "edit and save" when the person\'s edit is saved, and nothing for a save with nothing unsaved', async () => {
    await mount()
    await opened[0].write({ path: PATH, bytes: encode('same'), mode: 'save' })
    expect(checkedOff).toEqual([])
    changed()({ dirty: true, revision: 1, by: 'person' })
    await opened[0].write({ path: PATH, bytes: encode('mine'), mode: 'save' })
    expect(checkedOff).toEqual(['editAndSave'])
  })

  it("checks off nothing when the kit's autosave saves the agent's edit", async () => {
    await mount()
    changed()({ dirty: true, revision: 1, by: 'agent' })
    await opened[0].write({ path: PATH, bytes: encode('agent'), mode: 'save' })
    expect(checkedOff).toEqual([])
  })

  it("checks off nothing for an agent's run that saves, also when the kit reports its edit only after the save", async () => {
    await mount()
    kitDoes.run = async (kit, save) => {
      changed()({ dirty: true, revision: 2, by: 'agent' })
      if (save) await (kit as Opened).write({ path: PATH, bytes: encode('agent'), mode: 'save' })
      return { completed: [], saved: save }
    }
    await editor().run([{ command: 'text.setSize' }], true)
    expect(checkedOff).toEqual([])

    // The person's unsaved edit, saved by the agent's run before the kit tells of the agent's edit.
    changed()({ dirty: true, revision: 3, by: 'person' })
    kitDoes.run = async (kit, save) => {
      if (save) await (kit as Opened).write({ path: PATH, bytes: encode('both'), mode: 'save' })
      changed()({ dirty: false, revision: 4, by: 'agent' })
      return { completed: [], saved: save }
    }
    await editor().run([{ command: 'text.setSize' }], true)
    expect(checkedOff).toEqual([])
  })

  it("counts the person's save made while an agent's save runs, once the agent's save has written", async () => {
    await mount()
    let finish = () => {}
    kitDoes.run = async (kit, save) => {
      changed()({ dirty: true, revision: 2, by: 'agent' })
      if (save) await (kit as Opened).write({ path: PATH, bytes: encode('agent'), mode: 'save' })
      changed()({ dirty: false, revision: 3, by: 'agent' })
      await new Promise<void>((resolve) => { finish = resolve })
      return { completed: [], saved: save }
    }
    const running = editor().run([{ command: 'text.setSize' }], true)
    await settle()
    // The person edits and saves while the agent's run has not ended.
    changed()({ dirty: true, revision: 4, by: 'person' })
    await opened[0].write({ path: PATH, bytes: encode('mine'), mode: 'save' })
    finish()
    await running
    expect(checkedOff).toEqual(['editAndSave'])
  })

  it("counts the person's save made while the checkpoint before an agent's write looks for the newest checkpoint", async () => {
    await mount()
    let found = () => {}
    // The newest checkpoint holds the document as it is: no checkpoint save follows the lookup.
    checkpointing.does = () => new Promise<void>((resolve) => { found = resolve })
    const checkpoint = editor().beforeAgentWrite!()
    await settle()
    changed()({ dirty: true, revision: 1, by: 'person' })
    await opened[0].write({ path: PATH, bytes: encode('mine'), mode: 'save' })
    found()
    await checkpoint
    expect(checkedOff).toEqual(['editAndSave'])
  })

  it("counts nothing for the checkpoint's own save before an agent's write", async () => {
    await mount()
    checkpointing.does = async (save) => void (await save())
    changed()({ dirty: true, revision: 1, by: 'person' })
    await editor().beforeAgentWrite!()
    expect(checkedOff).toEqual([])
  })

  it("counts the person's Save in the close and quit dialogs as theirs, and an agent's batch that saves as the agent's", async () => {
    await mount()
    changed()({ dirty: true, revision: 1, by: 'person' })
    await expect(editor().save!('agent')).resolves.toBe(true)
    expect(checkedOff).toEqual([])
    await expect(editor().save!('person')).resolves.toBe(true)
    expect(checkedOff).toEqual(['editAndSave'])
  })
})

describe('a document whose comments another writer changed (document-data standard D18, UI-R9)', () => {
  const kdmState = { path: PATH, snapshot: encode('x'), blobs: new ArrayBuffer(0), fileStamp: 'v1', version: new ArrayBuffer(0) }
  const notice = () => container.querySelector('[data-testid="data-conflict"]')
  const refusedSave = async () => {
    await act(async () => {
      await expect(lastHandlers().kdmStateWrite!(kdmState)).rejects.toMatchObject({ data: { reason: 'conflict' } })
    })
  }

  it('tells the person until the document is opened again, and takes the comments as not saved', async () => {
    await mount()
    expect(notice()).toBeNull()
    const editor = bridgeEditors.at(-1)!
    expect(editor.dirty()).toBe(false)
    history.conflict = true
    await refusedSave()
    expect(notice()?.getAttribute('role')).toBe('alert')
    // Closing the tab asks, and Save, which the store refuses again, keeps it.
    expect(editor.dirty()).toBe(true)
    await act(async () => expect(await editor.save!('person')).toBe(false))
    expect(notice()).not.toBeNull()

    history.conflict = false
    const before = opened.length
    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="data-conflict-reload"]')!.click())
    await settle()
    expect(opened).toHaveLength(before + 1)
    expect(notice()).toBeNull()
    expect(bridgeEditors.at(-1)!.dirty()).toBe(false)
  })

  it('leaves it to a kit that tells the person itself', async () => {
    kitLists.capabilities = ['kdm-state', 'data-conflict']
    await mount()
    history.conflict = true
    await refusedSave()
    expect(notice()).toBeNull()
    expect(bridgeEditors.at(-1)!.dirty()).toBe(false)
  })
})

// Case: regressions/issue-bridge-editor-capabilities.
describe('what the runtime hears of an open editor', () => {
  beforeEach(() => {
    bridgeEditors.length = 0
  })

  it("is the kit's own list of capabilities, with the reads they stand for", async () => {
    kitLists.capabilities = ['kdm-state', 'context', 'changes']
    await mount()
    expect(bridgeEditors.at(-1)!.capabilities).toEqual(['kdm-state', 'context', 'changes'])
    expect(bridgeEditors.at(-1)!.follow).toBeDefined()
  })

  it('offers no reads a kit does not list', async () => {
    await mount()
    expect(bridgeEditors.at(-1)!.capabilities).toEqual(['kdm-state'])
    expect(bridgeEditors.at(-1)!.follow).toBeUndefined()
  })
})
