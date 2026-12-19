/** Whether the keyboard has ⌘ (macOS, iOS). */
function isApplePlatform(): boolean {
  if (typeof navigator === 'undefined') return false
  const platform = (navigator as Navigator & { userAgentData?: { platform?: string } }).userAgentData?.platform || navigator.platform || ''
  return /mac|iphone|ipad/i.test(platform)
}

/**
 * A shortcut written as `Mod+Shift+,` (`src/lib/shortcuts.ts`) as this computer's keyboard shows it:
 * `⇧⌘,` on macOS, `Ctrl+Shift+,` elsewhere.
 */
export function shortcutLabel(combo: string): string {
  const apple = isApplePlatform()
  const parts = combo.split('+').map((part) => part.trim()).filter(Boolean)
  const key = parts.pop() ?? ''
  const mods = new Set(parts.map((part) => part.toLowerCase()))
  if (apple) {
    return `${mods.has('alt') ? '⌥' : ''}${mods.has('shift') ? '⇧' : ''}${mods.has('mod') ? '⌘' : ''}${key.toUpperCase()}`
  }
  return [mods.has('mod') ? 'Ctrl' : '', mods.has('alt') ? 'Alt' : '', mods.has('shift') ? 'Shift' : '', key.toUpperCase()].filter(Boolean).join('+')
}
