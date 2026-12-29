/**
 * Kition's shortcuts pressed inside a document. A key pressed in a kit's frame never reaches
 * Kition's own window: the keys no kit takes come back through the kit (KitFrame's
 * HOST_SHORTCUTS), and the others are the kit's first (Cmd+Shift+O shows outlines in Mockup). So the
 * frame's window is watched for the app shortcuts, with the combos the person gave them, and one
 * the kit has no use for goes to Kition as if it were pressed there.
 */
import { useEffect, useRef, type RefObject } from 'react'
import { useAppShortcuts } from '@/features/settings/public'
import { matchesShortcut, normalizeShortcut } from '@/lib/shortcuts'
import type { AppShortcutId } from '@/services/appShortcuts'
import kitKeys from '../../../../kits/app-shortcut-keys.json'

type Shortcuts = Record<AppShortcutId, string>
type KitCommands = Array<Record<string, unknown>>

/** The palette's own key stays the kit's (Cmd+K inserts a link); Cmd+. opens the palette there. */
const KEPT_BY_KITS: ReadonlySet<string> = new Set<AppShortcutId>(['commandPalette'])

/**
 * The app shortcuts, at their defaults, that a kit has too, by kit id. The kit's own list of
 * commands names their keys, but not those its editor binds beside its commands (Mockup's Cmd+/),
 * and not while the document is still opening: `kits/app-shortcut-keys.json` has them all. Without
 * this Cmd+R in Slide with nothing selected (Align Right, which cannot run then) would reload the
 * window.
 */
const KIT_KEYS: Readonly<Record<string, string | readonly string[]>> = kitKeys

/** `host/shortcut`: Kition's own shortcuts, pressed inside the kit, reach Kition as if pressed here. */
export function relayShortcut(key: { key: string; code: string; meta?: boolean; ctrl?: boolean; shift?: boolean; alt?: boolean }) {
  window.dispatchEvent(new KeyboardEvent('keydown', { key: key.key, code: key.code, metaKey: key.meta, ctrlKey: key.ctrl, shiftKey: key.shift, altKey: key.alt, bubbles: true }))
}

/**
 * The combos of a kit's commands that are pressed with the Ctrl and Command keys `event` holds,
 * written the way app shortcuts are stored. With Command held, a key the kit names with Ctrl alone
 * is another one, and so is one with both when either is up.
 */
function combosOf(commands: KitCommands, event: KeyboardEvent): Set<string> {
  const held = (keys: string) => !/\bCtrl\b/.test(keys) || (/\bCmd\b/.test(keys) ? event.metaKey && event.ctrlKey : !event.metaKey)
  const combos = new Set<string>()
  for (const { shortcut, moreShortcuts } of commands) {
    for (const keys of [shortcut, ...(Array.isArray(moreShortcuts) ? moreShortcuts : [])]) {
      const combo = typeof keys === 'string' && held(keys) ? normalizeShortcut(keys.replace(/\b(Cmd|Ctrl)\b/g, 'Mod')) : null
      if (combo) combos.add(combo)
    }
  }
  return combos
}

/**
 * Watches the kit's window `frame` for the app shortcuts (`shortcuts` answers their combos now) and
 * hands `press` each one the kit left alone. A key of a command that cannot run now is still the
 * kit's: `KIT_KEYS` has those of the kit `kitId`, and `commands` answers its commands, asked only
 * when such a key was pressed. Answers the function that stops watching.
 */
export function watchAppShortcuts(frame: Window, kitId: string, shortcuts: () => Shortcuts, commands: () => Promise<KitCommands>, press: (event: KeyboardEvent) => void): () => void {
  const keydown = (event: KeyboardEvent) => {
    if (event.defaultPrevented || event.isComposing) return
    const combo = Object.entries(shortcuts()).find(([id, keys]) => !KEPT_BY_KITS.has(id) && matchesShortcut(event, keys))?.[1]
    if (!combo) return
    event.preventDefault()
    if (KIT_KEYS[kitId]?.includes(combo)) return
    void commands()
      .catch((): KitCommands => [])
      .then((listed) => {
        if (!combosOf(listed, event).has(combo)) press(event)
      })
  }
  frame.addEventListener('keydown', keydown)
  return () => frame.removeEventListener('keydown', keydown)
}

/** The open kit, as `useKitAppShortcuts` asks it for its commands; null while it opens. */
type OpenKit = { ai: { commands: (query: string, options: { origin: 'system' }) => Promise<KitCommands> } } | null

/** How long, and how often, a kit still opening its document is asked again, in milliseconds. */
const OPENING = { wait: 5_000, every: 100 }

/**
 * The commands of the kit `open` answers, with their keys, which a kit names to the host alone
 * (`origin: "system"`), once it has opened its document: until then it refuses to list them.
 */
async function commandsOnceOpen(open: () => OpenKit): Promise<KitCommands> {
  for (let waited = 0; ; waited += OPENING.every) {
    const kit = open()
    try {
      if (kit) return await kit.ai.commands('', { origin: 'system' })
    } catch (error) {
      if (waited >= OPENING.wait) throw error
    }
    if (waited >= OPENING.wait) return []
    await new Promise((resolve) => setTimeout(resolve, OPENING.every))
  }
}

/** Watches the kit `kitId` that `frame` shows (`reopened` counts its reloads), and presses the shortcuts it leaves alone in Kition. */
export function useKitAppShortcuts(frame: RefObject<HTMLIFrameElement | null>, reopened: number, kitId: string, kit: OpenKit) {
  const shortcuts = useAppShortcuts()
  const latest = useRef({ shortcuts, kit })
  latest.current = { shortcuts, kit }
  useEffect(() => {
    const element = frame.current
    if (!element) return undefined
    const commands = () => commandsOnceOpen(() => latest.current.kit)
    const press = ({ key, code, metaKey, ctrlKey, shiftKey, altKey }: KeyboardEvent) => relayShortcut({ key, code, meta: metaKey, ctrl: ctrlKey, shift: shiftKey, alt: altKey })
    let stop: (() => void) | null = null
    const attach = () => {
      stop?.()
      stop = element.contentWindow ? watchAppShortcuts(element.contentWindow, kitId, () => latest.current.shortcuts, commands, press) : null
    }
    attach()
    element.addEventListener('load', attach)
    return () => {
      element.removeEventListener('load', attach)
      stop?.()
    }
  }, [frame, reopened, kitId])
}
