import { afterEach, describe, expect, it, vi } from 'vitest'

import { leaveDesktop, mayLeaveDesktop, onDesktopLeave, setDesktopLeaveGuard, setDesktopLeavePause, stayInDesktop } from './desktopLeave'

let withdraw: (() => void) | null = null

afterEach(() => {
  withdraw?.()
  withdraw = null
  vi.restoreAllMocks()
})

describe('desktopLeave', () => {
  it('lets the window leave when no guard is registered', async () => {
    await expect(mayLeaveDesktop('quit')).resolves.toBe(true)
  })

  it('asks the guard, with what is leaving', async () => {
    const guard = vi.fn(async () => false)
    withdraw = setDesktopLeaveGuard(guard)
    await expect(mayLeaveDesktop('close')).resolves.toBe(false)
    expect(guard).toHaveBeenCalledWith('close')
  })

  it('stays when the guard fails', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    withdraw = setDesktopLeaveGuard(async () => {
      throw new Error('broken')
    })
    await expect(mayLeaveDesktop('reload')).resolves.toBe(false)
  })

  it('a withdrawn guard is no longer asked, and withdrawing an older one keeps the newer', async () => {
    const first = setDesktopLeaveGuard(async () => false)
    withdraw = setDesktopLeaveGuard(async () => false)
    first()
    await expect(mayLeaveDesktop('quit')).resolves.toBe(false)
    withdraw()
    withdraw = null
    await expect(mayLeaveDesktop('quit')).resolves.toBe(true)
  })

  it('finishes the tasks registered for leaving once the window may leave, and only then', async () => {
    let finished = false
    const task = vi.fn(async () => {
      await Promise.resolve()
      finished = true
    })
    const withdrawTask = onDesktopLeave(task)
    withdraw = setDesktopLeaveGuard(async () => false)
    await expect(mayLeaveDesktop('quit')).resolves.toBe(false)
    expect(task).not.toHaveBeenCalled()

    withdraw()
    withdraw = null
    await expect(mayLeaveDesktop('quit')).resolves.toBe(true)
    expect(finished).toBe(true)

    withdrawTask()
    task.mockClear()
    await mayLeaveDesktop('quit')
    expect(task).not.toHaveBeenCalled()
  })

  it('asks again about what was edited while the guard saved, and about what an agent edits after that', async () => {
    const unsaved = [true, false, true, false, false]
    const guard = vi.fn(async () => {
      // Nothing is held while the person is asked.
      expect(document.body.hasAttribute('inert')).toBe(false)
      return true
    })
    const looks: boolean[] = []
    withdraw = setDesktopLeaveGuard(guard, () => {
      looks.push(document.body.hasAttribute('inert'))
      return unsaved.shift() ?? false
    })
    await expect(mayLeaveDesktop('quit')).resolves.toBe(true)
    expect(guard).toHaveBeenCalledTimes(3)
    expect(looks, 'each look is at a page that nothing can edit').toEqual([true, true, true, true, true])
  })

  it('keeps the page from being edited until the window is gone, or stays after all', async () => {
    const editor = document.body.appendChild(document.createElement('input'))
    editor.focus()
    const inert = () => document.body.hasAttribute('inert')
    try {
      const act = vi.fn(() => expect(inert()).toBe(true))
      await expect(leaveDesktop('quit', act)).resolves.toBe(true)
      expect(act).toHaveBeenCalledOnce()
      expect(inert()).toBe(true)
      expect(document.activeElement).not.toBe(editor)
      stayInDesktop()
      expect(inert()).toBe(false)

      await expect(leaveDesktop('close', () => Promise.reject(new Error('no window')))).rejects.toThrow('no window')
      expect(inert()).toBe(false)

      act.mockClear()
      withdraw = setDesktopLeaveGuard(async () => false)
      await expect(leaveDesktop('quit', act)).resolves.toBe(false)
      expect(act).not.toHaveBeenCalled()
      expect(inert()).toBe(false)
    } finally {
      editor.remove()
    }
  })

  it('has the agents wait from before the person is asked until Kition stays, and only for a quit', async () => {
    const seen: string[] = []
    const withdrawPause = setDesktopLeavePause(async () => {
      seen.push('pause')
      return () => void seen.push('resume')
    })
    withdraw = setDesktopLeaveGuard(async (leave) => {
      seen.push(`ask ${leave}`)
      return seen.length > 3
    })
    try {
      await expect(leaveDesktop('quit', () => undefined)).resolves.toBe(false)
      expect(seen).toEqual(['pause', 'ask quit', 'resume'])
      seen.push('next')
      await expect(leaveDesktop('quit', () => undefined)).resolves.toBe(true)
      // Asked again while the page is held: both holds end with the one answer.
      await expect(leaveDesktop('quit', () => undefined)).resolves.toBe(true)
      expect(seen.slice(4)).toEqual(['pause', 'ask quit', 'pause', 'ask quit'])
      expect(document.body.hasAttribute('inert')).toBe(true)
      stayInDesktop()
      expect(seen.slice(8)).toEqual(['resume', 'resume'])
      expect(document.body.hasAttribute('inert')).toBe(false)

      seen.splice(0, seen.length, '1', '2', '3')
      await expect(mayLeaveDesktop('reload')).resolves.toBe(true)
      expect(seen.slice(3)).toEqual(['ask reload'])
    } finally {
      withdrawPause()
    }
  })

  it('stays, and asks nothing, when an agent does not end its step', async () => {
    const guard = vi.fn(async () => true)
    withdraw = setDesktopLeaveGuard(guard)
    const withdrawPause = setDesktopLeavePause(async () => null)
    try {
      await expect(mayLeaveDesktop('quit')).resolves.toBe(false)
      expect(guard).not.toHaveBeenCalled()
    } finally {
      withdrawPause()
    }
  })

  it('leaves when a task fails, and does not wait more than 3 s for one that hangs', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const withdrawFailing = onDesktopLeave(async () => {
      throw new Error('runtime gone')
    })
    await expect(mayLeaveDesktop('close')).resolves.toBe(true)
    withdrawFailing()

    vi.useFakeTimers()
    const withdrawHanging = onDesktopLeave(() => new Promise(() => undefined))
    const leaving = mayLeaveDesktop('close')
    await vi.advanceTimersByTimeAsync(3000)
    await expect(leaving).resolves.toBe(true)
    withdrawHanging()
    vi.useRealTimers()
  })
})
