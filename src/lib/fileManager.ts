/**
 * The translation options of a string that names the system's file manager: the plain key says
 * Finder, its `_win32` and `_linux` variants name the others'. Undefined outside the desktop app.
 */
export function fileManagerContext(): { context: string } | undefined {
  const platform = window.__KITION_DESKTOP__?.platform
  return platform ? { context: platform } : undefined
}
