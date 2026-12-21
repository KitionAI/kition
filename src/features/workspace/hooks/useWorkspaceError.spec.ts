import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it } from 'vitest'
import { useWorkspaceError } from './useWorkspaceError'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

let root: Root | null = null

afterEach(async () => {
  await act(async () => { root?.unmount() })
  root = null
})

async function renderError() {
  const ref: { current: ReturnType<typeof useWorkspaceError> | null } = { current: null }
  let renders = 0
  function Harness() {
    renders += 1
    ref.current = useWorkspaceError()
    return null
  }
  await act(async () => {
    root = createRoot(document.createElement('div'))
    root.render(createElement(Harness))
  })
  return { ref, renders: () => renders }
}

describe('useWorkspaceError', () => {
  it('offers the model settings only for an error the Agent reported', async () => {
    const { ref } = await renderError()

    await act(async () => { ref.current?.setError('Failed to read "401.csv"') })
    expect(ref.current?.error).toBe('Failed to read "401.csv"')
    expect(ref.current?.agentNeedsModelConfig).toBe(false)

    await act(async () => { ref.current?.setError('Could not open "configuration.md"') })
    expect(ref.current?.agentNeedsModelConfig).toBe(false)

    await act(async () => { ref.current?.setAgentError('Request failed: 401 Unauthorized') })
    expect(ref.current?.agentNeedsModelConfig).toBe(true)

    await act(async () => { ref.current?.setAgentError('The answer was cut short') })
    expect(ref.current?.agentNeedsModelConfig).toBe(false)

    await act(async () => { ref.current?.setError('') })
    expect(ref.current?.error).toBe('')
    expect(ref.current?.agentNeedsModelConfig).toBe(false)
  })

  it('does not render again when the same error is set again', async () => {
    const { ref, renders } = await renderError()
    await act(async () => { ref.current?.setError('') })
    const before = renders()
    await act(async () => { ref.current?.setError('') })
    expect(renders()).toBe(before)
  })
})
