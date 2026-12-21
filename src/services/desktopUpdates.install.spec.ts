import { afterEach, describe, expect, it, vi } from 'vitest'
import { setDesktopLeaveGuard } from './desktopLeave'
import { installUpdate } from './desktopUpdates'

const UpdatesInstall = vi.fn(async () => undefined)

afterEach(() => {
  delete (globalThis as { kitionDesktop?: unknown }).kitionDesktop
  UpdatesInstall.mockClear()
})

describe('installing the downloaded update', () => {
  it('asks first, as quitting does, and installs nothing when the person keeps their unsaved edits', async () => {
    Object.assign(globalThis, { kitionDesktop: { UpdatesInstall } })
    const guard = vi.fn(async () => false)
    const stop = setDesktopLeaveGuard(guard)
    try {
      await installUpdate()
      expect(guard).toHaveBeenCalledWith('quit')
      expect(UpdatesInstall).not.toHaveBeenCalled()

      guard.mockResolvedValue(true)
      await installUpdate()
      expect(UpdatesInstall).toHaveBeenCalledOnce()
    } finally {
      stop()
    }
  })
})
