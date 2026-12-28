import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { AppsInTerminal, AppsState } from '@/api/apps'

const api = vi.hoisted(() => ({ aiApps: vi.fn(), answerInTerminal: vi.fn() }))
const notify = vi.hoisted(() => ({ success: vi.fn(), error: vi.fn() }))
const settings = vi.hoisted(() => ({ openSettings: vi.fn() }))
vi.mock('@/api/apps', () => api)
vi.mock('@/features/settings/public', () => settings)
vi.mock('@/lib/notify', () => ({ notify }))
// The gate has its own tests: here every moment is a quiet one.
vi.mock('@/features/proactive/public', () => ({
  requestReservedProactiveSurface: (_id: string, surface: { reserve: () => Promise<boolean>; show: () => void; decline: () => void }) => {
    void surface.reserve().then((mine) => (mine ? surface.show() : surface.decline()))
    return { release: vi.fn() }
  },
}))

import { expectMatchesContract } from '@/test/contracts'
import { LOOK_AGAIN_MS, TerminalPrompt } from './TerminalPrompt'

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })

const PATH = '/Users/ana/.kition/desktop/bin/kition'

function answer(inTerminal: AppsInTerminal['state'] = 'unasked', change: Partial<AppsState> = {}): AppsState {
  const state: AppsState = {
    command: { state: 'placed', path: PATH, version: '1.2.0', offBy: null, problem: null, other: null },
    typed: 'none',
    terminal: null,
    inTerminal: { state: inTerminal, files: ['/Users/ana/.zshrc'], byHand: 'export PATH' },
    apps: [],
    ...change,
  }
  expectMatchesContract(state, 'apps')
  return state
}

let container: HTMLDivElement
let root: Root | null = null
const card = () => document.querySelector<HTMLElement>('[data-testid="terminal-prompt"]')
const button = (label: string) => [...card()!.querySelectorAll('button')].find((one) => one.textContent === label)!

async function settle(work: () => void = () => {}) {
  await act(async () => {
    work()
    for (let i = 0; i < 12; i += 1) await Promise.resolve()
  })
}

async function start(state: AppsState) {
  api.aiApps.mockResolvedValue(state)
  await settle(() => {
    root = createRoot(container)
    root.render(createElement(TerminalPrompt))
  })
}

beforeEach(() => {
  vi.clearAllMocks()
  container = document.body.appendChild(document.createElement('div'))
  vi.stubGlobal('__KITION_DESKTOP__', { oneInstall: true })
  api.answerInTerminal.mockResolvedValue(answer('on', { typed: 'own' }))
})

afterEach(async () => {
  vi.useRealTimers()
  await settle(() => root?.unmount())
  root = null
  container.remove()
  vi.unstubAllGlobals()
})

describe('the question whether a terminal is to find kition', () => {
  it('turns it on with one click, and says what to do then', async () => {
    await start(answer())
    expect(card()!.textContent).toContain('No password is needed')
    await settle(() => button('Turn on').click())
    expect(api.answerInTerminal.mock.calls).toEqual([[true]])
    expect(notify.success).toHaveBeenCalledWith('Done. Open a new terminal and type kition.')
    expect(card()).toBeNull()
  })

  it('keeps a no, and says nothing more', async () => {
    await start(answer())
    await settle(() => button('No thanks').click())
    expect(api.answerInTerminal.mock.calls).toEqual([[false]])
    expect(notify.success).not.toHaveBeenCalled()
    expect(card()).toBeNull()
  })

  it('says nothing of a yes that came after a no in another window', async () => {
    api.answerInTerminal.mockResolvedValue(answer('off'))
    await start(answer())
    await settle(() => button('Turn on').click())
    expect(notify.success).not.toHaveBeenCalled()
  })

  it('leads to Settings when the computer refused it', async () => {
    api.answerInTerminal.mockRejectedValue(new Error('409'))
    await start(answer())
    await settle(() => button('Turn on').click())
    const [said, { action }] = notify.error.mock.calls[0]
    expect(said).toBe('Kition could not set up your terminal.')
    action.onClick()
    expect(settings.openSettings).toHaveBeenCalledWith({ page: 'apps' })
  })

  it.each([
    ['the person answered before', answer('off')],
    ['it is on', answer('on', { typed: 'own' })],
    ['Kition does not know the terminal', answer('unknown')],
    ['the terminal has a kition', answer('unasked', { typed: 'other', terminal: { path: '/opt/kition', version: null, npm: false, older: false } })],
    ['no command is there', answer('unasked', { command: { state: 'off', path: null, version: null, offBy: 'person', problem: null, other: null } })],
  ])('is not asked when %s', async (_why, state) => {
    await start(state)
    expect(card()).toBeNull()
  })

  it('is not asked by a Kition that brings no command', async () => {
    vi.stubGlobal('__KITION_DESKTOP__', { oneInstall: false })
    await start(answer())
    expect(api.aiApps).not.toHaveBeenCalled()
    expect(card()).toBeNull()
  })

  it('waits until the command is in place', async () => {
    vi.useFakeTimers()
    await start(answer('unasked', { command: { state: 'placing', path: null, version: null, offBy: null, problem: null, other: null } }))
    expect(card()).toBeNull()
    api.aiApps.mockResolvedValue(answer())
    await act(async () => { await vi.advanceTimersByTimeAsync(LOOK_AGAIN_MS) })
    expect(card()).not.toBeNull()
  })

  it('goes once it was answered in another window', async () => {
    await start(answer())
    api.aiApps.mockResolvedValue(answer('off'))
    await settle(() => { window.dispatchEvent(new Event('focus')) })
    expect(card()).toBeNull()
    expect(api.answerInTerminal).not.toHaveBeenCalled()
  })
})
