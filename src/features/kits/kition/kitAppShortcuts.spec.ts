import { act, createElement, useRef } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { resolveAppShortcuts } from '@/services/appShortcuts'
import type { DesktopShortcutBindings } from '@/types/desktopSettings'
import { useKitAppShortcuts, watchAppShortcuts } from './kitAppShortcuts'

type Mods = Partial<Record<'metaKey' | 'ctrlKey' | 'shiftKey' | 'altKey', boolean>>

let stop: (() => void) | null = null

/** A kit's window whose editor takes the keys `kit` says it does; `pressed` are those Kition got. */
function kitWindow({ kitId = 'kit.doc', takes = () => false, commands = [], bindings = {} }: {
  kitId?: string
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
  stop = watchAppShortcuts(kit, kitId, () => resolveAppShortcuts(bindings), asked, (event) => pressed.push(event.code))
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

  it("does not take a kit's Ctrl key for the person's Cmd key", async () => {
    const { press, pressed } = kitWindow({ commands: [{ id: 'select.currentRegion', shortcut: 'Ctrl+Shift+8' }], bindings: { openWorkspace: 'Mod+Shift+8' } })
    await press('*', 'Digit8', { ctrlKey: true, shiftKey: true })
    expect(pressed).toEqual([])
    await press('*', 'Digit8', { metaKey: true, shiftKey: true })
    expect(pressed).toEqual(['Digit8'])
  })

  it("leaves a kit's key with both Ctrl and Cmd to the kit when both are held, and only then", async () => {
    const { press, pressed } = kitWindow({ commands: [{ id: 'view.panels', shortcut: 'Ctrl+Cmd+Shift+8', enabled: false }], bindings: { openWorkspace: 'Mod+Shift+8' } })
    await press('*', 'Digit8', { ctrlKey: true, metaKey: true, shiftKey: true })
    expect(pressed).toEqual([])
    await press('*', 'Digit8', { metaKey: true, shiftKey: true })
    await press('*', 'Digit8', { ctrlKey: true, shiftKey: true })
    expect(pressed).toEqual(['Digit8', 'Digit8'])
  })

  it("keeps a kit's own key from Kition though its list of commands names no keys", async () => {
    // The list as a kit answers it (kit-editor's `matching`).
    const alignRight = { id: 'format.alignRight', title: 'Align Right', enabled: false, mutates: true, schema: null }
    const slide = kitWindow({ kitId: 'kit.slide', commands: [alignRight] })
    // Kition's Cmd+R would reload the window; the page's own reload is held back too.
    expect((await slide.press('r', 'KeyR', { metaKey: true })).defaultPrevented).toBe(true)
    expect(slide.pressed).toEqual([])
    await slide.press('o', 'KeyO', { metaKey: true, shiftKey: true })
    expect(slide.pressed).toEqual(['KeyO'])
    stop?.()
    const drawing = kitWindow({ kitId: 'kit.vector', commands: [{ id: 'text.convertToOutlines', title: 'Create Outlines', enabled: false, mutates: true, schema: null }] })
    await drawing.press('O', 'KeyO', { metaKey: true, shiftKey: true })
    expect(drawing.pressed).toEqual([])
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

describe('useKitAppShortcuts', () => {
  type Kit = Parameters<typeof useKitAppShortcuts>[3]

  /** A frame whose kit is `kit`, and the keys Kition's own window got. */
  async function openFrame(kit: Kit) {
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    function Frame({ open }: { open: Kit }) {
      const frame = useRef<HTMLIFrameElement>(null)
      useKitAppShortcuts(frame, 0, 'kit.doc', open)
      return createElement('iframe', { ref: frame })
    }
    const show = (open: Kit) => act(async () => root.render(createElement(Frame, { open })))
    await show(kit)
    const got: string[] = []
    const listen = (event: KeyboardEvent) => got.push(event.code)
    window.addEventListener('keydown', listen)
    stop = () => {
      window.removeEventListener('keydown', listen)
      act(() => root.unmount())
    }
    const page = container.querySelector('iframe')!.contentWindow as Window & typeof globalThis
    const press = () => page.dispatchEvent(new page.KeyboardEvent('keydown', { key: 'o', code: 'KeyO', metaKey: true, shiftKey: true, cancelable: true }))
    return { show, got, press }
  }

  it('waits for a kit still opening its document to say whether the key is its own', async () => {
    const outlines = [{ id: 'type.createOutlines', shortcut: 'Cmd+Shift+O', enabled: false }]
    const commands = vi.fn<NonNullable<Kit>['ai']['commands']>(async () => outlines).mockRejectedValueOnce(new Error('the document is still opening'))
    const { show, got, press } = await openFrame(null)
    press()
    await show({ ai: { commands } })
    await vi.waitFor(() => expect(commands).toHaveBeenCalledTimes(2), { timeout: 3_000 })
    // As the host: a kit names its commands' keys to nobody else.
    expect(commands).toHaveBeenLastCalledWith('', { origin: 'system' })
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(got).toEqual([])
  })

  it('hands Kition the key once the document is open, when the kit has no use for it', async () => {
    const commands = vi.fn(async () => [{ id: 'edit.undo', shortcut: 'Cmd+Z' }]).mockRejectedValueOnce(new Error('the document is still opening'))
    const { got, press } = await openFrame({ ai: { commands } })
    press()
    await vi.waitFor(() => expect(got).toEqual(['KeyO']), { timeout: 3_000 })
  })
})
