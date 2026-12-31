// @vitest-environment jsdom
/** A person's own choices in a kit's editors, kept on this computer once per kit (Kit UI protocol section 9, UI-C17). */
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { KitUiConfig } from '@kition/sdk/host'
import { kitPersonalUi } from './kitPersonalUi'

const BASE: KitUiConfig = { modes: { allowed: ['menus', 'classic'], default: 'classic' } }
const editor = () => ({ configure: vi.fn<(ui: KitUiConfig) => void>() })

afterEach(() => {
  vi.restoreAllMocks()
  window.localStorage.clear()
})

describe('what a person chose in a kit', () => {
  it('is given back as it came when the kit opens again, and to no other kit', async () => {
    expect(kitPersonalUi('kit.note', BASE).ui).toEqual(BASE)
    // Members this version of Kition does not know are kept too.
    const chosen = { hide: ['menu:Help'], layout: { quick: ['command:format.bold'] }, mode: 'menus' }
    await kitPersonalUi('kit.note', BASE).customize({ personal: chosen as never })
    expect(kitPersonalUi('kit.note', BASE).ui).toEqual({ ...BASE, personal: chosen })
    expect(kitPersonalUi('kit.sheet', BASE).ui).toEqual(BASE)
  })

  it('reaches the other open editors of the kit, and one that was opening meanwhile, but not the one it was made in', async () => {
    const [first, second, other, late] = [editor(), editor(), editor(), editor()]
    const [one, two, sheet, opening] = [kitPersonalUi('kit.note', BASE), kitPersonalUi('kit.note', BASE), kitPersonalUi('kit.sheet', BASE), kitPersonalUi('kit.note', BASE)]
    const stops = [one.follow(first), two.follow(second), sheet.follow(other)]
    await one.customize({ personal: { hide: ['menu:Help'] } })
    expect(second.configure.mock.calls).toEqual([[{ ...BASE, personal: { hide: ['menu:Help'] } }]])
    expect(first.configure).not.toHaveBeenCalled()
    expect(other.configure).not.toHaveBeenCalled()
    stops.push(opening.follow(late))
    expect(late.configure.mock.calls).toEqual([[{ ...BASE, personal: { hide: ['menu:Help'] } }]])
    stops[1]!()
    await one.customize({ personal: { hide: [] } })
    expect(second.configure).toHaveBeenCalledTimes(1)
    expect(late.configure).toHaveBeenLastCalledWith({ ...BASE, personal: { hide: [] } })
    for (const stop of stops) stop()
  })

  it('starts from nothing when what is kept does not read, and says when a choice could not be kept', () => {
    window.localStorage.setItem('kition.kit-personal.kit.note', '{"hide":')
    expect(kitPersonalUi('kit.note', BASE).ui).toEqual(BASE)
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('the storage is full')
    })
    expect(() => kitPersonalUi('kit.note', BASE).customize({ personal: { hide: [] } })).toThrow('the storage is full')
  })
})
