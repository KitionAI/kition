/**
 * Whether a new workspace's name can be its folder's name on every platform, the rule the desktop
 * shell applies again before it creates the folder (`src-tauri/src/workspace/registry.rs`):
 * one path segment, no character a platform refuses, no trailing dot, no reserved device name.
 */
export type WorkspaceFolderNameProblem = 'empty' | 'invalid'

const REFUSED_CHARACTER = /[/\\<>:"|?*\p{Cc}]/u
const RESERVED_NAME = /^(con|prn|aux|nul|com[0-9]|lpt[0-9])$/i

export function workspaceFolderNameProblem(raw: string): WorkspaceFolderNameProblem | null {
  const name = raw.trim()
  if (!name) return 'empty'
  if (name === '.' || name === '..' || name.endsWith('.') || REFUSED_CHARACTER.test(name)) return 'invalid'
  if (new TextEncoder().encode(name).length > 255) return 'invalid'
  const stem = (name.split('.')[0] ?? name).trim()
  return RESERVED_NAME.test(stem) ? 'invalid' : null
}

/** The path the new workspace's folder will have: `location`, then `name`, with the location's separator. */
export function joinWorkspaceFolderPath(location: string, name: string): string {
  const separator = location.includes('\\') && !location.includes('/') ? '\\' : '/'
  const base = location.endsWith(separator) ? location.slice(0, -separator.length) : location
  return `${base}${separator}${name.trim()}`
}
