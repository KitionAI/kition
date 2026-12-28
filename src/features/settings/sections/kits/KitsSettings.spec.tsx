import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { ConfirmProvider } from '@kition/tessera/ui'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { KitsProgram, KitsPrograms, KitsSharedFile } from '@/api/kits'

const api = vi.hoisted(() => ({
  kitPrograms: vi.fn(),
  installKitProgram: vi.fn(),
  removeKitProgram: vi.fn(),
  kitProgramCommands: vi.fn(),
  sharedKitFiles: vi.fn(),
  cleanSharedKitFiles: vi.fn(),
}))
const kitCommands = vi.hoisted(() => vi.fn())
const openRuntimePath = vi.hoisted(() => vi.fn())
vi.mock('@/api/kits', () => api)
vi.mock('@/features/kits/public', () => ({ kitCommands }))
vi.mock('@/services/desktop', () => ({ isDesktopRuntime: () => true, openRuntimePath }))

import { installKitCatalog, type KitManifest } from '@/lib/kitCatalog'
import { SettingsShellContext } from '@/features/settings/ui/settingsShell'
import { expectMatchesContract } from '@/test/contracts'
import { KitsSettings } from './KitsSettings'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const MB = 1024 * 1024

function manifest(name: string, title: string, extensions: string[], views: string[] = []): KitManifest {
  return {
    id: `kit.${name}`,
    name: title,
    engine: { module: 'kit', class: 'Kit' },
    formats: [{ id: name, extensions }, { id: `${name}-view`, extensions: views, role: 'view' }],
  }
}

function program(kit: string, more: Partial<KitsProgram> = {}): KitsProgram {
  return { kit, wanted: '0.2.1', inUse: null, pinned: false, size: 0, downloadSize: 7 * MB, state: 'absent', ...more }
}

function programs(...kits: KitsProgram[]): KitsPrograms {
  const answer = { folder: '/home/me/.kition', kits, storage: { kits: 20 * MB, resources: 5 * MB, unused: 0 } }
  expectMatchesContract(answer, 'kits', 'programs')
  return answer
}

const ready = (kit: string) => program(kit, { state: 'ready', inUse: '0.2.1', size: 21 * MB })

let container: HTMLDivElement
let root: Root | null = null
let back: (() => void) | null = null

async function settle() {
  await act(async () => {
    for (let i = 0; i < 8; i += 1) await Promise.resolve()
  })
}

async function mount(state: KitsPrograms) {
  api.kitPrograms.mockResolvedValue(state)
  await mountWith()
}

async function mountWith() {
  container = document.createElement('div')
  document.body.appendChild(container)
  const shell = { setUnsavedSecret: () => {}, setBack: (next: (() => void) | null) => { back = next } }
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(ConfirmProvider, null, createElement(SettingsShellContext.Provider, { value: shell }, createElement(KitsSettings))))
  })
  await settle()
}

const find = <T extends HTMLElement = HTMLElement>(testId: string, within: ParentNode = document) => within.querySelector<T>(`[data-testid="${testId}"]`)!
const row = (kit: string) => container.querySelector<HTMLElement>(`[data-testid="kit-row"][data-kit="${kit}"]`)!

async function press(element: HTMLElement) {
  await act(async () => { element.click() })
  await settle()
}

