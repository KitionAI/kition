import { describe, expect, it } from 'vitest'

import { appShortcutDefaults, normalizeShortcutBindings, resolveAppShortcuts, shortcutProblem } from './appShortcuts'

const defaults = resolveAppShortcuts(undefined)

describe('resolveAppShortcuts', () => {
  it('gives each shortcut the combo the person set, else its default', () => {
    expect(defaults).toEqual(appShortcutDefaults)
    expect(resolveAppShortcuts({ closeTab: 'mod+shift+x' }).closeTab).toBe('Mod+Shift+X')
    expect(resolveAppShortcuts({ closeTab: '' }).closeTab).toBe('Mod+W')
  })
})

describe('normalizeShortcutBindings', () => {
  it('keeps only known shortcuts whose combo differs from the default, written the stored way', () => {
    expect(normalizeShortcutBindings({ closeTab: 'shift+mod+x', help: 'Mod+/', unknown: 'Mod+J', newDocument: 'Mod+Shift' })).toEqual({ closeTab: 'Mod+Shift+X' })
    expect(normalizeShortcutBindings([{ id: 'closeTab', combo: 'Mod+J' }])).toEqual({})
    expect(normalizeShortcutBindings(undefined)).toEqual({})
  })
})

describe('shortcutProblem', () => {
  it('accepts a free combo with a modifier, and a function key alone', () => {
    expect(shortcutProblem('closeTab', 'Mod+Shift+X', defaults)).toBeNull()
    expect(shortcutProblem('reloadWindow', 'F5', defaults)).toBeNull()
    expect(shortcutProblem('commandPalette', 'Alt+P', defaults)).toBeNull()
  })

  it('accepts the combo a shortcut has already', () => {
    expect(shortcutProblem('closeTab', 'Mod+W', defaults)).toBeNull()
  })

  it('refuses the combo another shortcut has', () => {
    expect(shortcutProblem('closeTab', 'Mod+K', defaults)).toEqual({ kind: 'conflict', with: 'commandPalette' })
    expect(shortcutProblem('help', 'mod+shift+o', defaults)).toEqual({ kind: 'conflict', with: 'openWorkspace' })
    const moved = resolveAppShortcuts({ commandPalette: 'Mod+J' })
    expect(shortcutProblem('closeTab', 'Mod+K', moved)).toBeNull()
    expect(shortcutProblem('closeTab', 'Mod+J', moved)).toEqual({ kind: 'conflict', with: 'commandPalette' })
  })

  it('refuses the fixed shortcuts and the combos of text editing and the system', () => {
    expect(shortcutProblem('closeTab', 'Mod+,', defaults)).toEqual({ kind: 'conflict', with: 'openSettings' })
    expect(shortcutProblem('closeTab', 'Mod+.', defaults)).toEqual({ kind: 'conflict', with: 'editorCommandPalette' })
    for (const combo of ['Mod+C', 'Mod+V', 'Mod+Z', 'Mod+Shift+Z', 'Mod+Q', 'Mod+S']) {
      expect(shortcutProblem('closeTab', combo, defaults)).toEqual({ kind: 'reserved' })
    }
  })

  it('refuses a key that would fire while typing', () => {
    expect(shortcutProblem('help', 'K', defaults)).toEqual({ kind: 'needsModifier' })
    expect(shortcutProblem('help', 'Shift+/', defaults)).toEqual({ kind: 'needsModifier' })
    expect(shortcutProblem('help', 'Mod+Shift', defaults)).toEqual({ kind: 'needsModifier' })
  })
})
