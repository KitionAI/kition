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

/**
 * Has the agents write in no document any more, once the step one is doing has ended; answers how to
 * let them go on, or `null` when that step does not end.
 */
export type DesktopLeavePause = () => Promise<(() => void) | null>

let guard: DesktopLeaveGuard | null = null
let pause: DesktopLeavePause | null = null
let hasUnsaved: () => boolean = () => false
const leaveTasks = new Set<() => Promise<unknown>>()

/** The longest the window waits for a task before it leaves anyway. */
const LEAVE_TASK_TIMEOUT_MS = 3000

/**
 * Registers the guard asked before the window leaves; answers its withdrawal. `unsaved` says
 * whether something is not saved that the person did not drop: once nothing can be edited any
 * more it is looked at again, and the guard asks again when it is so.
 */
export function setDesktopLeaveGuard(next: DesktopLeaveGuard, unsaved: () => boolean = () => false) {
  guard = next
  hasUnsaved = unsaved
  return () => {
    if (guard !== next) return
    guard = null
    hasUnsaved = () => false
  }
}

/**
 * Registers what keeps agents from writing from before the person is asked about quitting until Kition
 * quits or stays, so that nothing is edited after the answer; answers its withdrawal.
 */
export function setDesktopLeavePause(next: DesktopLeavePause) {
  pause = next
  return () => {
    if (pause === next) pause = null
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

/** Takes the page out of use, its editors' frames too; answers how to give it back. */
function holdPage() {
  const page = typeof document === 'undefined' ? null : document.body
  if (!page || page.hasAttribute('inert')) return () => undefined
  page.setAttribute('inert', '')
  // A kit's frame may have the keyboard.
  if (document.activeElement instanceof HTMLElement) document.activeElement.blur()
  return () => page.removeAttribute('inert')
}

/**
 * Asks whether the window may leave; a guard that fails keeps it (the edits are worth more). When
 * it may, the page is held (nothing in it can be edited), the usage state this window was storing
 * is stored (a save just made, also one the person chose in the guard's question, a milestone) and
 * the tasks registered with `onDesktopLeave` finish, at most a few seconds. What was edited while
 * the guard saved, or by an agent since, is asked about again. Kition may wait for its other windows
 * before it quits: then the agents write no more from before the question on. Answers how to give the
 * page back, or `null` when the window stays.
 */
async function holdToLeave(leave: DesktopLeave): Promise<(() => void) | null> {
  const resume = leave === 'quit' && pause ? await pause() : () => undefined
  if (!resume) return null
  while (await ask(leave)) {
    const release = holdPage()
    if (!hasUnsaved()) {
      await Promise.all([whenDesktopStateStored(), ...Array.from(leaveTasks, runLeaveTask)])
      if (!hasUnsaved()) {
        return () => {
          release()
          resume()
        }
      }
    }
    release()
  }
  resume()
  return null
}

/** Whether the window may leave now (`holdToLeave`); the page is in use again after it. */
export async function mayLeaveDesktop(leave: DesktopLeave) {
  const release = await holdToLeave(leave)
  release?.()
  return release !== null
}

let releaseHeld: (() => void) | null = null

/**
 * Leaves the window with `act` when it may (`holdToLeave`); answers whether it may. The page stays
 * held until it is gone: an edit made meanwhile would be lost. It is given back when `act` fails,
 * or by `stayInDesktop`.
 */
export async function leaveDesktop(leave: DesktopLeave, act: () => unknown) {
  const release = await holdToLeave(leave)
  if (!release) return false
  // Asked again while it is held, the page is given back by both.
  const earlier = releaseHeld
  releaseHeld = () => {
    earlier?.()
    release()
  }
  try {
    await act()
  } catch (error) {
    stayInDesktop()
    throw error
  }
  return true
}

/** The window does not leave after all: its page is in use again. */
export function stayInDesktop() {
  const release = releaseHeld
  releaseHeld = null
  release?.()
}
