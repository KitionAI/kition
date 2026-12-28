import { describe, expect, it } from 'vitest'

import { matchesShortcut, normalizeShortcut, parseShortcut, shortcutFromEvent } from './shortcuts'

const press = (key: string, mods: Partial<Record<'metaKey' | 'ctrlKey' | 'shiftKey' | 'altKey', boolean>> = {}) => ({
  key,
  metaKey: false,
  ctrlKey: false,
  shiftKey: false,
  altKey: false,
  ...mods,
})

describe('parseShortcut', () => {
  it('reads modifiers case-insensitively and keeps the key lower-case', () => {
    expect(parseShortcut('mod+SHIFT+F')).toEqual({ mod: true, shift: true, alt: false, key: 'f' })
    expect(parseShortcut('Escape')).toEqual({ mod: false, shift: false, alt: false, key: 'escape' })
    expect(() => parseShortcut('Mod+Shift')).toThrow()
  })
})

describe('matchesShortcut', () => {
  it('accepts either Command or Control for Mod', () => {
    expect(matchesShortcut(press('k', { metaKey: true }), 'Mod+K')).toBe(true)
    expect(matchesShortcut(press('K', { ctrlKey: true }), 'Mod+K')).toBe(true)
    expect(matchesShortcut(press('k'), 'Mod+K')).toBe(false)
  })

  it('rejects extra or missing modifiers', () => {
    expect(matchesShortcut(press('w', { metaKey: true, shiftKey: true }), 'Mod+W')).toBe(false)
    expect(matchesShortcut(press('f', { metaKey: true }), 'Mod+Shift+F')).toBe(false)
    expect(matchesShortcut(press('F', { ctrlKey: true, shiftKey: true }), 'Mod+Shift+F')).toBe(true)
    expect(matchesShortcut(press('o', { metaKey: true, shiftKey: true, altKey: true }), 'Mod+Shift+O')).toBe(false)
  })
})

describe('shortcutFromEvent', () => {
  it('writes the combo a key press makes, from the key\'s place', () => {
    expect(shortcutFromEvent({ ...press('k', { metaKey: true, shiftKey: true }), code: 'KeyK' })).toBe('Mod+Shift+K')
    expect(shortcutFromEvent({ ...press('?', { ctrlKey: true, shiftKey: true }), code: 'Slash' })).toBe('Mod+Shift+/')
    expect(shortcutFromEvent({ ...press('˚', { altKey: true }), code: 'KeyK' })).toBe('Alt+K')
    expect(shortcutFromEvent({ ...press('F5'), code: 'F5' })).toBe('F5')
    expect(shortcutFromEvent({ ...press('Shift', { shiftKey: true }), code: 'ShiftLeft' })).toBeNull()
  })

  it('matches a combo by the key\'s place when Shift or Alt changes its character', () => {
    expect(matchesShortcut({ ...press('?', { metaKey: true, shiftKey: true }), code: 'Slash' }, 'Mod+Shift+/')).toBe(true)
    expect(matchesShortcut({ ...press('˚', { altKey: true }), code: 'KeyK' }, 'Alt+K')).toBe(true)
  })
})

describe('a keyboard that is not a US one', () => {
  const at = (code: string, key: string, mods: Parameters<typeof press>[1] = { metaKey: true }) => ({ ...press(key, mods), code })

  it('takes the Latin letter a key types, not the one at its place', () => {
    // French: Z is at W, W at Z, A at Q, Q at A, M at the semicolon.
    expect(shortcutFromEvent(at('KeyW', 'z'))).toBe('Mod+Z')
    expect(shortcutFromEvent(at('KeyW', 'Z', { metaKey: true, shiftKey: true }))).toBe('Mod+Shift+Z')
    for (const [code, key, other] of [['KeyW', 'z', 'W'], ['KeyZ', 'w', 'Z'], ['KeyQ', 'a', 'Q'], ['KeyA', 'q', 'A'], ['Semicolon', 'm', ';']]) {
      expect(matchesShortcut(at(code, key), `Mod+${key}`)).toBe(true)
      expect(matchesShortcut(at(code, key), `Mod+${other}`)).toBe(false)
    }
    // German: Y and Z change places.
    expect(shortcutFromEvent(at('KeyY', 'z', { ctrlKey: true }))).toBe('Mod+Z')
    expect(matchesShortcut(at('KeyY', 'z', { ctrlKey: true }), 'Mod+Y')).toBe(false)
    expect(matchesShortcut(at('KeyZ', 'y', { ctrlKey: true }), 'Mod+Y')).toBe(true)
  })

  it('takes the place of a key that types no Latin letter', () => {
    // Russian, an input method, and the digits of a French keyboard.
    expect(shortcutFromEvent(at('KeyW', 'ц'))).toBe('Mod+W')
    expect(matchesShortcut(at('KeyZ', 'я'), 'Mod+Z')).toBe(true)
    expect(matchesShortcut(at('KeyZ', 'Process'), 'Mod+Z')).toBe(true)
    expect(matchesShortcut(at('Digit1', '&'), 'Mod+1')).toBe(true)
  })
})

describe('normalizeShortcut', () => {
  it('writes modifiers in one order and the key upper-case', () => {
    expect(normalizeShortcut('shift+mod+k')).toBe('Mod+Shift+K')
    expect(normalizeShortcut('f11')).toBe('F11')
    expect(normalizeShortcut('Mod+Shift')).toBeNull()
  })
})
