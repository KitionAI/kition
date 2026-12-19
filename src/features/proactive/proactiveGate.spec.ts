import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { createProactiveGate, TYPING_QUIET_MS } from './proactiveGate'

function testGate() {
  const clock = { now: 10_000 }
  const modal = { open: false }
  const timers: Array<{ at: number; run: () => void; cancelled: boolean }> = []
  const gate = createProactiveGate({
    now: () => clock.now,
    modalOpen: () => modal.open,
    schedule: (run, ms) => {
      const timer = { at: clock.now + ms, run, cancelled: false }
      timers.push(timer)
      return () => {
        timer.cancelled = true
      }
    },
  })
  /** Moves the clock and runs the timers due. */
  const advance = (ms: number) => {
    clock.now += ms
    for (const timer of [...timers]) {
      if (!timer.cancelled && timer.at <= clock.now) {
        timer.cancelled = true
        timer.run()
      }
    }
  }
  return { gate, clock, modal, advance }
}

describe('isQuietMoment', () => {
  it('is quiet with nothing open and no typing', () => {
    expect(testGate().gate.isQuietMoment()).toBe(true)
  })

  it('is not quiet while a modal is open', () => {
    const { gate, modal } = testGate()
    modal.open = true
    expect(gate.isQuietMoment()).toBe(false)
    modal.open = false
    expect(gate.isQuietMoment()).toBe(true)
  })

  it.each(['settings', 'onboarding', 'agent'] as const)('is not quiet while %s is busy', (reason) => {
    const { gate } = testGate()
    const release = gate.markBusy(reason)
    const again = gate.markBusy(reason)
    expect(gate.isQuietMoment()).toBe(false)
    release()
    release()
    expect(gate.isQuietMoment()).toBe(false)
    again()
    expect(gate.isQuietMoment()).toBe(true)
  })

  it('is quiet again 1.2 s after the last key press', () => {
    const { gate, advance } = testGate()
    expect(TYPING_QUIET_MS).toBe(1200)
    gate.noteInput()
    expect(gate.isQuietMoment()).toBe(false)
    advance(1199)
    expect(gate.isQuietMoment()).toBe(false)
    advance(1)
    expect(gate.isQuietMoment()).toBe(true)
  })
})

describe('requestSurface', () => {
  it('shows a surface at once in a quiet moment', () => {
    const { gate } = testGate()
    const show = vi.fn()
    const handle = gate.requestSurface('tip', show)
    expect(show).toHaveBeenCalledTimes(1)
    expect(handle.shown).toBe(true)
    expect(gate.shownSurface()).toBe('tip')
  })

  it('shows one surface at a time, the next after the first is released', () => {
    const { gate } = testGate()
    const showTip = vi.fn()
    const showStar = vi.fn()
    const tip = gate.requestSurface('tip', showTip)
    const star = gate.requestSurface('star', showStar)
    expect(showStar).not.toHaveBeenCalled()
    expect(star.shown).toBe(false)

    tip.release()
    expect(tip.shown).toBe(false)
    expect(showStar).toHaveBeenCalledTimes(1)
    expect(gate.shownSurface()).toBe('star')
    star.release()
    expect(gate.shownSurface()).toBeNull()
  })

  it('answers the same handle for an id already waiting or shown', () => {
    const { gate } = testGate()
    const first = gate.requestSurface('tip', vi.fn())
    const second = vi.fn()
    expect(gate.requestSurface('tip', second)).toBe(first)
    expect(second).not.toHaveBeenCalled()
  })

  it('waits for the end of typing, then shows', () => {
    const { gate, advance } = testGate()
    gate.noteInput()
    const show = vi.fn()
    gate.requestSurface('tip', show)
    expect(show).not.toHaveBeenCalled()
    advance(TYPING_QUIET_MS)
    expect(show).toHaveBeenCalledTimes(1)
  })

  it('waits while a modal is open and shows once it closed', () => {
    const { gate, modal, advance } = testGate()
    modal.open = true
    const show = vi.fn()
    gate.requestSurface('tip', show)
    advance(5000)
    expect(show).not.toHaveBeenCalled()
    modal.open = false
    advance(500)
    expect(show).toHaveBeenCalledTimes(1)
  })

  it('shows as soon as the last busy reason ends', () => {
    const { gate } = testGate()
    const agent = gate.markBusy('agent')
    const show = vi.fn()
    gate.requestSurface('star', show)
    expect(show).not.toHaveBeenCalled()
    agent()
    expect(show).toHaveBeenCalledTimes(1)
  })

  it('never shows a surface withdrawn while it waited', () => {
    const { gate, advance } = testGate()
    const settings = gate.markBusy('settings')
    const show = vi.fn()
    gate.requestSurface('tip', show).release()
    settings()
    advance(5000)
    expect(show).not.toHaveBeenCalled()
    expect(gate.shownSurface()).toBeNull()
  })

  it('gives the place up when a surface fails to show', () => {
    const { gate } = testGate()
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const broken = gate.requestSurface('broken', () => {
      throw new Error('no card')
    })
    expect(broken.shown).toBe(false)
    const show = vi.fn()
    gate.requestSurface('tip', show)
    expect(show).toHaveBeenCalledTimes(1)
  })
})

describe('the app gate', () => {
  afterEach(() => {
    document.body.innerHTML = ''
    vi.useRealTimers()
    vi.resetModules()
  })

  it('reads open modal dialogs from the page and key presses from the window', async () => {
    vi.useFakeTimers()
    const { isQuietMoment, requestProactiveSurface, noteProactiveInput } = await import('./public')
    expect(isQuietMoment()).toBe(true)

    const dialog = document.createElement('div')
    dialog.setAttribute('role', 'dialog')
    dialog.setAttribute('aria-modal', 'true')
    document.body.append(dialog)
    expect(isQuietMoment()).toBe(false)
    const show = vi.fn()
    const handle = requestProactiveSurface('tip', show)
    vi.advanceTimersByTime(2000)
    expect(show).not.toHaveBeenCalled()

    dialog.remove()
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'a' }))
    vi.advanceTimersByTime(1000)
    expect(show).not.toHaveBeenCalled()
    vi.advanceTimersByTime(TYPING_QUIET_MS)
    expect(show).toHaveBeenCalledTimes(1)
    handle.release()

    noteProactiveInput()
    expect(isQuietMoment()).toBe(false)
  })

  it('keeps surfaces away while a component holds a busy reason', async () => {
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
    const { isQuietMoment, useProactiveBusy } = await import('./public')
    function Probe({ open }: { open: boolean }) {
      useProactiveBusy('settings', open)
      return null
    }
    const root = createRoot(document.body.appendChild(document.createElement('div')))
    await act(async () => root.render(createElement(Probe, { open: true })))
    expect(isQuietMoment()).toBe(false)
    await act(async () => root.render(createElement(Probe, { open: false })))
    expect(isQuietMoment()).toBe(true)
    await act(async () => root.render(createElement(Probe, { open: true })))
    await act(async () => root.unmount())
    expect(isQuietMoment()).toBe(true)
  })
})
