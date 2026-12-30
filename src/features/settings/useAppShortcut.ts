import { useEffect, useMemo, useRef, useSyncExternalStore } from 'react'
import { matchesShortcut, parseShortcut } from '@/lib/shortcuts'
import { resolveAppShortcuts, type AppShortcutId } from '@/services/appShortcuts'
import { loadDesktopSettings, subscribeDesktopSettingsUpdated } from '@/services/desktopSettings'

type Shortcuts = Record<AppShortcutId, string>

let current: Shortcuts = resolveAppShortcuts(undefined)
let started = false
const listeners = new Set<() => void>()

function publish(next: Shortcuts) {
  current = next
  for (const listener of listeners) listener()
}

/** Reads the shortcuts once and follows every save of Settings, so a change applies without a restart. */
function subscribe(listener: () => void) {
  listeners.add(listener)
  if (!started) {
    started = true
    Promise.resolve()
      .then(() => loadDesktopSettings())
      .then((settings) => publish(resolveAppShortcuts(settings?.shortcuts)))
      .catch(() => undefined)
    subscribeDesktopSettingsUpdated((settings) => publish(resolveAppShortcuts(settings.shortcuts)))
  }
  return () => {
    listeners.delete(listener)
  }
}

function snapshot() {
  return current
}

/** Whether a key pressed in `target` is typed there (a field, an editable text). */
function typesText(target: EventTarget | null) {
  if (!(target instanceof HTMLElement)) return false
  return target.isContentEditable || target.matches('input, textarea, select')
}

type UseAppShortcutOptions = {
  /** Skip matching while false. */
  enabled?: boolean
}

/**
 * Runs `handler` when the person presses the app shortcut `id` (Settings › Keyboard shortcuts),
 * with the combo they gave it or its default. A combo without ⌘/Ctrl or Alt (a function key) does
 * not fire while typing in a field.
 */
export function useAppShortcut(id: AppShortcutId, handler: () => void, { enabled = true }: UseAppShortcutOptions = {}) {
  const handlerRef = useRef(handler)
  handlerRef.current = handler
  const shortcuts = useSyncExternalStore(subscribe, snapshot, snapshot)
  const combo = shortcuts[id]
  const parsed = useMemo(() => parseShortcut(combo), [combo])

  useEffect(() => {
    if (!enabled) return
    function onKeyDown(event: KeyboardEvent) {
      if (!matchesShortcut(event, parsed)) return
      if (!parsed.mod && !parsed.alt && typesText(event.target)) return
      event.preventDefault()
      handlerRef.current()
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [enabled, parsed])
}

/** Whether `event` is a shortcut of the app now: a control with a use of its own for that key leaves it to the app. */
export function isAppShortcut(event: KeyboardEvent): boolean {
  return Object.values(current).some((combo) => matchesShortcut(event, combo))
}

/** The combo each app shortcut has now; follows every save. */
export function useAppShortcuts(): Shortcuts {
  return useSyncExternalStore(subscribe, snapshot, snapshot)
}