async function type(testId: string, text: string) {
  const input = find<HTMLInputElement>(testId)
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(input, text)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

beforeEach(() => {
  vi.clearAllMocks()
  back = null
  installKitCatalog([manifest('alpha', 'Alpha', ['alp', 'txt'], ['pdf']), manifest('beta', 'Beta', ['bet']), manifest('gamma', 'Gamma', ['gam'])])
})

afterEach(async () => {
  vi.useRealTimers()
  await act(async () => { root?.unmount() })
  root = null
  container?.remove()
  document.body.innerHTML = ''
})

describe('Settings, Kits', () => {
  it('shows how every kit stands, with the one thing to do about it', async () => {
    await mount(programs(
      program('alpha'),
      program('beta', { state: 'outdated', inUse: '0.2.0', size: 20 * MB }),
      program('gamma', { downloadSize: null }),
    ))
    expect(row('alpha').textContent).toContain('.alp  .txt')
    expect(find('kit-program-state', row('alpha')).textContent).toBe('7.0 MB')
    expect(find('kit-install', row('alpha')).textContent).toBe('Download')
    expect(find('kit-remove', row('alpha'))).toBeNull()
    expect(find('kit-install', row('beta')).textContent).toBe('Update')
    expect(find('kit-remove', row('beta'))).not.toBeNull()
    expect(row('gamma').textContent).toContain('Not available for this computer')
    expect(find('kit-install', row('gamma'))).toBeNull()
    expect(container.textContent).toContain('/home/me/.kition')
    await press(find('kits-open-folder'))
    expect(openRuntimePath).toHaveBeenCalledWith('kits')
  })

  it('opens the folder before the first download and shows a failure until the next try', async () => {
    await mount({ ...programs(program('alpha')), storage: { kits: 0, resources: 0, unused: 0 } })
    openRuntimePath.mockRejectedValueOnce(new Error('cannot open')).mockResolvedValueOnce(undefined)
    await press(find('kits-open-folder'))
    expect(openRuntimePath).toHaveBeenCalledWith('kits')
    expect(container.querySelector('[role="alert"]')?.textContent).toContain('Failed to open folder')
    await press(find('kits-open-folder'))
    expect(openRuntimePath).toHaveBeenCalledTimes(2)
    expect(container.querySelector('[role="alert"]')).toBeNull()
  })

  it('downloads a program and follows it until it is here, then asks no more', async () => {
    vi.useFakeTimers()
    await mount(programs(program('alpha')))
    api.installKitProgram.mockResolvedValue(programs(program('alpha', { state: 'waiting' })))
    api.kitPrograms.mockResolvedValue(programs(program('alpha', { state: 'downloading', done: 2 * MB, total: 8 * MB })))
    await press(find('kit-install'))
    expect(api.installKitProgram).toHaveBeenCalledWith('alpha')
    expect(row('alpha').textContent).toContain('Waiting')

    await act(async () => { await vi.advanceTimersByTimeAsync(500) })
    const bar = row('alpha').querySelector('[role="progressbar"]')!
    expect(bar.getAttribute('aria-valuenow')).toBe('25')
    expect(row('alpha').textContent).toContain('2.0 MB / 8.0 MB')

    api.kitPrograms.mockResolvedValue(programs(ready('alpha')))
    await act(async () => { await vi.advanceTimersByTimeAsync(500) })
    expect(row('alpha').textContent).toContain('Downloaded · 21.0 MB')
    const asked = api.kitPrograms.mock.calls.length
    await act(async () => { await vi.advanceTimersByTimeAsync(5_000) })
    expect(api.kitPrograms).toHaveBeenCalledTimes(asked)
  })

  it('says why a download failed or a change was refused, on the row of the kit', async () => {
    await mount(programs(program('alpha', { state: 'failed', why: 'cannot reach the registry' }), ready('beta')))
    expect(row('alpha').querySelector('[role="alert"]')!.textContent).toContain('cannot reach the registry')
    expect(row('beta').querySelector('[role="alert"]')).toBeNull()
    api.installKitProgram.mockRejectedValue(new Error('the disk is full'))
    await press(find('kit-install', row('alpha')))
    expect(row('alpha').querySelector('[role="alert"]')!.textContent).toBe('the disk is full')
  })

  it('removes a program only once the person confirms', async () => {
    await mount(programs(ready('alpha')))
    api.removeKitProgram.mockResolvedValue(programs(program('alpha')))
    const button = (name: string) => [...find('kit-remove-confirm').querySelectorAll('button')].find((each) => each.textContent === name)!
    await press(find('kit-remove'))
    await press(button('Cancel'))
    expect(api.removeKitProgram).not.toHaveBeenCalled()
    await press(find('kit-remove'))
    await press(button('Remove'))
    expect(api.removeKitProgram).toHaveBeenCalledWith('alpha')
    expect(find('kit-install', row('alpha')).textContent).toBe('Download')
  })

  it('updates all that are older, and with none older downloads all that are missing', async () => {
    await mount(programs(program('alpha'), program('beta', { state: 'outdated', inUse: '0.2.0', size: MB }), ready('gamma')))
    expect(find('kits-install-all').textContent).toContain('Update all')
    api.installKitProgram.mockResolvedValue(programs(program('alpha'), ready('beta'), ready('gamma')))
    await press(find('kits-install-all'))
    expect(api.installKitProgram.mock.calls).toEqual([['beta']])
    expect(find('kits-install-all').textContent).toContain('Download all')
    api.installKitProgram.mockResolvedValue(programs(ready('alpha'), ready('beta'), ready('gamma')))
    await press(find('kits-install-all'))
    expect(api.installKitProgram).toHaveBeenLastCalledWith('alpha')
    expect(find('kits-install-all')).toBeNull()
  })

  it('finds a kit by its name or a file type', async () => {
    await mount(programs(program('alpha'), program('beta'), program('gamma')))
    await type('kits-filter', 'pdf')
    expect([...container.querySelectorAll('[data-testid="kit-row"]')].map((each) => each.getAttribute('data-kit'))).toEqual(['alpha'])
    await type('kits-filter', 'nothing')
    expect(container.textContent).toContain('Nothing matches.')
  })

  it('reads the state again when the window gets the focus', async () => {
    await mount(programs(program('alpha')))
    api.kitPrograms.mockResolvedValue(programs(ready('alpha')))
    await act(async () => { window.dispatchEvent(new Event('focus')) })
    await settle()
    expect(row('alpha').dataset.state).toBe('ready')
  })

  it('offers to read it again when it could not be read', async () => {
    api.kitPrograms.mockRejectedValue(new Error('offline'))
    await mountWith()
    expect(container.querySelector('[role="alert"]')!.textContent).toContain('Could not read what is on this computer.')
    api.kitPrograms.mockResolvedValue(programs(program('alpha')))
    await press(container.querySelector<HTMLButtonElement>('[role="alert"] button')!)
    expect(row('alpha')).not.toBeNull()
  })

  it('opens a kit to its formats and the commands its program offers, and goes back', async () => {
    const command = (id: string, description: string) => ({
      id, title: `Title of ${id}`, description, group: id.split('.')[0], mutates: true, enabled: true, menu: [], shortcut: null,
      paramsSchema: { type: 'object', required: ['text'], properties: { text: { type: 'string', description: 'What to write.' } } },
    })
    kitCommands.mockResolvedValue([command('text.insert', 'Writes text.'), command('file.export', 'Writes a file.'), command('page.add', 'Adds a page.')])
    const kept = { closed: ['file.*'], open: [] }
    expectMatchesContract(kept, 'kits', 'programCommands')
    api.kitProgramCommands.mockResolvedValue(kept)
    await mount(programs(ready('alpha')))
    await press(find('kit-open'))

    expect(find('kit-detail').textContent).toContain('.pdf')
    await vi.waitFor(async () => {
      await settle()
      expect(find('kit-detail').textContent).toContain('2 commands')
    })
    expect(find('kit-detail').textContent).not.toContain('file.export')
    await type('kit-command-filter', 'writes text')
    const found = container.querySelectorAll<HTMLElement>('[data-testid="kit-command"]')
    expect([...found].map((each) => each.dataset.command)).toEqual(['text.insert'])
    await press(found[0].querySelector('button')!)
    expect(found[0].textContent).toContain('Writes text.')
    expect(found[0].textContent).toContain('What to write.')
    expect(found[0].textContent).toContain('required')

    // Escape empties the search first; then the page's own way back is the list.
    const escape = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })
    await act(async () => { find('kit-command-filter').dispatchEvent(escape) })
    expect(escape.defaultPrevented).toBe(true)
    expect(find<HTMLInputElement>('kit-command-filter').value).toBe('')
    await act(async () => { back!() })
    expect(document.activeElement).toBe(find('kit-open', row('alpha')))
    expect(back).toBeNull()
  })

  it('lists the files the kits share, and removes those no kit uses once the person confirms', async () => {
    const file = (path: string | null, more: Partial<KitsSharedFile> = {}): KitsSharedFile => ({
      path, file: `fonts/${'a'.repeat(64)}.ttf`, size: 3 * MB, here: true, included: false, kits: ['alpha', 'beta'], license: 'OFL-1.1', ...more,
    })
    const files = [file('fonts/noto-serif/NotoSerif.ttf'), file(null, { kits: [], license: null })]
    expectMatchesContract({ files }, 'kits', 'sharedFiles')
    api.sharedKitFiles.mockResolvedValue(files)
    api.cleanSharedKitFiles.mockResolvedValue({ files: 1, bytes: 3 * MB })
    await mount(programs(ready('alpha')))
    await press(find('kits-view-files'))
    const resource = find('shared-resource')
    expect(resource.textContent).toContain('Noto Serif')
    expect(resource.textContent).toContain('1 file · 3.0 MB · OFL-1.1')
    expect(resource.textContent).toContain('Used by Alpha, Beta')
    expect(resource.textContent).toContain('Downloaded')

    api.sharedKitFiles.mockResolvedValue(files.slice(0, 1))
    await press(find('kits-clean'))
    expect(api.cleanSharedKitFiles).not.toHaveBeenCalled()
    await press([...find('kits-clean-confirm').querySelectorAll('button')].find((each) => each.textContent === 'Clean up')!)
    expect(api.cleanSharedKitFiles).toHaveBeenCalledTimes(1)
    expect(find('kits-clean')).toBeNull()
  })
})
