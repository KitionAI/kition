import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { AppsApp, AppsCommand, AppsState, AppsTerminal } from '@/api/apps'

const api = vi.hoisted(() => ({ aiApps: vi.fn(), retryAppsCommand: vi.fn(), setAppsCommand: vi.fn() }))
vi.mock('@/api/apps', () => api)
vi.mock('@/features/agent/public', () => ({ AgentLogo: () => null }))

import { expectMatchesContract } from '@/test/contracts'
import { AiAppsSettings } from './AiAppsSettings'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const PATH = '/Users/ana/.kition/desktop/bin/kition'
const placed: AppsCommand = { state: 'placed', path: PATH, version: '1.2.0', offBy: null, problem: null, other: null }
const cursor: AppsApp = { id: 'cursor', name: 'Cursor', line: `${PATH} agent add cursor --scope user --app cursor`, used: null }

function answer(command: Partial<AppsCommand> = {}, apps: AppsApp[] = [cursor], terminal: AppsTerminal | null = null): AppsState {
  const state = { command: { ...placed, ...command }, terminal, apps }
  expectMatchesContract(state, 'apps')
  return state
}

const refusedCommand = {
  state: 'failed', path: null, version: null,
  problem: { kind: 'run', path: `${PATH}.exe`, why: 'blocked by group policy' },
} as const

let container: HTMLDivElement
let root: Root | null = null
const writeText = vi.fn()

const find = (id: string) => container.querySelector<HTMLElement>(`[data-testid="${id}"]`)
const text = () => container.textContent ?? ''

async function settle(work: () => void = () => {}) {
  await act(async () => {
    work()
    for (let i = 0; i < 8; i += 1) await Promise.resolve()
  })
}

async function mount(state: AppsState) {
  api.aiApps.mockResolvedValue(state)
  await settle(() => {
    root = createRoot(container)
    root.render(createElement(AiAppsSettings))
  })
}

beforeEach(() => {
  vi.clearAllMocks()
  container = document.body.appendChild(document.createElement('div'))
  writeText.mockResolvedValue(undefined)
  vi.stubGlobal('navigator', Object.assign(Object.create(navigator), { clipboard: { writeText } }))
})

afterEach(async () => {
  vi.useRealTimers()
  await settle(() => root?.unmount())
  root = null
  container.remove()
  vi.unstubAllGlobals()
})

