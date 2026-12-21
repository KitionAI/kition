import { whenDesktopStateStored } from '@/services/desktopState'

/**
 * Leaving the desktop window: closing it, quitting Kition, or reloading the page. Each would drop
 * the edits that live only in open editors (a kit document's unsaved edits), so the shell asks the
 * renderer first and the screen that holds those editors registers a guard that may ask the
 * person. Without a guard the window leaves at once.
 */
export type DesktopLeave = 'close' | 'quit' | 'reload'

/** Answers whether the window may leave now (`true`), after asking the person when it must. */
export type DesktopLeaveGuard = (leave: DesktopLeave) => Promise<boolean>

let guard: DesktopLeaveGuard | null = null
const leaveTasks = new Set<() => Promise<unknown>>()

/** The longest the window waits for a task before it leaves anyway. */
const LEAVE_TASK_TIMEOUT_MS = 3000

/** Registers the guard asked before the window leaves; answers its withdrawal. */
export function setDesktopLeaveGuard(next: DesktopLeaveGuard) {
  guard = next
  return () => {
    if (guard === next) guard = null
  }
}

/** The guard's answer; a guard that fails keeps the window (the edits are worth more). */
async function ask(leave: DesktopLeave) {
  if (!guard) return true
  try {
    return await guard(leave)
  } catch (error) {
    console.warn('[desktop] could not ask before leaving; staying', error)
    return false
  }
}

/**
 * Registers work to finish once the window is leaving (after the guard let it), such as a chat's
 * delete that waits for its Undo; answers its withdrawal. The window waits up to 3 s for each.
 */
export function onDesktopLeave(task: () => Promise<unknown>) {
  leaveTasks.add(task)
  return () => {
    leaveTasks.delete(task)
  }
}

function runLeaveTask(task: () => Promise<unknown>) {
  return new Promise<void>((resolve) => {
    const timer = setTimeout(resolve, LEAVE_TASK_TIMEOUT_MS)
    void Promise.resolve()
      .then(task)
      .catch((error: unknown) => console.warn('[desktop] a task before leaving failed', error))
      .finally(() => {
        clearTimeout(timer)
        resolve()
      })
  })
}

/**
 * Whether the window may leave now; a guard that fails keeps it (the edits are worth more). Before
 * it leaves, the usage state this window was storing is stored (a save just made, also one the
 * person chose in the guard's question, a milestone) and the tasks registered with
 * `onDesktopLeave` finish, at most a few seconds. Nothing in the window can be edited during that
 * wait (the page is inert), so no edit is made after the guard answered.
 */
export async function mayLeaveDesktop(leave: DesktopLeave) {
  if (!(await ask(leave))) return false
  const page = typeof document === 'undefined' ? null : document.body
  const inertBefore = page?.hasAttribute('inert') ?? true
  page?.setAttribute('inert', '')
  try {
    await Promise.all([whenDesktopStateStored(), ...Array.from(leaveTasks, runLeaveTask)])
  } finally {
    // Back as it was, in case the window does not leave after all (its close or quit failed).
    if (!inertBefore) page?.removeAttribute('inert')
  }
  return true
}

/** The menu actions the shell sends the renderer for leaving (`src-tauri/src/menu.rs`). */
export const LEAVE_MENU_ACTIONS: Readonly<Record<string, Exclude<DesktopLeave, 'close'>>> = { quit: 'quit', 'reload-window': 'reload' }
