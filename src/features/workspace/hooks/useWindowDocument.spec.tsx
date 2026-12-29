import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import type { WorkspaceTab } from '@/features/workspace/lib/workspace'
import { useWindowDocument } from './useWindowDocument'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

afterEach(() => {
  delete (window as { kitionDesktop?: unknown }).kitionDesktop
})

it("names the window after the tab in front, by its file's name, and after none once the last tab is closed", async () => {
  const SetWindowDocument = vi.fn(async (_name: string | null) => undefined)
  window.kitionDesktop = { SetWindowDocument } as never
  function Probe({ tab }: { tab: WorkspaceTab | null }) {
    useWindowDocument(tab)
    return null
  }
  const root = createRoot(document.createElement('div'))
  const show = (tab: WorkspaceTab | null) => act(async () => root.render(createElement(Probe, { tab })))
  const names = () => SetWindowDocument.mock.calls.splice(0).map(([name]) => name)

  await show({ id: '1', type: 'file-viewer', title: '周报', path: 'team/周报.kidoc', format: 'kidoc' })
  expect(names()).toEqual(['周报.kidoc'])
  await show({ id: '1', type: 'file-viewer', title: 'Weekly', path: 'team/周报.kidoc', format: 'kidoc' })
  expect(names()).toEqual([])
  await show({ id: '2', type: 'untitled', title: 'Report', untitledId: 'u', name: 'Report.pdf', format: 'pdf' })
  expect(names()).toEqual(['Report.pdf'])
  await show(null)
  expect(names()).toEqual([null])
  await act(async () => root.unmount())
  expect(names()).toEqual([null])
})
