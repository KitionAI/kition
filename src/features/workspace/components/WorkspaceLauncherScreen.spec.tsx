import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { ConfirmProvider } from '@kition/tessera/ui'

import { WORKSPACE_FOLDER_TAKEN } from '@/services/desktop'
import { WorkspaceLauncherScreen } from './WorkspaceLauncherScreen'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

let root: Root | null = null
let container: HTMLDivElement | null = null

afterEach(async () => {
  await act(async () => root?.unmount())
  container?.remove()
  root = null
  container = null
})

async function renderLauncher(props: Record<string, unknown>) {
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container!)
    root.render(createElement(ConfirmProvider, null, createElement(WorkspaceLauncherScreen, {
      vaults: [],
      activeVaultPath: '',
      loaded: true,
      onSelectVault: vi.fn(),
      onOpenLocalVault: vi.fn(),
      onRenameVault: vi.fn(),
      onRemoveVault: vi.fn(),
      ...props,
    } as any)))
  })
}

const byTestId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`)

async function click(element: HTMLElement | null) {
  await act(async () => {
    element?.click()
  })
}

describe('WorkspaceLauncherScreen', () => {
  it('offers the three ways in and the quiet note, and no recent list while there is none', async () => {
    await renderLauncher({ onCreateVault: vi.fn(), onChooseVaultLocation: vi.fn(), onOpenSampleVault: vi.fn() })

    expect(byTestId('workspace-launcher-open')?.textContent).toContain('Open folder…')
    expect(byTestId('workspace-launcher-new')?.textContent).toContain('New workspace…')
    expect(byTestId('workspace-launcher-sample')?.textContent).toContain('Try the sample workspace')
    expect(byTestId('workspace-launcher-note')?.textContent).toBe('No sign-in or AI setup needed to start editing.')
    expect(byTestId('workspace-launcher-recent')).toBeNull()
    expect(document.body.textContent).not.toContain('Create or open one')
  })

  it('lists the recent workspaces when there are some', async () => {
    await renderLauncher({ vaults: [{ path: '/Users/river/Plans', name: 'Plans', added_at: '', last_opened_at: '' }] })

    expect(byTestId('workspace-launcher-recent')?.textContent).toContain('Recent workspaces')
    expect(byTestId('workspace-launcher-recent')?.textContent).toContain('/Users/river/Plans')
  })

  it('leaves out New workspace… and the samples where folders cannot be made', async () => {
    await renderLauncher({})

    expect(byTestId('workspace-launcher-open')).not.toBeNull()
    expect(byTestId('workspace-launcher-new')).toBeNull()
    expect(byTestId('workspace-launcher-sample')).toBeNull()
  })

  it('opens the samples, and shows why when that fails', async () => {
    const onOpenSampleVault = vi.fn().mockRejectedValue(new Error('disk full'))
    await renderLauncher({ onOpenSampleVault })

    await click(byTestId('workspace-launcher-sample'))

    expect(onOpenSampleVault).toHaveBeenCalledTimes(1)
    expect(document.querySelector('[role="alert"]')?.textContent).toBe('disk full')
  })

  it('creates a named workspace in the chosen location, and says so in words when the folder is taken', async () => {
    const onCreateVault = vi.fn()
      .mockRejectedValueOnce(new Error(WORKSPACE_FOLDER_TAKEN))
      .mockResolvedValueOnce(undefined)
    const onChooseVaultLocation = vi.fn().mockResolvedValue('/Users/river')
    await renderLauncher({ onCreateVault, onChooseVaultLocation, onOpenSampleVault: vi.fn() })

    await click(byTestId('workspace-launcher-new'))
    expect((byTestId('workspace-create-name') as HTMLInputElement).value).toBe('My workspace')
    await click(byTestId('workspace-create-choose'))
    expect(byTestId('workspace-create-preview')?.textContent).toBe('The folder will be /Users/river/My workspace')

    await click(byTestId('workspace-create-submit'))
    expect(onCreateVault).toHaveBeenLastCalledWith('/Users/river', 'My workspace')
    expect(byTestId('workspace-create-error')?.textContent).toBe('“My workspace” is already there and isn\'t an empty folder. Choose another name or location.')
    expect(byTestId('workspace-create-dialog')).not.toBeNull()

    await click(byTestId('workspace-create-submit'))
    expect(onCreateVault).toHaveBeenCalledTimes(2)
    expect(byTestId('workspace-create-dialog')).toBeNull()
  })
})
