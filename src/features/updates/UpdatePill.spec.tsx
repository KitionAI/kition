import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const useUpdateState = vi.hoisted(() => vi.fn())
const updates = vi.hoisted(() => ({
  checkForUpdates: vi.fn(),
  downloadUpdate: vi.fn(),
  installUpdate: vi.fn(),
  setAutoCheckUpdates: vi.fn(),
  setBetaChannel: vi.fn(),
}))

vi.mock('./useUpdateState', () => ({ useUpdateState }))
vi.mock('@/services/desktopUpdates', () => updates)
vi.mock('@/services/desktop', () => ({ openExternalURL: vi.fn() }))

import { UpdateBanner } from './UpdateBanner'
import { installDownloadedUpdate } from './installFailure'
import { UpdatesSettings } from '@/features/settings/sections/UpdatesSettings'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true
Object.assign(globalThis, { __APP_VERSION__: 'test' })

let container: HTMLDivElement
let root: Root | null = null

const pill = () => container.querySelector<HTMLElement>('[data-testid="update-pill"]')
const button = (label: RegExp) => Array.from(container.querySelectorAll('button')).find((each) => label.test(each.textContent ?? ''))

async function mount(view: () => ReturnType<typeof createElement> = () => createElement(UpdateBanner)) {
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(view())
  })
}

