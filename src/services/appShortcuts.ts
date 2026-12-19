import { normalizeShortcut, parseShortcut } from '@/lib/shortcuts'
import type { DesktopShortcutBindings } from '@/types/desktopSettings'

/**
 * Kition's keyboard shortcuts, written as `Mod+Shift+K` (`src/lib/shortcuts.ts`). The ones the
 * person may change are listed with their defaults; Settings › Keyboard shortcuts shows them all.
 */
export const appShortcutDefaults = {
  commandPalette: 'Mod+K',
  newDocument: 'Mod+N',
  openWorkspace: 'Mod+Shift+O',
  closeTab: 'Mod+W',
  help: 'Mod+/',
  toggleFullscreen: 'F11',
  reloadWindow: 'Mod+R',
} as const

export type AppShortcutId = keyof typeof appShortcutDefaults

const appShortcutIds = Object.keys(appShortcutDefaults) as AppShortcutId[]

/**
 * Shortcuts that cannot be changed: Settings is ⌘, in the macOS app menu and in every document
 * editor, and a document editor passes ⌘. on to Kition's command palette (KitFrame's
 * HOST_SHORTCUTS); no document editor binds either.
 */
export const fixedAppShortcuts = {
  openSettings: 'Mod+,',
  editorCommandPalette: 'Mod+.',
} as const

export type FixedAppShortcutId = keyof typeof fixedAppShortcuts

/** Combos the system or text editing owns: no app shortcut may take them. */
const reservedShortcuts = new Set([
  'Mod+A', 'Mod+C', 'Mod+V', 'Mod+X', 'Mod+Z', 'Mod+Shift+Z', 'Mod+Y',
  'Mod+S', 'Mod+Shift+S', 'Mod+F', 'Mod+Q', 'Mod+M', 'Mod+H', 'Mod+P',
])

/** Every changeable shortcut with the combo it has now: the person's, or its default. */
export function resolveAppShortcuts(bindings: DesktopShortcutBindings | undefined): Record<AppShortcutId, string> {
  const resolved = { ...appShortcutDefaults } as Record<AppShortcutId, string>
  for (const id of appShortcutIds) {
    const combo = bindings?.[id]
    if (typeof combo === 'string') resolved[id] = normalizeShortcut(combo) ?? resolved[id]
  }
  return resolved
}

/** Only the known shortcuts whose combo the person changed, each written the stored way. */
export function normalizeShortcutBindings(input: unknown): DesktopShortcutBindings {
  if (!input || typeof input !== 'object' || Array.isArray(input)) return {}
  const bindings: DesktopShortcutBindings = {}
  for (const id of appShortcutIds) {
    const combo = (input as Record<string, unknown>)[id]
    const normalized = typeof combo === 'string' ? normalizeShortcut(combo) : null
    if (normalized && normalized !== appShortcutDefaults[id]) bindings[id] = normalized
  }
  return bindings
}

/** Why `combo` cannot be a shortcut of `id`, if it cannot. */
export type ShortcutProblem =
  /** A key alone (or with Shift only) would fire while typing: it needs ⌘/Ctrl or Alt, unless it is a function key. */
  | { kind: 'needsModifier' }
  /** The system or text editing owns it. */
  | { kind: 'reserved' }
  /** Another shortcut has it. */
  | { kind: 'conflict'; with: AppShortcutId | FixedAppShortcutId }

/** Whether `combo` can be the shortcut of `id`, given the shortcuts `current` has now. */
export function shortcutProblem(id: AppShortcutId, combo: string, current: Record<AppShortcutId, string>): ShortcutProblem | null {
  const normalized = normalizeShortcut(combo)
  if (!normalized) return { kind: 'needsModifier' }
  const parsed = parseShortcut(normalized)
  if (!parsed.mod && !parsed.alt && !/^f([1-9]|1\d|2[0-4])$/.test(parsed.key)) return { kind: 'needsModifier' }
  if (reservedShortcuts.has(normalized)) return { kind: 'reserved' }
  for (const fixed of Object.keys(fixedAppShortcuts) as FixedAppShortcutId[]) {
    if (fixedAppShortcuts[fixed] === normalized) return { kind: 'conflict', with: fixed }
  }
  for (const other of appShortcutIds) {
    if (other !== id && current[other] === normalized) return { kind: 'conflict', with: other }
  }
  return null
}
