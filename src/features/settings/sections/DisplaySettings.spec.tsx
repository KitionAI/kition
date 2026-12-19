import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/services/desktopSettings', async () => {
  const actual: any = await vi.importActual('@/services/desktopSettings')
  return {
    ...actual,
    loadDesktopSettings: vi.fn(async () => actual.createDefaultDesktopSettings()),
    saveDesktopSettings: vi.fn(async (settings: any) => settings),
    applyDesktopAppearance: vi.fn(),
    applyDesktopDisplay: vi.fn(),
  }
})

import { DISPLAY_SAVE_DELAY_MS, DisplaySettings } from './DisplaySettings'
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
    root.render(createElement(DisplaySettings))
  })
  await flush()
}

function button(name: string): HTMLButtonElement {
  const found = Array.from(container.querySelectorAll('button')).find((item) => item.textContent?.trim() === name)
  if (!found) throw new Error(`no button "${name}"`)
  return found as HTMLButtonElement
}

function setRange(value: number) {
  const input = container.querySelector('input[type="range"]') as HTMLInputElement
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!
  setter.call(input, String(value))
  input.dispatchEvent(new Event('input', { bubbles: true }))
}

describe('DisplaySettings', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })

  afterEach(async () => {
    vi.useRealTimers()
    await act(async () => { root?.unmount() })
    root = null
    container?.remove()
  })

  it('has no Save or Cancel button, only Restore defaults', async () => {
    await mount()
    const labels = Array.from(container.querySelectorAll('button')).map((item) => item.textContent?.trim())
    expect(labels).not.toContain('Save')
    expect(labels).not.toContain('Cancel')
    expect(labels).toContain('Restore defaults')
  })

  it('saves a theme change at once', async () => {
    await mount()
    await act(async () => { button('Dark').click() })
    await flush()
    expect(desktopSettings.applyDesktopAppearance).toHaveBeenCalledWith('dark')
    expect(save).toHaveBeenCalledTimes(1)
    expect(save.mock.calls[0][0].general.theme).toBe('dark')
    expect(container.querySelector('[data-testid="settings-saved"]')).not.toBeNull()
  })

  it('saves a density change at once, keeping the theme chosen before', async () => {
    await mount()
    await act(async () => { button('Dark').click() })
    await act(async () => { button('Compact').click() })
    await flush()
    const last = save.mock.calls.at(-1)![0]
    expect(last.display.density).toBe('compact')
    expect(last.general.theme).toBe('dark')
  })

  it('saves a dragged slider once, with its last value', async () => {
    await mount()
    vi.useFakeTimers()
    await act(async () => {
      setRange(1.1)
      setRange(1.2)
      setRange(1.25)
    })
    expect(desktopSettings.applyDesktopDisplay).toHaveBeenLastCalledWith(expect.objectContaining({ zoomLevel: 1.25 }))
    expect(save).not.toHaveBeenCalled()
    await act(async () => { vi.advanceTimersByTime(DISPLAY_SAVE_DELAY_MS) })
    vi.useRealTimers()
    await flush()
    expect(save).toHaveBeenCalledTimes(1)
    expect(save.mock.calls[0][0].display.zoomLevel).toBe(1.25)
  })

  it('saves a pending slider change when the pane closes', async () => {
    await mount()
    vi.useFakeTimers()
    await act(async () => { setRange(1.3) })
    expect(save).not.toHaveBeenCalled()
    await act(async () => { root?.unmount() })
    root = null
    vi.useRealTimers()
    await flush()
    expect(save).toHaveBeenCalledTimes(1)
    expect(save.mock.calls[0][0].display.zoomLevel).toBe(1.3)
  })

  it('shows the error when a save fails', async () => {
    await mount()
    save.mockRejectedValueOnce(new Error('disk full'))
    await act(async () => { button('Dark').click() })
    await flush()
    const themeRow = container.querySelector('[data-setting-key="general.theme"]')!
    expect(themeRow.querySelector('.settings-row-error')?.textContent).toBe('disk full')
    expect(button('Dark').getAttribute('aria-pressed')).toBe('false')
  })
})
