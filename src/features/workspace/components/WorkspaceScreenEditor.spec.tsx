import { describe, expect, it, vi } from 'vitest'

vi.mock('@/features/workspace/components/WorkspaceEditorContent', () => ({ WorkspaceEditorContent: () => null }))
vi.mock('@/features/workspace/components/WorkspaceEditorPane', () => ({ WorkspaceEditorPane: () => null }))

import { buildWorkspaceEditorContentProps, type WorkspaceScreenEditorInput } from './WorkspaceScreenEditor'

function buildInput(overrides: Partial<WorkspaceScreenEditorInput> = {}) {
  const agentPanel = { open: false, setOpen: vi.fn(), setHistoryOpen: vi.fn() }
  const templateDialogs = { openDocumentTemplateDialog: vi.fn() }
  const createTable = vi.fn(async () => {})
  const kitCreations = [{ id: 'table', label: 'createMenu.format.table', kit: 'table', group: 'office', extension: 'ktable', create: createTable }]
  const input: WorkspaceScreenEditorInput = {
    workspaceTabs: [],
    activeWorkspaceTab: undefined,
    activeWorkspaceTabId: '',
    galleryPanelProps: null,
    agentPanel,
    templateDialogs,
    kitCreations,
    ...overrides,
  }
  return { input, agentPanel, templateDialogs, createTable }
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
    const { input, templateDialogs, createTable } = buildInput()
    const props = buildWorkspaceEditorContentProps(input)
    props.onCreateDocument()
    expect(props.kitCreations).toEqual([
      expect.objectContaining({ id: 'table', label: 'createMenu.format.table', kit: 'table', group: 'office', extension: 'ktable' }),
    ])
    props.kitCreations.find((kit) => kit.id === 'table')?.onCreate()
    expect(templateDialogs.openDocumentTemplateDialog).toHaveBeenCalledWith('')
    expect(createTable).toHaveBeenCalledOnce()
    expect(createTable).toHaveBeenCalledWith('')
  })
})
