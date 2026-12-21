import i18next from 'i18next'
import { followKitConnections, mountedKitDocument } from './kitConnections'

/**
 * Commands kits asked Kition to run before their document closes (Kition Desktop host action
 * `document.beforeClose`, docs/kits.md): a PDF kit that removes hidden information when its
 * document closes asks for its own command here. Kition runs it as its own change on the person's
 * behalf (`ai/run` with `origin: "system"`, no undo step), saving the document, before the tab
 * closes or the window leaves; not when the person chose to drop the unsaved edits.
 */
type CloseHook = { command: string; params: Record<string, unknown> }

const hooks = new Map<string, CloseHook>()
let following: (() => void) | null = null

/** How long a hook may take before the tab closes without it. */
const HOOK_TIMEOUT_MS = 60_000

/** A command id as kits name them (`namespace.action`, lower camel case). */
const COMMAND_ID = /^[a-z][A-Za-z0-9]*(\.[a-z][A-Za-z0-9]*)+$/

/**
 * Registers `hook` for the document at `path` (`null` withdraws it). A hook lasts while that
 * document's editor is open in this window.
 */
export function setBeforeCloseHook(path: string, hook: CloseHook | null) {
  if (hook && !COMMAND_ID.test(hook.command)) throw new Error(`${hook.command} is not a command id`)
  following ??= followKitConnections((document) => () => {
    if (!mountedKitDocument(document.path)) hooks.delete(document.path)
  })
  if (hook) hooks.set(path, { command: hook.command, params: { ...hook.params } })
  else hooks.delete(path)
}

/** Whether the document at `path` asked for a command before it closes. */
export function hasBeforeCloseHook(path: string) {
  return hooks.has(path)
}

/**
 * Runs the before-close command of the document at `path`, if it asked for one: whether the tab
 * may close (`true` with none). A failure answers `false` once and drops the hook, so that the
 * person who closes again is not kept; `failed` tells them why.
 */
export async function runBeforeClose(path: string, failed: (message: string) => void): Promise<boolean> {
  const hook = hooks.get(path)
  const connection = mountedKitDocument(path)?.connection
  if (!hook || !connection) return true
  try {
    let timer: ReturnType<typeof setTimeout> | undefined
    const timeout = new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(new Error(i18next.t('kitHost.beforeCloseTimedOut', { ns: 'workspace' }))), HOOK_TIMEOUT_MS)
    })
    const run = connection.ai.run([{ command: hook.command, params: hook.params }], true, { origin: 'system', originLabel: i18next.t('kitHost.beforeClose', { ns: 'workspace' }) })
    const result = await Promise.race([run, timeout]).finally(() => clearTimeout(timer))
    const changed = result.completed.some((step) => step.changed)
    if (result.notRun || (changed && !result.saved)) throw new Error(i18next.t('kitHost.beforeCloseNotRun', { ns: 'workspace' }))
    return true
  } catch (error) {
    hooks.delete(path)
    failed(error instanceof Error ? error.message : String(error))
    return false
  }
}

/** Runs every open document's before-close command, as the window leaves: whether all ran. */
export async function runAllBeforeClose(failed: (message: string) => void) {
  const ran = await Promise.all([...hooks.keys()].map((path) => runBeforeClose(path, failed)))
  return ran.every(Boolean)
}
