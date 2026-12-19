import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/services/desktopSettings', async () => {
  const actual: any = await vi.importActual('@/services/desktopSettings')
  return { ...actual, loadDesktopSettings: vi.fn(async () => actual.createDefaultDesktopSettings()) }
})

import { createDefaultDesktopSettings } from '@/services/desktopSettings'
import { useAppShortcut } from './useAppShortcut'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

let root: Root | null = null
let container: HTMLDivElement

function Probe({ onClose }: { onClose: () => void }) {
  useAppShortcut('closeTab', onClose)
  return null
}

function press(key: string, code: string, mods: Partial<Record<'metaKey' | 'ctrlKey' | 'shiftKey', boolean>> = {}, target: EventTarget = window) {
  const event = new KeyboardEvent('keydown', { key, code, bubbles: true, cancelable: true, ...mods })
  act(() => { target.dispatchEvent(event) })
  return event
}

afterEach(() => {
  act(() => root?.unmount())
  root = null
  container?.remove()
})

describe('useAppShortcut', () => {
  it('fires on the default combo, then on a changed one at once, without a restart', async () => {
    const onClose = vi.fn()
    container = document.createElement('div')
    document.body.appendChild(container)
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(Probe, { onClose }))
      for (let i = 0; i < 5; i += 1) await Promise.resolve()
    })

    expect(press('w', 'KeyW', { metaKey: true }).defaultPrevented).toBe(true)
    expect(onClose).toHaveBeenCalledTimes(1)

    const changed = { ...createDefaultDesktopSettings(), shortcuts: { closeTab: 'Mod+Shift+X' } }
    act(() => { window.dispatchEvent(new CustomEvent('desktop-settings-updated', { detail: changed })) })

    expect(press('w', 'KeyW', { metaKey: true }).defaultPrevented).toBe(false)
    expect(onClose).toHaveBeenCalledTimes(1)
    press('X', 'KeyX', { ctrlKey: true, shiftKey: true })
    expect(onClose).toHaveBeenCalledTimes(2)
  })

  it('does not fire a combo without ⌘/Ctrl or Alt while typing in a field', async () => {
    const onClose = vi.fn()
    container = document.createElement('div')
    document.body.appendChild(container)
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(Probe, { onClose }))
    })
    const changed = { ...createDefaultDesktopSettings(), shortcuts: { closeTab: 'F6' } }
    act(() => { window.dispatchEvent(new CustomEvent('desktop-settings-updated', { detail: changed })) })
    const input = document.createElement('input')
    container.appendChild(input)
    press('F6', 'F6', {}, input)
    expect(onClose).not.toHaveBeenCalled()
    press('F6', 'F6')
    expect(onClose).toHaveBeenCalledTimes(1)
  })
})
