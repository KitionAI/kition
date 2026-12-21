import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const notify = vi.hoisted(() => ({ error: vi.fn(), persistentError: vi.fn(), dismiss: vi.fn() }))
vi.mock('@/lib/notify', () => ({ notify }))

import { setCurrentLocale } from '@/i18n'
import { useWorkspaceErrorNotice } from './useWorkspaceErrorNotice'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root | null = null

async function show(error: string, agentNeedsModelConfig: boolean, onOpenModelSettings = () => undefined) {
  function Harness() {
    useWorkspaceErrorNotice({ error, agentNeedsModelConfig, onOpenModelSettings })
    return null
  }
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(Harness))
  })
}

beforeEach(() => {
  container = document.createElement('div')
  document.body.appendChild(container)
  for (const call of Object.values(notify)) call.mockReset()
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container.remove()
  await setCurrentLocale('en-US')
  window.localStorage.clear()
})

describe('useWorkspaceErrorNotice', () => {
  it('shows an error toast once: a change of language does not bring back one that has gone', async () => {
    await show('Failed to open "a.md"', false)
    expect(notify.error).toHaveBeenCalledTimes(1)
    await act(async () => setCurrentLocale('fr-FR'))
    expect(notify.error).toHaveBeenCalledTimes(1)
    expect(notify.persistentError).not.toHaveBeenCalled()
  })

  it('names the settings action of the model error again in the language the person switches to', async () => {
    await show('No model is configured', true)
    expect(notify.persistentError).toHaveBeenLastCalledWith('No model is configured', expect.objectContaining({ label: 'Configure' }), { id: 'workspace-error' })
    await act(async () => setCurrentLocale('fr-FR'))
    expect(notify.persistentError).toHaveBeenCalledTimes(2)
    expect(notify.persistentError.mock.calls.at(-1)?.[1].label).not.toBe('Configure')
    expect(notify.error).not.toHaveBeenCalled()
  })
})
