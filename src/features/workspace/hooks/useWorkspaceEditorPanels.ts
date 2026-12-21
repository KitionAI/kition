import type { ComponentProps } from 'react'
import { useMemo } from 'react'
import { WorkspaceMediaPanel } from '@/features/workspace/components/WorkspaceMediaPanel'
import type { WorkspaceTab } from '@/features/workspace/lib/workspace'
import type { WorkspaceDocumentTreeItem } from '@/services/desktop'

type UseWorkspaceEditorPanelsOptions = {
  activeWorkspaceTab: WorkspaceTab | undefined
  imageFiles: WorkspaceDocumentTreeItem[]
  onOpenDocument: (path: string) => Promise<void>
  videoFiles: WorkspaceDocumentTreeItem[]
}

export function useWorkspaceEditorPanels({
  activeWorkspaceTab,
  imageFiles,
  onOpenDocument,
  videoFiles,
}: UseWorkspaceEditorPanelsOptions) {
  const activeGalleryFiles = useMemo(
    () => activeWorkspaceTab?.type === 'gallery'
      ? activeWorkspaceTab.kind === 'images' ? imageFiles : videoFiles
      : [],
    [activeWorkspaceTab, imageFiles, videoFiles],
  )

  const galleryPanelProps = useMemo<ComponentProps<typeof WorkspaceMediaPanel> | null>(() => {
    if (activeWorkspaceTab?.type !== 'gallery') {
      return null
    }

    return {
      files: activeGalleryFiles,
      kind: activeWorkspaceTab.kind,
      onOpen: (path) => void onOpenDocument(path),
    }
  }, [activeGalleryFiles, activeWorkspaceTab, onOpenDocument])

  return {
    galleryPanelProps,
  }
}
