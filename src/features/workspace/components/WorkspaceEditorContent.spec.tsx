import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import type { FileTab } from '@/features/workspace/state/tabs'
import { WorkspaceEditorContent } from './WorkspaceEditorContent'

vi.mock('@/features/workspace/components/WorkspaceFileViewerPane', () => ({
  WorkspaceFileViewerPane: ({ path, active }: { path: string; active: boolean }) => <div data-testid="pane" data-path={path} data-active={String(active)} />,
  UntitledPane: () => null,
}))

;(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const file = (path: string): FileTab => ({ id: `file-viewer:${path}`, type: 'file-viewer', title: path, path, format: 'markdown' })
let root: Root | null = null
afterEach(async () => act(async () => root?.unmount()))

// regressions/issue-agent-opens-a-read-file
it('runs the editor of a file only an agent uses out of sight, and leaves every editor in its place when that file gets a tab', async () => {
  const container = document.createElement('div')
  root = createRoot(container)
  const render = (tabs: FileTab[], unseen: FileTab[]) => act(async () => root!.render(
    <WorkspaceEditorContent
      activeWorkspaceTab={tabs[0]}
      activeWorkspaceTabId={tabs[0].id}
      galleryPanelProps={null}
      kitCreations={[]}
      onCreateDocument={() => {}}
      onOpenAgent={() => {}}
      unseenFiles={unseen}
      workspaceTabs={tabs}
    />,
  ))
  const panes = () => [...container.querySelectorAll<HTMLElement>('[data-testid="pane"]')]
  await render([file('new.md')], [file('a.md'), file('b.md')])
  await vi.waitFor(() => expect(panes()).toHaveLength(3))
  const before = panes()
  expect(before.map((pane) => [pane.dataset.path, pane.dataset.active, pane.closest('.document-editor-view')!.classList.contains('is-active')])).toEqual([
    ['new.md', 'true', true], ['a.md', 'false', false], ['b.md', 'false', false],
  ])
  // A frame that is moved in the page loads its kit again: the elements stay, in the same order.
  await render([file('new.md'), file('b.md')], [file('a.md')])
  expect(panes()).toEqual(before)
  await render([file('b.md'), file('new.md')], [])
  expect(panes()).toEqual([before[0], before[2]])
})
