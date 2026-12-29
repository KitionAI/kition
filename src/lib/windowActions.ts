import { isDesktopRuntime, triggerWindowAction } from '@/services/desktop'
import { leaveDesktop } from '@/services/desktopLeave'

/** Full screen on and off: the desktop window's own, or the page's in a browser. */
export function toggleWindowFullscreen() {
  if (isDesktopRuntime()) {
    void triggerWindowAction('fullscreen')
    return
  }
  if (document.fullscreenElement) void document.exitFullscreen?.().catch(() => undefined)
  else void document.documentElement.requestFullscreen?.().catch(() => undefined)
}

/** Reloads the window, after asking when open editors hold unsaved edits (`desktopLeave.ts`). */
export async function reloadWindow() {
  try {
    await leaveDesktop('reload', () => (isDesktopRuntime() ? triggerWindowAction('reload') : window.location.reload()))
  } catch (error) {
    // Kition asks another window whether it may quit: that one is in front now.
    console.warn('[desktop] could not reload the window', error)
  }
}
