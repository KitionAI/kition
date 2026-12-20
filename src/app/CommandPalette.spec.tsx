import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'

const recorded = vi.hoisted(() => [] as string[])
vi.mock('@/services/desktopState', () => ({ recordChecklistItem: (item: string) => void recorded.push(item) }))
vi.mock('@/features/extensions/public', () => ({ useExtensionPaletteItems: () => [] }))
vi.mock('@/features/settings/public', () => ({
  useAppShortcuts: () => ({ commandPalette: 'Mod+K' }),
  useSettingsPaletteItems: () => [{ key: 'settings:display', title: 'Appearance', hint: 'Theme and density', target: { page: 'display' } }],
}))

import { CommandPalette } from './CommandPalette'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root | null = null

async function open() {
  const props = { onClose: vi.fn(), onOpenSettings: vi.fn() }
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(CommandPalette, props))
  })
  return props
}

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
  recorded.length = 0
})

describe('the command palette and Getting Started', () => {
  it('checks off "use the command palette" when the person runs a command from it, not when it only opens', async () => {
    const { onOpenSettings, onClose } = await open()
    expect(recorded).toEqual([])
    await act(async () => container.querySelector<HTMLButtonElement>('[data-command="settings:display"]')?.click())
    expect(onOpenSettings).toHaveBeenCalledWith({ page: 'display' })
    expect(onClose).toHaveBeenCalled()
    expect(recorded).toEqual(['commandPalette'])
  })

  it('checks it off for a command run with Enter too', async () => {
    const { onClose } = await open()
    await act(async () => window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' })))
    expect(onClose).toHaveBeenCalled()
    expect(recorded).toEqual(['commandPalette'])
  })

  it('checks nothing off when the person closes it with Escape', async () => {
    const { onClose } = await open()
    await act(async () => window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' })))
    expect(onClose).toHaveBeenCalled()
    expect(recorded).toEqual([])
  })
})
