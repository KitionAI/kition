import { afterEach, describe, expect, it, vi } from 'vitest'

async function freshRuntime() {
  vi.resetModules()
  return import('./runtime')
}

afterEach(() => {
  delete (window as { kitionDesktop?: unknown }).kitionDesktop
})

describe('a Help row chosen while no window was open', () => {
  it('reaches the first handler still registered once the page runs, once', async () => {
    const TakeMenuAction = vi.fn(async () => 'help.gettingStarted')
    window.kitionDesktop = { EventsOn: () => () => undefined, TakeMenuAction } as never
    const { registerDesktopMenuHandler } = await freshRuntime()
    const first = vi.fn()
    const second = vi.fn()
    // The first registration ends before the row arrives (React runs a new effect twice in development).
    registerDesktopMenuHandler(first)()
    const stop = registerDesktopMenuHandler(second)
    await vi.waitFor(() => expect(second).toHaveBeenCalledWith({ action: 'help.gettingStarted' }))
    const later = vi.fn()
    registerDesktopMenuHandler(later)
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(first).not.toHaveBeenCalled()
    expect(second).toHaveBeenCalledTimes(1)
    expect(later).not.toHaveBeenCalled()
    expect(TakeMenuAction).toHaveBeenCalledTimes(1)
    stop()
  })

  it('reaches no handler when none was chosen', async () => {
    window.kitionDesktop = { EventsOn: () => () => undefined, TakeMenuAction: async () => null } as never
    const { registerDesktopMenuHandler } = await freshRuntime()
    const handler = vi.fn()
    registerDesktopMenuHandler(handler)
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(handler).not.toHaveBeenCalled()
  })
})
