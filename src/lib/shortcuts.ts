/**
 * Keyboard shortcut matching for app-level bindings. Combos are written
 * as `Mod+Shift+F`: `Mod` is Command on macOS and Control elsewhere, and
 * either is accepted so one binding serves both platforms. Modifiers not
 * named in the combo must not be held, so `Mod+W` never fires on
 * `Mod+Shift+W`.
 */
export type ParsedShortcut = {
  mod: boolean
  shift: boolean
  alt: boolean
  /** Lower-case `KeyboardEvent.key`. */
  key: string
}

const MODIFIER_TOKENS = new Set(['mod', 'shift', 'alt'])

export function parseShortcut(combo: string): ParsedShortcut {
  const parsed: ParsedShortcut = { mod: false, shift: false, alt: false, key: '' }
  for (const token of combo.split('+')) {
    const lower = token.trim().toLowerCase()
    if (!lower) continue
    if (MODIFIER_TOKENS.has(lower)) {
      parsed[lower as 'mod' | 'shift' | 'alt'] = true
    } else {
      parsed.key = lower
    }
  }
  if (!parsed.key) throw new Error(`Shortcut "${combo}" names no key`)
  return parsed
}

type ShortcutEvent = Pick<KeyboardEvent, 'key' | 'metaKey' | 'ctrlKey' | 'shiftKey' | 'altKey'> & { code?: string }

/** The physical keys whose character Shift or Alt changes (`?` for `/`), by `KeyboardEvent.code`. */
const KEYS_BY_CODE: Readonly<Record<string, string>> = {
  Comma: ',', Period: '.', Slash: '/', Semicolon: ';', Quote: "'", BracketLeft: '[', BracketRight: ']',
  Backslash: '\\', Minus: '-', Equal: '=', Backquote: '`', Space: 'space',
}

/**
 * The key of `event` as a combo names it, lower-case. A Latin letter is the one the key types: Z is Z on a French
 * keyboard, where it is at the place of W. Any other key is named by its place, so Shift+/ is `/`, not `?`, and
 * letters of another script, or those Option changes, are the ones a US keyboard has there.
 */
function eventKey(event: ShortcutEvent): string {
  if (/^[a-z]$/i.test(event.key)) return event.key.toLowerCase()
  const code = event.code ?? ''
  if (/^Key[A-Z]$/.test(code)) return code.slice(3).toLowerCase()
  if (/^Digit\d$/.test(code)) return code.slice(5)
  if (KEYS_BY_CODE[code]) return KEYS_BY_CODE[code]
  return event.key === ' ' ? 'space' : event.key.toLowerCase()
}

export function matchesShortcut(event: ShortcutEvent, combo: string | ParsedShortcut): boolean {
  const parsed = typeof combo === 'string' ? parseShortcut(combo) : combo
  const mod = event.metaKey || event.ctrlKey
  if (mod !== parsed.mod) return false
  if (event.shiftKey !== parsed.shift) return false
  if (event.altKey !== parsed.alt) return false
  return event.key.toLowerCase() === parsed.key || eventKey(event) === parsed.key
}

/** `parsed` written the one way combos are stored: `Mod+Alt+Shift+K`, a letter key upper-case. */
function formatShortcut(parsed: ParsedShortcut): string {
  const key = parsed.key.length === 1 ? parsed.key.toUpperCase() : parsed.key.replace(/^[a-z]/, (first) => first.toUpperCase())
  return [parsed.mod ? 'Mod' : '', parsed.alt ? 'Alt' : '', parsed.shift ? 'Shift' : '', key].filter(Boolean).join('+')
}

/** `combo` written the one way combos are stored, or `null` when it names no key. */
export function normalizeShortcut(combo: string): string | null {
  try {
    return formatShortcut(parseShortcut(combo))
  } catch {
    return null
  }
}

const MODIFIER_KEYS = new Set(['Meta', 'Control', 'Alt', 'Shift', 'CapsLock', 'Fn', 'OS'])

/** The combo `event` presses (`Mod+Shift+K`), or `null` while only modifiers are down. */
export function shortcutFromEvent(event: ShortcutEvent): string | null {
  if (MODIFIER_KEYS.has(event.key)) return null
  const key = eventKey(event)
  if (!key || key === 'dead' || key === 'unidentified') return null
  return formatShortcut({ mod: event.metaKey || event.ctrlKey, alt: event.altKey, shift: event.shiftKey, key })
}
