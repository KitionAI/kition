import { afterEach, describe, expect, it, vi } from 'vitest'

import { agentTerminalTheme, watchAgentTerminalTheme } from './agentTerminalTheme'

const root = document.documentElement

/** The scheme as Display settings switch it: the class and the tokens it brings. */
function scheme(name: 'light' | 'dark') {
  root.style.setProperty('--card', name === 'dark' ? '240 6% 12%' : '0 0% 100%')
  root.style.setProperty('--foreground', name === 'dark' ? '0 0% 95%' : '0 0% 10%')
  root.classList.toggle('dark', name === 'dark')
  root.dataset.desktopTheme = name
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 0))

afterEach(() => {
  scheme('light')
  root.style.removeProperty('--card')
  root.style.removeProperty('--foreground')
  delete root.dataset.desktopTheme
})

describe('agentTerminalTheme', () => {
  it('reads the card and text tokens of the scheme shown, and leaves a token not set to xterm', () => {
    scheme('light')
    expect(agentTerminalTheme()).toEqual({ background: 'hsl(0 0% 100%)', foreground: 'hsl(0 0% 10%)', cursor: 'hsl(0 0% 10%)' })
  })

  it('follows a switch to dark and back without a restart, and stops when asked', async () => {
    scheme('light')
    const changed = vi.fn()
    const stop = watchAgentTerminalTheme(agentTerminalTheme(), changed)
    scheme('dark')
    await flush()
    expect(changed).toHaveBeenLastCalledWith(expect.objectContaining({ background: 'hsl(240 6% 12%)', foreground: 'hsl(0 0% 95%)' }))
    // A class that changes no color (the switch's transition) redraws nothing.
    root.classList.add('theme-transitioning')
    await flush()
    expect(changed).toHaveBeenCalledTimes(1)
    scheme('light')
    await flush()
    expect(changed).toHaveBeenLastCalledWith(expect.objectContaining({ background: 'hsl(0 0% 100%)' }))
    stop()
    scheme('dark')
    await flush()
    expect(changed).toHaveBeenCalledTimes(2)
    root.classList.remove('theme-transitioning')
  })
})