describe('Settings, AI apps', () => {
  it('shows where the command is and copies it, and the line of an app', async () => {
    await mount(answer())
    expect(text()).toContain('The kition command is in place')
    expect(find('ai-apps-path')!.textContent).toBe(PATH)
    await settle(() => find('ai-apps-path-copy')!.click())
    expect(writeText).toHaveBeenLastCalledWith(PATH)
    expect(find('ai-apps-path-copy')!.textContent).toBe('Copied')

    expect(find('ai-app-line')!.textContent).toBe(cursor.line)
    expect(find('ai-app-line-copy')!.getAttribute('aria-label')).toContain('Cursor')
    await settle(() => find('ai-app-line-copy')!.click())
    expect(writeText).toHaveBeenLastCalledWith(cursor.line)
    expect(find('ai-apps-problem')).toBeNull()
  })

  it('says that an app used the command only once it did, when the person comes back', async () => {
    await mount(answer())
    expect(find('ai-app-used')).toBeNull()

    api.aiApps.mockResolvedValue(answer({}, [{ ...cursor, used: Date.now() - 5000 }]))
    await settle(() => { window.dispatchEvent(new Event('focus')) })
    expect(find('ai-app-used')!.textContent).toBe('Used · just now')

    for (const [hours, when] of [[3, '3 hours ago'], [24, 'yesterday']] as const) {
      api.aiApps.mockResolvedValue(answer({}, [{ ...cursor, used: Date.now() - hours * 3_600_000 - 1000 }]))
      await settle(() => { window.dispatchEvent(new Event('focus')) })
      expect(find('ai-app-used')!.textContent).toBe(`Used · ${when}`)
    }
  })

  it('gives the reason of the computer when it refused the command, and tries again', async () => {
    await mount(answer(refusedCommand, [{ ...cursor, line: null }]))
    const problem = find('ai-apps-problem')!
    expect(problem.getAttribute('role')).toBe('alert')
    expect(problem.textContent).toContain('blocked by group policy')
    expect(problem.textContent).toContain(`Allow ${PATH}.exe to run`)
    expect(problem.textContent).toContain('Kition itself works as usual.')
    expect(find('ai-apps-path')).toBeNull()
    expect(find('ai-app-line')).toBeNull()
    expect(text()).toContain('Its line appears here')

    let done: (state: AppsState) => void = () => {}
    api.retryAppsCommand.mockReturnValue(new Promise((resolve) => { done = resolve }))
    await settle(() => find('ai-apps-retry')!.click())
    expect(find('ai-apps-problem')).toBeNull()
    expect(text()).toContain('Putting the kition command in place')
    await settle(() => done(answer()))
    expect(find('ai-apps-path')!.textContent).toBe(PATH)
  })

  it('keeps the earlier command in view when only its update was refused', async () => {
    await mount(answer({ ...refusedCommand, path: PATH, version: '1.1.0' }))
    expect(find('ai-apps-problem')).not.toBeNull()
    expect(text()).toContain('Version 1.1.0 from before still works')
    expect(find('ai-app-line')).not.toBeNull()
  })

  it('turns the command off and on; a refused change is undone and says why', async () => {
    await mount(answer())
    const toggle = () => find('ai-apps-switch')!
    expect(toggle().getAttribute('aria-checked')).toBe('true')
    api.setAppsCommand.mockResolvedValue(answer({ state: 'off', path: null, version: null, offBy: 'person' }, [{ ...cursor, line: null }]))
    await settle(() => toggle().click())
    expect(api.setAppsCommand).toHaveBeenCalledWith(false)
    expect(toggle().getAttribute('aria-checked')).toBe('false')
    expect(text()).toContain('The kition command is turned off')

    api.setAppsCommand.mockRejectedValue(new Error('the disk is full'))
    await settle(() => toggle().click())
    expect(api.setAppsCommand).toHaveBeenLastCalledWith(true)
    expect(toggle().getAttribute('aria-checked')).toBe('false')
    expect(text()).toContain('the disk is full')
  })

  it('leaves the switch to the environment that turned the command off', async () => {
    await mount(answer({ state: 'off', path: null, version: null, offBy: 'environment' }, []))
    expect(find('ai-apps-switch')!.hasAttribute('disabled')).toBe(true)
    expect(text()).toContain('KITION_NO_COMMAND')
  })

  it('says what to do when no app is on the computer', async () => {
    await mount(answer({}, []))
    expect(find('ai-apps-none')!.textContent).toContain('After you install one')
  })

  it('names another Kition that provides the command, and a build without one', async () => {
    await mount(answer({ other: '/Applications/Kition Beta.app' }))
    expect(text()).toContain('Another Kition provides the command now: /Applications/Kition Beta.app')
    api.aiApps.mockResolvedValue(answer({ state: 'absent', path: null, version: null }))
    await settle(() => { window.dispatchEvent(new Event('focus')) })
    expect(text()).toContain('This Kition does not bring the kition command')
    expect(find('ai-apps-switch')).toBeNull()
  })

  it('says what kition is in a terminal: none, or one of npm that is older', async () => {
    await mount(answer())
    expect(find('ai-apps-npm')!.textContent).toBe('npm install -g @kition/cli')

    api.aiApps.mockResolvedValue(answer({}, [cursor], { path: '/usr/local/bin/kition', version: '1.1.0', npm: true, older: true }))
    await settle(() => { window.dispatchEvent(new Event('focus')) })
    const said = find('ai-apps-terminal')!.textContent
    expect(said).toContain('version 1.1.0, installed with npm')
    expect(said).toContain('Kition brings version 1.2.0. Both work.')
    expect(said).toContain('kition kit upgrade')

    api.aiApps.mockResolvedValue(answer({}, [cursor], { path: '/opt/kition', version: '1.3.0', npm: false, older: false }))
    await settle(() => { window.dispatchEvent(new Event('focus')) })
    expect(find('ai-apps-terminal')!.textContent).toContain('version 1.3.0: /opt/kition')
    expect(find('ai-apps-terminal')!.textContent).not.toContain('kition kit upgrade')
  })

  it('reads again while the command is being put in place, and stops when it is', async () => {
    vi.useFakeTimers()
    await mount(answer({ state: 'placing', path: null, version: null }))
    expect(text()).toContain('Putting the kition command in place')
    api.aiApps.mockResolvedValue(answer())
    await settle(() => { vi.advanceTimersByTime(1000) })
    expect(find('ai-apps-path')).not.toBeNull()
    const read = api.aiApps.mock.calls.length
    await settle(() => { vi.advanceTimersByTime(5000) })
    expect(api.aiApps.mock.calls.length).toBe(read)
  })

  it('offers to read again when nothing could be read', async () => {
    api.aiApps.mockRejectedValue(new Error('no runtime'))
    await settle(() => {
      root = createRoot(container)
      root.render(createElement(AiAppsSettings))
    })
    const again = container.querySelector<HTMLButtonElement>('[role="alert"] button')!
    api.aiApps.mockResolvedValue(answer())
    await settle(() => again.click())
    expect(find('ai-apps-path')).not.toBeNull()
  })
})
