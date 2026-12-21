import { afterEach, describe, expect, it, vi } from 'vitest'

import { mayLeaveDesktop, onDesktopLeave, setDesktopLeaveGuard } from './desktopLeave'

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
