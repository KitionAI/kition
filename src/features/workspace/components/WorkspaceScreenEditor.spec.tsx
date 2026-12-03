import { describe, expect, it, vi } from 'vitest'

vi.mock('@/features/workspace/components/WorkspaceEditorContent', () => ({ WorkspaceEditorContent: () => null }))
vi.mock('@/features/workspace/components/WorkspaceEditorPane', () => ({ WorkspaceEditorPane: () => null }))

import { buildWorkspaceEditorContentProps, type WorkspaceScreenEditorInput } from './WorkspaceScreenEditor'

function buildInput(overrides: Partial<WorkspaceScreenEditorInput> = {}) {
  const agentPanel = { open: false, setOpen: vi.fn(), setHistoryOpen: vi.fn() }
  const templateDialogs = { openDocumentTemplateDialog: vi.fn() }
  const onCreateTable = vi.fn()
  const input: WorkspaceScreenEditorInput = {
    workspaceTabs: [],
    activeWorkspaceTab: undefined,
    activeWorkspaceTabId: '',
    galleryPanelProps: null,
    agentPanel,
    templateDialogs,
    onCreateTable,
    ...overrides,
  }
  return { input, agentPanel, templateDialogs, onCreateTable }
}

describe('buildWorkspaceEditorContentProps', () => {
  it('opens the Agent panel and focuses the composer', () => {
    const { input, agentPanel } = buildInput()
    const props = buildWorkspaceEditorContentProps(input)
    const listener = vi.fn()
    window.addEventListener('kition:agent:focus-composer', listener)
    props.onOpenAgent()
    window.removeEventListener('kition:agent:focus-composer', listener)
    expect(agentPanel.setOpen).toHaveBeenCalledWith(true)
    expect(agentPanel.setHistoryOpen).toHaveBeenCalledWith(false)
    expect(listener).toHaveBeenCalledTimes(1)
  })

  it("hands the kit editors the workspace's File menu flows", () => {
    const kitFileActions = vi.fn(() => ({}))
    const { input } = buildInput({ kitFileActions })
    expect(buildWorkspaceEditorContentProps(input).kitFileActions).toBe(kitFileActions)
  })

  it('opens the note templates at the workspace root, and a new table file, from the empty state', () => {
    const { input, templateDialogs, onCreateTable } = buildInput()
    const props = buildWorkspaceEditorContentProps(input)
    props.onCreateDocument()
    props.onCreateTable()
    expect(templateDialogs.openDocumentTemplateDialog).toHaveBeenCalledWith('')
    expect(onCreateTable).toHaveBeenCalledOnce()
  })
})
