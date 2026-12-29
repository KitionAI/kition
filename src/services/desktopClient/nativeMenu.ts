/**
 * The words of the desktop app's native menu bar (macOS). `src-tauri/src/menu.rs` builds the menu
 * with English labels; the renderer names every row in the interface language through
 * `set_menu_labels`, once its language is loaded and again each time the language changes.
 */

/** Each row of the native menu (its id in `src-tauri/src/menu.rs`) and the text that names it, as `namespace:key`. */
export const NATIVE_MENU_ROWS = {
  'app.about': 'common:nativeMenu.app.about',
  'app.aboutCredits': 'common:nativeMenu.app.aboutCredits',
  'app.aboutCopyright': 'common:nativeMenu.app.aboutCopyright',
  'settings.open': 'common:nativeMenu.app.settings',
  'app.services': 'common:nativeMenu.app.services',
  'app.hide': 'common:nativeMenu.app.hide',
  'app.hideOthers': 'common:nativeMenu.app.hideOthers',
  'app.showAll': 'common:nativeMenu.app.showAll',
  'quit': 'common:nativeMenu.app.quit',
  'file': 'common:nativeMenu.file.title',
  'file.saveAs': 'common:nativeMenu.file.saveAs',
  'edit': 'common:nativeMenu.edit.title',
  'edit.undo': 'common:nativeMenu.edit.undo',
  'edit.redo': 'common:nativeMenu.edit.redo',
  'edit.cut': 'common:nativeMenu.edit.cut',
  'edit.copy': 'common:nativeMenu.edit.copy',
  'edit.paste': 'common:nativeMenu.edit.paste',
  'edit.selectAll': 'common:nativeMenu.edit.selectAll',
  'window': 'common:nativeMenu.window.title',
  'window:center': 'common:nativeMenu.window.center',
  'window:fullscreen': 'common:nativeMenu.window.fullScreen',
  'reload-window': 'common:nativeMenu.window.reload',
  'window:toggle-devtools': 'common:nativeMenu.window.developerTools',
  'window:minimise': 'common:nativeMenu.window.minimize',
  'help': 'common:nativeMenu.help.title',
  // In the menu of Kition's icon in the Dock, not in the menu bar.
  'dock.recentWorkspaces': 'common:nativeMenu.dock.recentWorkspaces',
  'help.gettingStarted': 'workspace:checklist.menu.gettingStarted',
  'help.keyboardShortcuts': 'common:nativeMenu.help.keyboardShortcuts',
  'help.sendFeedback': 'common:nativeMenu.help.sendFeedback',
  'help.reopenOnboarding': 'workspace:checklist.menu.reopenOnboarding',
  'help.documentation': 'common:nativeMenu.help.documentation',
  'help.changelog': 'common:nativeMenu.help.changelog',
  'help.checkForUpdates': 'common:nativeMenu.help.checkForUpdates',
  'community:discord': 'workspace:community.discord',
  'community:reddit': 'workspace:community.reddit',
  'community:github': 'workspace:community.github',
  'community:sponsor': 'workspace:community.sponsor',
} as const

export type NativeMenuRow = keyof typeof NATIVE_MENU_ROWS

type Translate = (key: string, options?: Record<string, unknown>) => string

/** The Getting Started checklist's progress, which the Help menu's Getting Started row shows while it is not done. */
export type NativeMenuChecklist = { done: number; total: number }

let checklist: NativeMenuChecklist | null = null

/** Remembers the checklist's progress for every later naming of the menu. */
export function setNativeMenuChecklist(progress: NativeMenuChecklist | null) {
  checklist = progress
}

/** Every row's label in `translate`'s language; Getting Started with the checklist's progress while it is not done. */
export function nativeMenuLabels(translate: Translate, progress: NativeMenuChecklist | null = checklist): Record<NativeMenuRow, string> {
  const labels = Object.fromEntries(
    Object.entries(NATIVE_MENU_ROWS).map(([row, key]) => [row, translate(key)]),
  ) as Record<NativeMenuRow, string>
  if (progress && progress.total > 0 && progress.done < progress.total) {
    labels['help.gettingStarted'] = translate('workspace:checklist.menu.progress', { done: progress.done, total: progress.total })
  }
  return labels
}
