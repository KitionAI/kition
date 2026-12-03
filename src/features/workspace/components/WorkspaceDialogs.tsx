import { lazy, Suspense } from 'react'

import type { useWorkspaceCreateFlows } from '@/features/workspace/hooks/useWorkspaceCreateFlows'
import type { useWorkspaceTemplateDialogs } from '@/features/workspace/hooks/useWorkspaceTemplateDialogs'
import type { useKitFileActions } from '@/features/workspace/hooks/useKitFileActions'

// Each dialog stays its own lazy chunk: none of them is needed until opened.
const DocumentTemplateLibraryDialog = lazy(() =>
  import('@/features/workspace/templates/DocumentTemplateLibraryDialog').then((module) => ({ default: module.DocumentTemplateLibraryDialog })),
)
const WorkspaceFolderCreateDialog = lazy(() =>
  import('@/features/workspace/components/WorkspaceFolderCreateDialog').then((module) => ({ default: module.WorkspaceFolderCreateDialog })),
)
const WorkspaceDocumentRenameDialog = lazy(() =>
  import('@/features/workspace/components/WorkspaceDocumentDialogs').then((module) => ({ default: module.WorkspaceDocumentRenameDialog })),
)
const WorkspaceDocumentMoveDialog = lazy(() =>
  import('@/features/workspace/components/WorkspaceDocumentDialogs').then((module) => ({ default: module.WorkspaceDocumentMoveDialog })),
)

export type WorkspaceDialogsProps = {
  /** A workspace write is in flight; dialogs show their busy state. */
  saving: boolean
  createFlows: ReturnType<typeof useWorkspaceCreateFlows>
  templateDialogs: ReturnType<typeof useWorkspaceTemplateDialogs>
  /** Rename and Move to that a kit's File menu asked for. */
  documentDialogs?: Pick<ReturnType<typeof useKitFileActions>, 'renaming' | 'setRenameValue' | 'finishRename' | 'moving' | 'finishMove'>
  /** The tree's icons by path, for the move dialog. */
  treeIcons?: Record<string, string>
}

/**
 * Every modal the workspace can open, rendered from the hook results that
 * own their state. WorkspaceScreen mounts this once; the dialogs themselves
 * load lazily when first opened.
 */
export function WorkspaceDialogs({
  saving,
  createFlows,
  templateDialogs,
  documentDialogs,
  treeIcons = {},
}: WorkspaceDialogsProps) {
  return (
    <>
      {createFlows.folderDialogOpen ? (
        <Suspense fallback={null}>
          <WorkspaceFolderCreateDialog
            open
            value={createFlows.folderName}
            busy={saving}
            onOpenChange={createFlows.setFolderDialogVisible}
            onValueChange={createFlows.setFolderName}
            onSubmit={() => void createFlows.submitFolderDialog()}
          />
        </Suspense>
      ) : null}
      {templateDialogs.documentTemplateDialogState ? (
        <Suspense fallback={null}>
          <DocumentTemplateLibraryDialog
            open
            busy={saving}
            onOpenChange={(open) => {
              if (!open) templateDialogs.closeDocumentTemplateDialog()
            }}
            onCreate={templateDialogs.createDocumentFromTemplate}
          />
        </Suspense>
      ) : null}
      {documentDialogs?.renaming ? (
        <Suspense fallback={null}>
          <WorkspaceDocumentRenameDialog request={documentDialogs.renaming} onValueChange={documentDialogs.setRenameValue} onDone={documentDialogs.finishRename} />
        </Suspense>
      ) : null}
      {documentDialogs?.moving ? (
        <Suspense fallback={null}>
          <WorkspaceDocumentMoveDialog request={documentDialogs.moving} icons={treeIcons} onDone={documentDialogs.finishMove} />
        </Suspense>
      ) : null}
    </>
  )
}
