import type { ComponentProps } from 'react'

import { focusAgentComposer } from '@/features/agent/public'
import type { WorkspaceAgentPanelState } from '@/features/workspace/components/WorkspaceAgentChrome'
import { WorkspaceEditorContent } from '@/features/workspace/components/WorkspaceEditorContent'
import { WorkspaceEditorPane } from '@/features/workspace/components/WorkspaceEditorPane'
import type { KitCreationSource } from '@/features/workspace/hooks/useKitCreations'
import type { useWorkspaceTemplateDialogs } from '@/features/workspace/hooks/useWorkspaceTemplateDialogs'

export type WorkspaceEditorContentProps = ComponentProps<typeof WorkspaceEditorContent>

/** What the editor column needs, as the bundles the workspace hooks already return. */
export type WorkspaceScreenEditorInput = {
  workspaceTabs: WorkspaceEditorContentProps['workspaceTabs']
  unseenFiles?: WorkspaceEditorContentProps['unseenFiles']
  activeWorkspaceTab: WorkspaceEditorContentProps['activeWorkspaceTab']
  activeWorkspaceTabId: string
  galleryPanelProps: WorkspaceEditorContentProps['galleryPanelProps']
  agentPanel: Pick<WorkspaceAgentPanelState, 'open' | 'setOpen' | 'setHistoryOpen'>
  templateDialogs: Pick<ReturnType<typeof useWorkspaceTemplateDialogs>, 'openDocumentTemplateDialog'>
  /** The kits that make new files (useKitCreations): the empty home makes one at the workspace root. */
  kitCreations: readonly KitCreationSource[]
  /** The workspace's flows for a document a kit edits (useKitFileActions). */
  kitFileActions?: WorkspaceEditorContentProps['kitFileActions']
  /** The workspace's first-run setup is still running (Shell). */
  preparing?: boolean
  /** The files opened last that are still in the workspace, for its home. */
  recentFiles?: WorkspaceEditorContentProps['recentFiles']
  onOpenRecentFile?: WorkspaceEditorContentProps['onOpenRecentFile']
  /** Opens Getting Started's welcome note; none when the workspace does not have it. */
  onOpenWelcomeGuide?: () => void
}

export function buildWorkspaceEditorContentProps(input: WorkspaceScreenEditorInput): WorkspaceEditorContentProps {
  const { agentPanel, templateDialogs } = input
  const openAgentPanel = () => {
    agentPanel.setOpen(true)
    agentPanel.setHistoryOpen(false)
  }
  return {
    activeWorkspaceTab: input.activeWorkspaceTab,
    activeWorkspaceTabId: input.activeWorkspaceTabId,
    galleryPanelProps: input.galleryPanelProps,
    kitCreations: input.kitCreations.map(({ create, ...kit }) => ({ ...kit, onCreate: () => void create('') })),
    onCreateDocument: () => templateDialogs.openDocumentTemplateDialog(''),
    onOpenAgent: () => {
      openAgentPanel()
      focusAgentComposer()
    },
    kitFileActions: input.kitFileActions,
    preparing: input.preparing,
    recentFiles: input.recentFiles,
    onOpenRecentFile: input.onOpenRecentFile,
    onOpenWelcomeGuide: input.onOpenWelcomeGuide,
    unseenFiles: input.unseenFiles,
    workspaceTabs: input.workspaceTabs,
  }
}
/** The active pane inside the editor column. */
export function WorkspaceScreenEditor(input: WorkspaceScreenEditorInput) {
  return (
    <div className="workspace-screen-editor flex h-full min-h-0 min-w-0 flex-col overflow-hidden">
      <WorkspaceEditorPane>
        <WorkspaceEditorContent {...buildWorkspaceEditorContentProps(input)} />
      </WorkspaceEditorPane>
    </div>
  )
}