async function click(label: RegExp) {
  await act(async () => {
    button(label)?.click()
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
}

beforeEach(async () => {
  window.localStorage.clear()
  for (const fn of Object.values(updates)) fn.mockReset().mockResolvedValue(undefined)
  // The window's install failure is shared: an install that succeeds clears one a test left.
  await installDownloadedUpdate()
  updates.installUpdate.mockClear()
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
})

describe('the update pill above the sidebar footer', () => {
  it('reads "Downloading 42%" with the progress along its edge', async () => {
    useUpdateState.mockReturnValue({ phase: 'downloading', percent: 41.6, transferred: 42, total: 100, bytesPerSecond: 1 })
    await mount()
    expect(pill()?.dataset.phase).toBe('downloading')
    expect(pill()?.textContent).toContain('Downloading 42%')
  })

  it('reads "Restart to update" once downloaded, and restarts into the update', async () => {
    useUpdateState.mockReturnValue({ phase: 'downloaded', version: '1.0.1' })
    await mount()
    expect(pill()?.textContent).toBe('Restart to update')
    await click(/Restart to update/)
    expect(updates.installUpdate).toHaveBeenCalledOnce()
  })

  it('reads "Update failed · Retry" when the install fails, and Retry installs again', async () => {
    updates.installUpdate.mockRejectedValueOnce(new Error('denied'))
    useUpdateState.mockReturnValue({ phase: 'downloaded', version: '1.0.1' })
    await mount()
    await click(/Restart to update/)
    expect(pill()?.dataset.phase).toBe('failed')
    expect(pill()?.textContent).toBe('Update failed' + 'Retry')
    await click(/Retry/)
    expect(updates.installUpdate).toHaveBeenCalledTimes(2)
    expect(pill()?.dataset.phase).toBe('downloaded')
  })

  it('reads "Update failed · Retry" when the download fails; Retry checks again and downloads', async () => {
    useUpdateState.mockReturnValue({ phase: 'error', message: 'reset', errorKind: 'network', phaseAtError: 'downloading' })
    updates.checkForUpdates.mockResolvedValueOnce({ phase: 'available', version: '1.0.1' })
    await mount()
    expect(pill()?.dataset.phase).toBe('failed')
    expect(pill()?.querySelector('[title]')?.getAttribute('title')).toBe('Network unavailable, will retry automatically')
    await click(/Retry/)
    expect(updates.checkForUpdates).toHaveBeenCalledOnce()
    expect(updates.downloadUpdate).toHaveBeenCalledOnce()
  })

  it('keeps "Update failed · Retry" when a Retry started while still offline fails its check', async () => {
    const offline = { phase: 'error', message: 'offline', errorKind: 'network', phaseAtError: 'checking' }
    useUpdateState.mockReturnValue({ phase: 'error', message: 'reset', errorKind: 'network', phaseAtError: 'downloading' })
    updates.checkForUpdates.mockImplementation(async () => {
      // The updater reports the failed check to every window, as the shell does.
      useUpdateState.mockReturnValue(offline)
      return offline
    })
    await mount()
    await click(/Retry/)
    expect(updates.checkForUpdates).toHaveBeenCalledOnce()
    expect(updates.downloadUpdate).not.toHaveBeenCalled()
    expect(pill()?.dataset.phase).toBe('failed')
    expect(pill()?.querySelector('[title]')?.getAttribute('title')).toBe('Network unavailable, will retry automatically')
    expect(button(/Retry/)?.disabled).toBe(false)
    await click(/Retry/)
    expect(updates.checkForUpdates).toHaveBeenCalledTimes(2)
    expect(pill()?.dataset.phase).toBe('failed')
  })

  it('leaves the pill once a Retry finds the update again and downloads it', async () => {
    useUpdateState.mockReturnValue({ phase: 'error', message: 'reset', errorKind: 'network', phaseAtError: 'downloading' })
    updates.checkForUpdates.mockImplementation(async () => {
      useUpdateState.mockReturnValue({ phase: 'available', version: '1.0.1' })
      return { phase: 'available', version: '1.0.1' }
    })
    updates.downloadUpdate.mockImplementation(async () => {
      useUpdateState.mockReturnValue({ phase: 'downloading', percent: 5, transferred: 5, total: 100, bytesPerSecond: 1 })
    })
    await mount()
    await click(/Retry/)
    await act(async () => root?.render(createElement(UpdateBanner)))
    expect(pill()?.dataset.phase).toBe('downloading')
  })

  it('offers Retry again after a second failed install', async () => {
    updates.installUpdate.mockRejectedValue(new Error('denied'))
    useUpdateState.mockReturnValue({ phase: 'downloaded', version: '1.0.1' })
    await mount()
    await click(/Restart to update/)
    await click(/Retry/)
    expect(pill()?.dataset.phase).toBe('failed')
    expect(pill()?.querySelector('[title]')?.getAttribute('title')).toBe('Install failed')
    await click(/Retry/)
    expect(updates.installUpdate).toHaveBeenCalledTimes(3)
  })

  it('ends a Retry that met a check already running when that check fails', async () => {
    const offline = { phase: 'error', message: 'offline', errorKind: 'network', phaseAtError: 'checking' }
    useUpdateState.mockReturnValue({ phase: 'error', message: 'reset', errorKind: 'network', phaseAtError: 'downloading' })
    // Another check runs: the updater answers with its state and reports the end as an event.
    updates.checkForUpdates.mockImplementation(async () => {
      useUpdateState.mockReturnValue({ phase: 'checking' })
      return { phase: 'checking' }
    })
    await mount()
    await click(/Retry/)
    expect(button(/Retry/)?.disabled).toBe(true)
    useUpdateState.mockReturnValue(offline)
    await act(async () => root?.render(createElement(UpdateBanner)))
    expect(pill()?.dataset.phase).toBe('failed')
    expect(button(/Retry/)?.disabled).toBe(false)
    expect(updates.downloadUpdate).not.toHaveBeenCalled()
  })

  it('goes on with a Retry that met a check already running when that check finds the update', async () => {
    useUpdateState.mockReturnValue({ phase: 'error', message: 'reset', errorKind: 'network', phaseAtError: 'downloading' })
    updates.checkForUpdates.mockImplementation(async () => {
      useUpdateState.mockReturnValue({ phase: 'checking' })
      return { phase: 'checking' }
    })
    await mount()
    await click(/Retry/)
    expect(updates.downloadUpdate).not.toHaveBeenCalled()
    useUpdateState.mockReturnValue({ phase: 'available', version: '1.0.1' })
    await act(async () => root?.render(createElement(UpdateBanner)))
    expect(updates.downloadUpdate).toHaveBeenCalledOnce()
  })

  it('shows an install that failed in Settings › Updates, and Retry installs again', async () => {
    useUpdateState.mockReturnValue({ phase: 'downloaded', version: '1.0.1' })
    await mount(() => createElement('div', null, createElement(UpdateBanner), createElement(UpdatesSettings)))
    expect(pill()?.dataset.phase).toBe('downloaded')
    updates.installUpdate.mockRejectedValueOnce(new Error('denied'))
    await click(/Restart and install/)
    expect(updates.installUpdate).toHaveBeenCalledOnce()
    expect(pill()?.dataset.phase).toBe('failed')
    await click(/Retry/)
    expect(updates.installUpdate).toHaveBeenCalledTimes(2)
    expect(pill()?.dataset.phase).toBe('downloaded')
  })

  it('stays hidden for a version the person put off with Later, and shows a newer one', async () => {
    useUpdateState.mockReturnValue({ phase: 'available', version: '1.0.1' })
    await mount()
    await click(/Later/)
    expect(pill()).toBeNull()
    await act(async () => root?.unmount())
    await mount()
    expect(pill()).toBeNull()
    useUpdateState.mockReturnValue({ phase: 'available', version: '1.0.2' })
    await act(async () => root?.render(createElement(UpdateBanner)))
    expect(pill()?.textContent).toContain('1.0.2')
  })
})
