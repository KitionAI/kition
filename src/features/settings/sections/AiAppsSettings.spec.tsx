import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { AppsApp, AppsCommand, AppsState, AppsTerminal } from '@/api/apps'

const api = vi.hoisted(() => ({ aiApps: vi.fn(), retryAppsCommand: vi.fn(), setAppsCommand: vi.fn(), setInTerminal: vi.fn() }))
vi.mock('@/api/apps', () => api)
vi.mock('@/features/agent/public', () => ({ AgentLogo: () => null }))

import { expectMatchesContract } from '@/test/contracts'
import { AiAppsSettings } from './AiAppsSettings'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const PATH = '/Users/ana/.kition/desktop/bin/kition'
const placed: AppsCommand = { state: 'placed', path: PATH, version: '1.2.0', offBy: null, problem: null, other: null }
const cursor: AppsApp = { id: 'cursor', name: 'Cursor', line: `${PATH} agent add cursor --scope user --app cursor`, used: null }

function answer(
  command: Partial<AppsCommand> = {},
  apps: AppsApp[] = [cursor],
  terminal: AppsTerminal | null = null,
  typed: AppsState['typed'] = terminal ? 'other' : 'none',
): AppsState {
  const state = { command: { ...placed, ...command }, typed, terminal, apps }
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

  it('says that it copied only when it did', async () => {
    await mount(answer())
    writeText.mockRejectedValueOnce(new Error('not allowed'))
    await settle(() => find('ai-app-line-copy')!.click())
    expect(find('ai-app-line-copy')!.textContent).toBe('Copy')
    expect(container.querySelector('.settings-copy-failed')!.textContent).toContain('copy it yourself')
    await settle(() => find('ai-app-line-copy')!.click())
    expect(find('ai-app-line-copy')!.textContent).toBe('Copied')
    expect(container.querySelector('.settings-copy-failed')).toBeNull()

    // A web view without the clipboard, whose older way copies nothing either.
    vi.stubGlobal('navigator', Object.assign(Object.create(navigator), { clipboard: undefined }))
    await settle(() => find('ai-apps-path-copy')!.click())
    expect(find('ai-apps-path-copy')!.textContent).toBe('Copy')
    expect(container.querySelector('.settings-copy-failed')).not.toBeNull()
  })

  it('says no more of a call than the note of this hour does', async () => {
    await mount(answer({}, [{ ...cursor, used: Date.now() - 40 * 60_000 }]))
    expect(find('ai-app-used')!.textContent).toBe('Used · in the last hour')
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

  it('says that the command could not be taken away, and whether it is off all the same', async () => {
    await mount(answer())
    const toggle = () => find('ai-apps-switch')!
    // It is as it was.
    api.setAppsCommand.mockRejectedValue(new Error('host.json: access is denied'))
    await settle(() => toggle().click())
    expect(toggle().getAttribute('aria-checked')).toBe('true')
    expect(text()).toContain('host.json: access is denied')
    expect(find('ai-apps-path')).not.toBeNull()
    // It is off, and an old version stays.
    api.aiApps.mockResolvedValue(answer({ state: 'off', path: null, version: null, offBy: 'person' }))
    await settle(() => toggle().click())
    expect(toggle().getAttribute('aria-checked')).toBe('false')
    expect(text()).toContain('host.json: access is denied')

    // Kition started with the command turned off and found the same.
    const left = answer({
      state: 'failed', path: null, version: null, offBy: 'person',
      problem: { kind: 'write', path: '/Users/ana/.kition/kits/host.json', why: 'access is denied' },
    })
    api.aiApps.mockResolvedValue(left)
    await settle(() => { window.dispatchEvent(new Event('focus')) })
    expect(toggle().getAttribute('aria-checked')).toBe('false')
    expect(find('ai-apps-problem')!.textContent).toContain('turned off, but Kition could not remove it')
    expect(find('ai-apps-problem')!.textContent).toContain('host.json: access is denied')
    api.retryAppsCommand.mockReturnValue(new Promise(() => {}))
    await settle(() => find('ai-apps-retry')!.click())
    expect(text()).not.toContain('Putting the kition command in place')
  })

  it('says a refused change in its own words, by the kind of the refusal', async () => {
    await mount(answer())
    const problem = { kind: 'theirs', path: PATH, why: null } as const
    api.setAppsCommand.mockRejectedValue(Object.assign(new Error(`${PATH} is in the way`), { response: { status: 409, data: { code: 40900, data: problem } } }))
    await settle(() => find('ai-apps-switch')!.click())
    expect(text()).toContain(`${PATH} did not come from Kition, or was changed since`)
    expect(text()).not.toContain('is in the way')
  })

  it('asks to install a Kition that runs from a disk image, and changes nothing there', async () => {
    await mount(answer({ state: 'off', path: null, version: null, offBy: 'place' }, [{ ...cursor, line: null }]))
    expect(text()).toContain('Drag Kition into the Applications folder and open it there')
    expect(text()).not.toContain('The kition command is turned off')
    await settle(() => find('ai-apps-switch')!.click())
    expect(api.setAppsCommand).not.toHaveBeenCalled()
  })

  it('says that another program is in the place of the command, and that it stays', async () => {
    await mount(answer({ state: 'failed', path: null, version: null, problem: { kind: 'changed', path: PATH, also: '/home/ana/.kition/kept', why: null } }))
    expect(find('ai-apps-problem')!.textContent).toContain(`The program at ${PATH} is not the one Kition put there`)
    expect(find('ai-apps-problem')!.textContent).toContain('is then kept in /home/ana/.kition/kept')
    expect(find('ai-apps-retry')).not.toBeNull()
  })

  it('keeps the answer of a change over what was read before it or meanwhile', async () => {
    await mount(answer())
    const toggle = () => find('ai-apps-switch')!
    let read: (state: AppsState) => void = () => {}
    api.aiApps.mockReturnValue(new Promise((resolve) => { read = resolve }))
    await settle(() => { window.dispatchEvent(new Event('focus')) })
    const reads = api.aiApps.mock.calls.length

    let changed: (state: AppsState) => void = () => {}
    api.setAppsCommand.mockReturnValue(new Promise((resolve) => { changed = resolve }))
    await settle(() => toggle().click())
    // The person clicks again, comes back to the window, and the earlier reading is answered last.
    await settle(() => {
      toggle().click()
      window.dispatchEvent(new Event('focus'))
    })
    expect(api.setAppsCommand).toHaveBeenCalledTimes(1)
    expect(api.aiApps.mock.calls.length).toBe(reads)
    await settle(() => changed(answer({ state: 'off', path: null, version: null, offBy: 'person' }, [{ ...cursor, line: null }])))
    await settle(() => read(answer()))
    expect(toggle().getAttribute('aria-checked')).toBe('false')
    expect(text()).toContain('The kition command is turned off')
  })

  it('says when what it shows could not be read again', async () => {
    await mount(answer())
    expect(find('ai-apps-stale')).toBeNull()
    api.aiApps.mockRejectedValue(new Error('no runtime'))
    await settle(() => { window.dispatchEvent(new Event('focus')) })
    expect(find('ai-apps-path')).not.toBeNull()
    api.aiApps.mockResolvedValue(answer({}, []))
    await settle(() => find('ai-apps-stale')!.querySelector('button')!.click())
    expect(find('ai-apps-stale')).toBeNull()
    expect(find('ai-apps-none')).not.toBeNull()
  })

  it.each([['silent', 'did not answer in time'], ['wrong', 'it is version 1.1.0'], ['theirs', `${PATH} did not come from Kition, or was changed since`], ['busy', 'Another Kition']] as const)(
    'does not ask to allow a command that was not refused (%s)',
    async (kind, said) => {
      await mount(answer({ state: 'failed', path: null, version: null, problem: { kind, path: kind === 'busy' ? null : PATH, why: 'it is version 1.1.0' } }))
      expect(find('ai-apps-problem')!.textContent).toContain(said)
      expect(find('ai-apps-problem')!.textContent).not.toContain('Allow')
    },
  )

  it('names both things to delete when its list of files is damaged', async () => {
    const problem = { kind: 'damaged', path: '/home/ana/.kition/desktop', also: '/home/ana/.kition/kits/host.json', why: null } as const
    await mount(answer({ state: 'failed', path: null, version: null, problem }))
    expect(find('ai-apps-problem')!.textContent).toContain(`Delete ${problem.path} and ${problem.also}, then try again`)
  })

  it('says that an app that was connected keeps its entry', async () => {
    await mount(answer())
    expect(text()).toContain('An app you connected keeps kition in its list')
  })

  it.each([['darwin', true], ['linux', true], ['win32', false]] as const)(
    'says to turn the command off before Kition is deleted where no uninstaller does it (%s)',
    async (platform, said) => {
      vi.stubGlobal('__KITION_DESKTOP__', { platform })
      await mount(answer())
      expect(text().includes('Turn it off before you delete Kition')).toBe(said)
    },
  )

  it('leaves the switch to the environment that turned the command off', async () => {
    await mount(answer({ state: 'off', path: null, version: null, offBy: 'environment' }, []))
    expect(find('ai-apps-switch')!.hasAttribute('disabled')).toBe(true)
    expect(text()).toContain('KITION_NO_COMMAND')
  })

  it.each([['environment', true], ['person', false], [null, false]] as const)(
    'tries again only where the switch may be used (off by %s)',
    async (offBy, disabled) => {
      const problem = { kind: 'write', path: PATH, why: 'access is denied' } as const
      await mount(answer({ state: 'failed', path: null, version: null, offBy, problem }))
      expect(find('ai-apps-retry')!.hasAttribute('disabled')).toBe(disabled)
      expect(find('ai-apps-switch')!.hasAttribute('disabled')).toBe(disabled)
    },
  )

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

    // Kition's own is on the PATH: there is nothing to install.
    api.aiApps.mockResolvedValue(answer({}, [cursor], null, 'own'))
    await settle(() => { window.dispatchEvent(new Event('focus')) })
    expect(find('ai-apps-terminal')!.textContent).toContain('starts this command')
    expect(find('ai-apps-npm')).toBeNull()

    // One where only some terminals look: nothing is said to work.
    api.aiApps.mockResolvedValue(answer({}, [cursor], { path: '/opt/kition', version: '1.3.0', npm: false, older: false }, 'maybe'))
    await settle(() => { window.dispatchEvent(new Event('focus')) })
    expect(find('ai-apps-terminal')!.textContent).toContain('Some terminals')
    expect(find('ai-apps-terminal')!.textContent).not.toContain('Both work')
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

  describe('in a terminal', () => {
    const zshrc = '/Users/ana/.zshrc'
    const line = `case ":$PATH:" in *:'/Users/ana/.kition/desktop/bin':*) ;; esac`
    const withTerminal = (state: 'unasked' | 'on' | 'off' | 'unknown', change: Partial<AppsState> = {}, file: string | null = zshrc) => {
      const next = { ...answer(), inTerminal: { state, file, byHand: line }, ...change }
      expectMatchesContract(next, 'apps')
      return next
    }
    const toggle = () => find('ai-apps-in-terminal')!

    it('is turned on and off without a password, and names the file', async () => {
      await mount(withTerminal('off'))
      expect(text()).toContain(`at the end of ${zshrc}`)
      expect(find('ai-apps-npm')).toBeNull()
      api.setInTerminal.mockResolvedValue(withTerminal('on', { typed: 'own' }))
      await settle(() => toggle().click())
      expect(api.setInTerminal).toHaveBeenCalledWith(true)
      expect(toggle().getAttribute('aria-checked')).toBe('true')
      expect(text()).toContain('A terminal that you type kition in starts this command.')
      api.setInTerminal.mockResolvedValue(withTerminal('off'))
      await settle(() => toggle().click())
      expect(api.setInTerminal).toHaveBeenLastCalledWith(false)
      expect(toggle().getAttribute('aria-checked')).toBe('false')
      expect(api.setAppsCommand).not.toHaveBeenCalled()
    })

    it('says why the computer refused it, and what to add by hand', async () => {
      await mount(withTerminal('off'))
      const problem = { kind: 'write', path: zshrc, why: 'it is read-only' } as const
      api.setInTerminal.mockRejectedValue(Object.assign(new Error('no'), { response: { status: 409, data: { code: 40900, data: problem } } }))
      await settle(() => toggle().click())
      expect(text()).toContain(`did not let Kition write ${zshrc}: it is read-only`)
      expect(find('ai-apps-by-hand')!.textContent).toBe(line)
      expect(toggle().getAttribute('aria-checked')).toBe('false')
    })

    it('leaves lines that the person changed, and says so', async () => {
      await mount(withTerminal('on', { typed: 'own' }))
      const problem = { kind: 'edited', path: zshrc, why: null } as const
      api.setInTerminal.mockRejectedValue(Object.assign(new Error('no'), { response: { status: 409, data: { code: 40900, data: problem } } }))
      await settle(() => toggle().click())
      expect(text()).toContain(`The lines Kition added to ${zshrc} were changed since`)
      expect(find('ai-apps-by-hand')).toBeNull()
    })

    it('names no file on Windows, and the folder where Kition does not know the terminal', async () => {
      await mount(withTerminal('off', {}, null))
      expect(text()).toContain('to the end of your own PATH')
      api.aiApps.mockResolvedValue(withTerminal('unknown', {}, null))
      await settle(() => { window.dispatchEvent(new Event('focus')) })
      expect(find('ai-apps-in-terminal')).toBeNull()
      expect(find('ai-apps-by-hand')).not.toBeNull()
    })

    it('can be turned off, and not on, while there is no command', async () => {
      const off = { ...placed, state: 'off', path: null, version: null, offBy: 'person' } as const
      await mount(withTerminal('off', { command: off }))
      expect(toggle().hasAttribute('disabled')).toBe(true)
      api.aiApps.mockResolvedValue(withTerminal('on', { command: off }))
      await settle(() => { window.dispatchEvent(new Event('focus')) })
      expect(toggle().hasAttribute('disabled')).toBe(false)
    })
  })
})
