import { beforeEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({
  showDesktopNotification: vi.fn(async () => undefined),
  settings: null as any,
}))

vi.mock('@/services/desktop', () => ({
  showDesktopNotification: mocks.showDesktopNotification,
  resolveApiURL: (path: string) => path,
}))
vi.mock('@/services/runtimeAuth', () => ({ runtimeFetch: vi.fn() }))
vi.mock('@/api/desktopNotifications', () => ({ dispatchLifecycleHook: vi.fn() }))
vi.mock('@/services/desktopSettings', async () => {
  const actual: any = await vi.importActual('@/services/desktopSettings')
  return { ...actual, loadDesktopSettings: vi.fn(async () => mocks.settings) }
})

import { createDefaultDesktopSettings } from '@/services/desktopSettings'

describe('notifyFromAgentEvent', () => {
  beforeEach(() => {
    vi.resetModules()
    mocks.showDesktopNotification.mockClear()
    mocks.settings = createDefaultDesktopSettings()
  })

  it('shows a system notification when an agent finishes or needs approval, as Settings says', async () => {
    const { ensureNotificationPolicyLoaded, notifyFromAgentEvent } = await import('./desktopNotifications')
    await ensureNotificationPolicyLoaded()
    expect(await notifyFromAgentEvent({ event_type: 'task.completed', label: 'Done' })).toBe(true)
    expect(await notifyFromAgentEvent({ event_type: 'user.input_needed', label: 'Run a command?' })).toBe(true)
    expect(await notifyFromAgentEvent({ event_type: 'tool.called' })).toBe(false)
    expect(mocks.showDesktopNotification).toHaveBeenCalledTimes(2)
    expect(mocks.showDesktopNotification).toHaveBeenLastCalledWith(expect.any(String), 'Run a command?')
  })

  it('follows a change in Settings without a restart', async () => {
    const { ensureNotificationPolicyLoaded, notifyFromAgentEvent } = await import('./desktopNotifications')
    await ensureNotificationPolicyLoaded()
    const off = { ...createDefaultDesktopSettings(), notifications: { systemNotifications: false, sound: false, showTips: true } }
    window.dispatchEvent(new CustomEvent('desktop-settings-updated', { detail: off }))
    expect(await notifyFromAgentEvent({ event_type: 'task.completed' })).toBe(false)
    expect(mocks.showDesktopNotification).not.toHaveBeenCalled()
  })

  it('plays a sound when the sound is on, also with the system notification off', async () => {
    const start = vi.fn()
    const node = () => ({ connect: vi.fn((next: unknown) => next), gain: { setValueAtTime: vi.fn(), exponentialRampToValueAtTime: vi.fn() }, frequency: { value: 0 }, start, stop: vi.fn() })
    class FakeAudioContext {
      currentTime = 0
      destination = {}
      createOscillator = node
      createGain = node
      close = vi.fn(async () => undefined)
    }
    vi.stubGlobal('AudioContext', FakeAudioContext)
    mocks.settings = { ...createDefaultDesktopSettings(), notifications: { systemNotifications: false, sound: true, showTips: true } }
    const { ensureNotificationPolicyLoaded, notifyFromAgentEvent } = await import('./desktopNotifications')
    await ensureNotificationPolicyLoaded()
    expect(await notifyFromAgentEvent({ event_type: 'task.failed', label: 'Stopped' })).toBe(true)
    expect(start).toHaveBeenCalled()
    expect(mocks.showDesktopNotification).not.toHaveBeenCalled()
    vi.unstubAllGlobals()
  })
})
