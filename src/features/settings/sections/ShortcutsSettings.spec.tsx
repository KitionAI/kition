import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/services/desktopSettings', async () => {
  const actual: any = await vi.importActual('@/services/desktopSettings')
  return {
    ...actual,
    loadDesktopSettings: vi.fn(async () => actual.createDefaultDesktopSettings()),
    saveDesktopSettings: vi.fn(async (settings: any) => settings),
  }
})

import { ShortcutsSettings } from './ShortcutsSettings'
import * as desktopSettings from '@/services/desktopSettings'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const save = vi.mocked(desktopSettings.saveDesktopSettings)
let container: HTMLDivElement
let root: Root | null = null

async function flush() {
  await act(async () => {
    for (let i = 0; i < 5; i += 1) await Promise.resolve()
  })
}

async function mount() {
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(ShortcutsSettings))
  })
  await flush()
}

function row(id: string) {
  return container.querySelector<HTMLElement>(`[data-setting-key="shortcuts.${id}"]`)!
}

async function record(id: string, key: string, code: string, mods: Partial<Record<'metaKey' | 'ctrlKey' | 'shiftKey' | 'altKey', boolean>> = {}) {
  await act(async () => { container.querySelector<HTMLButtonElement>(`[data-testid="shortcut-change-${id}"]`)!.click() })
  const event = new KeyboardEvent('keydown', { key, code, bubbles: true, cancelable: true, ...mods })
  await act(async () => { window.dispatchEvent(event) })
  await flush()
  return event
}

describe('ShortcutsSettings', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })

  afterEach(async () => {
    await act(async () => { root?.unmount() })
    root = null
    container?.remove()
  })

  it('lists every changeable shortcut with its keys, and the fixed ones', async () => {
    await mount()
    for (const id of ['commandPalette', 'newDocument', 'openWorkspace', 'closeTab', 'help', 'toggleFullscreen', 'reloadWindow']) {
      expect(row(id)).not.toBeNull()
    }
    expect(container.textContent).toContain('Command palette in a document editor')
    expect(container.textContent).toContain('Settings')
  })

  it('records new keys, saves them at once, and offers Reset', async () => {
    await mount()
    const event = await record('closeTab', 'x', 'KeyX', { ctrlKey: true, shiftKey: true })
    expect(event.defaultPrevented).toBe(true)
    expect(save).toHaveBeenCalledTimes(1)
    expect(save.mock.calls[0][0].shortcuts).toEqual({ closeTab: 'Mod+Shift+X' })
    expect(row('closeTab').querySelector('.settings-row-reset')).not.toBeNull()

    await act(async () => { row('closeTab').querySelector<HTMLButtonElement>('.settings-row-reset')!.click() })
    await flush()
    expect(save.mock.calls.at(-1)![0].shortcuts).toEqual({})
    expect(row('closeTab').querySelector('.settings-row-reset')).toBeNull()
  })

  it('refuses keys another shortcut has, says which, and saves nothing', async () => {
    await mount()
    await record('closeTab', 'k', 'KeyK', { ctrlKey: true })
    expect(save).not.toHaveBeenCalled()
    expect(row('closeTab').querySelector('.settings-row-error')?.textContent).toContain('Command palette')
  })

  it('refuses keys the system owns and keys that would fire while typing', async () => {
    await mount()
    await record('help', 'c', 'KeyC', { metaKey: true })
    expect(row('help').querySelector('.settings-row-error')?.textContent).toMatch(/editing text/)
    await record('help', 'k', 'KeyK')
    expect(row('help').querySelector('.settings-row-error')?.textContent).toMatch(/while you type/)
    expect(save).not.toHaveBeenCalled()
  })

  it('cancels with Esc and keeps the key from reaching anything else', async () => {
    await mount()
    const other = vi.fn()
    window.addEventListener('keydown', other)
    const event = await record('closeTab', 'Escape', 'Escape')
    window.removeEventListener('keydown', other)
    expect(other).not.toHaveBeenCalled()
    expect(event.defaultPrevented).toBe(true)
    expect(save).not.toHaveBeenCalled()
    expect(container.querySelector('[data-testid="shortcut-change-closeTab"]')?.getAttribute('aria-pressed')).toBe('false')
  })
})
