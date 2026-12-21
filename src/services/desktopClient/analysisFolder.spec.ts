import { afterEach, describe, expect, it, vi } from 'vitest'
import { setCurrentLocale } from '@/i18n'
import { createTauriBridge } from './tauriBridge'
import { chooseAgentAnalysisDirectory } from './vaults'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(undefined) }))
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ onCloseRequested: vi.fn().mockResolvedValue(() => undefined) }) }))

const globals = { shell: 'tauri' as const, backendOrigin: 'http://127.0.0.1:18101', platform: 'darwin' }

afterEach(async () => {
  delete window.kitionDesktop
  await setCurrentLocale('en-US')
  window.localStorage.clear()
})

describe('the read-only analysis folder', () => {
  it("titles the system dialog in the interface language", async () => {
    const call = vi.fn().mockResolvedValue(null)
    const bridge = createTauriBridge(globals, call)
    await bridge.ChooseAgentAnalysisDirectory({ suggested_path: 'reports' })
    expect(call).toHaveBeenLastCalledWith('choose_agent_analysis_directory', {
      request: { suggested_path: 'reports', title: 'Choose a read-only analysis folder' },
    })

    await setCurrentLocale('fr-FR')
    await bridge.ChooseAgentAnalysisDirectory({ suggested_path: 'reports' })
    expect(call).toHaveBeenLastCalledWith('choose_agent_analysis_directory', {
      request: { suggested_path: 'reports', title: "Choisir un dossier d'analyse en lecture seule" },
    })
  })

  it('says outside the desktop app, in the interface language, why there is none', async () => {
    await setCurrentLocale('fr-FR')
    await expect(chooseAgentAnalysisDirectory('reports')).rejects.toThrow("Les dossiers d'analyse locaux sont disponibles dans l'application de bureau.")
  })
})
