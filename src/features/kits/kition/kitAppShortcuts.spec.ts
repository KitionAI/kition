import { afterEach, describe, expect, it, vi } from 'vitest'
import { resolveAppShortcuts } from '@/services/appShortcuts'
import type { DesktopShortcutBindings } from '@/types/desktopSettings'
import { watchAppShortcuts } from './kitAppShortcuts'

type Mods = Partial<Record<'metaKey' | 'ctrlKey' | 'shiftKey' | 'altKey', boolean>>

let stop: (() => void) | null = null

/** A kit's window whose editor takes the keys `kit` says it does; `pressed` are those Kition got. */
function kitWindow({ takes = () => false, commands = [], bindings = {} }: {
  takes?: (event: KeyboardEvent) => boolean
  commands?: Array<Record<string, unknown>>
  bindings?: DesktopShortcutBindings
} = {}) {
  const frame = document.createElement('iframe')
  document.body.append(frame)
  const kit = frame.contentWindow as Window & typeof globalThis
  const canvas = kit.document.createElement('div')
  kit.document.body.append(canvas)
  canvas.addEventListener('keydown', (event) => {
    if (takes(event)) event.preventDefault()
  })
  const pressed: string[] = []
  const asked = vi.fn(async () => commands)
  stop = watchAppShortcuts(kit, () => resolveAppShortcuts(bindings), asked, (event) => pressed.push(event.code))
  const press = async (key: string, code: string, mods: Mods = {}) => {
    const event = new kit.KeyboardEvent('keydown', { key, code, bubbles: true, cancelable: true, ...mods })
    canvas.dispatchEvent(event)
    await new Promise((resolve) => setTimeout(resolve, 0))
    return event
  }
  return { press, pressed, asked }
}

afterEach(() => {
  stop?.()
  stop = null
  document.body.replaceChildren()
})

describe('watchAppShortcuts', () => {
  it('hands Kition Cmd+Shift+O (Switch workspace) pressed in a document whose kit has no use for it', async () => {
    const { press, pressed } = kitWindow({ commands: [{ id: 'edit.undo', shortcut: 'Cmd+Z' }, { id: 'view.fit', shortcut: null }] })
    const event = await press('o', 'KeyO', { metaKey: true, shiftKey: true })
    expect(event.defaultPrevented).toBe(true)
    expect(pressed).toEqual(['KeyO'])
  })

  it('leaves a key to the kit that takes it, and never asks for its commands', async () => {
    const { press, pressed, asked } = kitWindow({ takes: (event) => event.code === 'KeyO' })
    await press('o', 'KeyO', { metaKey: true, shiftKey: true })
    expect(pressed).toEqual([])
    expect(asked).not.toHaveBeenCalled()
  })

  it("leaves the key of a kit's command that cannot run now to the kit", async () => {
    const outlines = kitWindow({ commands: [{ id: 'type.createOutlines', shortcut: 'Cmd+Shift+O', enabled: false }] })
    await outlines.press('o', 'KeyO', { metaKey: true, shiftKey: true })
    expect(outlines.pressed).toEqual([])
    stop?.()
    const second = kitWindow({ commands: [{ id: 'view.panels', shortcut: 'F7', moreShortcuts: ['Shift+Cmd+O'] }] })
    await second.press('o', 'KeyO', { ctrlKey: true, shiftKey: true })
    expect(second.pressed).toEqual([])
  })

  it('follows the combos the person gave, and lets go of a default they changed', async () => {
    const { press, pressed } = kitWindow({ bindings: { openWorkspace: 'Mod+Alt+J', newDocument: 'Mod+Shift+E' } })
    await press('o', 'KeyO', { metaKey: true, shiftKey: true })
    expect(pressed).toEqual([])
    await press('j', 'KeyJ', { metaKey: true, altKey: true })
    await press('E', 'KeyE', { ctrlKey: true, shiftKey: true })
    expect(pressed).toEqual(['KeyJ', 'KeyE'])
  })

  it("never takes typing, a composition's keys, or Cmd+K, which stays the kit's", async () => {
    const { press, pressed, asked } = kitWindow()
    expect((await press('o', 'KeyO')).defaultPrevented).toBe(false)
    expect((await press('O', 'KeyO', { shiftKey: true })).defaultPrevented).toBe(false)
    expect((await press('k', 'KeyK', { metaKey: true })).defaultPrevented).toBe(false)
    expect(pressed).toEqual([])
    expect(asked).not.toHaveBeenCalled()
  })

  it('still answers when the kit cannot list its commands', async () => {
    const { press, pressed, asked } = kitWindow()
    asked.mockRejectedValueOnce(new Error('the kit is closing'))
    await press('o', 'KeyO', { metaKey: true, shiftKey: true })
    expect(pressed).toEqual(['KeyO'])
  })
})
