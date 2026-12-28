import type { ComponentProps } from 'react'
import { lazy, Suspense, useRef, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { AppErrorBoundary } from '@/components/AppErrorBoundary'
import { PaneErrorTrigger } from '@/features/workspace/testing/paneErrorTrigger'
import { WorkspaceEmptyState } from '@/features/workspace/components/WorkspaceEmptyState'
import { WorkspaceRecentFiles } from '@/features/workspace/components/WorkspaceRecentFiles'
import { WorkspaceShortcutHints } from '@/features/workspace/components/WorkspaceShortcutHints'
import type { RecentFile } from '@/features/workspace/lib/recentFiles'
import { GettingStartedChecklist } from '@/features/checklist/public'
import type { KitCreationItem } from '@/features/workspace/hooks/useKitCreations'
import type { WorkspaceTab } from '@/features/workspace/lib/workspace'
import type { FileTab } from '@/features/workspace/state/tabs'
import type { KitFileActions } from '@/features/kits/public'
import { cn } from '@/lib/cn'

const WorkspaceMediaPanel = lazy(() =>
  import('@/features/workspace/components/WorkspaceMediaPanel').then((module) => ({ default: module.WorkspaceMediaPanel })),
)
const UntitledPane = lazy(() =>
  import('@/features/workspace/components/WorkspaceFileViewerPane').then((module) => ({ default: module.UntitledPane })),
)
const WorkspaceFileViewerPane = lazy(() =>
  import('@/features/workspace/components/WorkspaceFileViewerPane').then((module) => ({ default: module.WorkspaceFileViewerPane })),
)
function EditorPaneFallback() {
  const { t } = useTranslation('common')
  return (
    <div
      className="document-editor-view is-active bg-background"
      role="status"
      aria-busy="true"
      aria-label={t('actions.loading')}
    >
      <div className="flex h-full min-h-0 items-center justify-center">
        <span className="workspace-pane-spinner" aria-hidden="true" />
      </div>
    </div>
  )
}

/**
 * Every editor surface mounts behind its own error boundary so a crash in one
 * document, table, or file view leaves the shell and the other
 * tabs usable. The Suspense fallback covers the lazy chunk load.
 */
function EditorPaneBoundary({
  label,
  fallback,
  paneId,
  children,
}: {
  label?: string
  fallback?: ReactNode
  /** Names the pane for the development-only `?e2e-throw=<paneId>` trigger. */
  paneId?: string
  children: ReactNode
}) {
  return (
    <AppErrorBoundary scope="pane" label={label}>
      {paneId ? <PaneErrorTrigger paneId={paneId} /> : null}
      <Suspense fallback={fallback === undefined ? <EditorPaneFallback /> : fallback}>{children}</Suspense>
    </AppErrorBoundary>
  )
}

type WorkspaceEditorContentProps = {
  activeWorkspaceTab: WorkspaceTab | undefined
  activeWorkspaceTabId: string
  galleryPanelProps: ComponentProps<typeof WorkspaceMediaPanel> | null
  /** The empty home's kit tiles: a new file of each kit at the workspace root. */
  kitCreations: readonly KitCreationItem[]
  /** The empty home's "Note from a template". */
  onCreateDocument: () => void
  onOpenAgent: () => void
  /** The workspace's flows for a document a kit edits (its File menu's New, Rename, Move, …). */
  kitFileActions?: (path: string) => KitFileActions
  /** The workspace's first-run setup is still running: its empty home (and its create buttons) waits for it. */
  preparing?: boolean
  /** The empty home's recent files, and how one opens. */
  recentFiles?: readonly RecentFile[]
  onOpenRecentFile?: (path: string) => void
  /** The empty home's "Open the welcome guide"; none when the workspace does not have it. */
  onOpenWelcomeGuide?: () => void
  /** The files open for an agent alone: their editors run here like a hidden tab's, and nothing shows them. */
  unseenFiles?: readonly FileTab[]
  workspaceTabs: WorkspaceTab[]
}

/**
 * The files whose editors run, in the order they first did: moving a frame in the page loads it again, so a
 * file that gets its tab, or a tab dragged elsewhere, keeps its place here.
 */
function useFilesInPlace(tabs: WorkspaceTab[], unseenFiles: readonly FileTab[]) {
  const order = useRef<string[]>([])
  const files = new Map([...tabs.filter((tab): tab is FileTab => tab.type === 'file-viewer'), ...unseenFiles].map((tab) => [tab.id, tab]))
  const kept = order.current.filter((id) => files.has(id))
  order.current = [...kept, ...[...files.keys()].filter((id) => !kept.includes(id))]
  return order.current.map((id) => files.get(id)!)
}

export function WorkspaceEditorContent({
  activeWorkspaceTab,
  activeWorkspaceTabId,
  galleryPanelProps,
  kitCreations,
  onCreateDocument,
  onOpenAgent,
  kitFileActions,
  preparing = false,
  recentFiles = [],
  onOpenRecentFile,
  onOpenWelcomeGuide,
  unseenFiles = [],
  workspaceTabs,
}: WorkspaceEditorContentProps) {
  const files = useFilesInPlace(workspaceTabs, unseenFiles)
  return (
    <>
      {!activeWorkspaceTab && preparing ? <EditorPaneFallback /> : null}
      {!activeWorkspaceTab && !preparing ? (
        <WorkspaceEmptyState
          checklist={<GettingStartedChecklist />}
          recent={onOpenRecentFile ? <WorkspaceRecentFiles files={recentFiles} onOpen={onOpenRecentFile} /> : null}
          shortcuts={<WorkspaceShortcutHints />}
          kitCreations={kitCreations}
          onCreateDocument={onCreateDocument}
          onOpenAgent={onOpenAgent}
          onOpenWelcomeGuide={onOpenWelcomeGuide}
        />
      ) : null}
      {activeWorkspaceTab?.type === 'gallery' && galleryPanelProps ? (
        <div className="document-editor-view is-active">
          <EditorPaneBoundary>
            <WorkspaceMediaPanel {...galleryPanelProps} />
          </EditorPaneBoundary>
        </div>
      ) : null}
      {files.map((tab) => (
        <div
          key={tab.id}
          className={cn(
            'document-editor-view',
            activeWorkspaceTabId === tab.id && activeWorkspaceTab?.type === 'file-viewer' && 'is-active',
          )}
        >
          <EditorPaneBoundary paneId="file">
            <WorkspaceFileViewerPane
              path={tab.path}
              format={tab.format}
              active={activeWorkspaceTabId === tab.id}
              onOpenAgent={onOpenAgent}
              fileActions={kitFileActions?.(tab.path)}
            />
          </EditorPaneBoundary>
        </div>
      ))}
      {workspaceTabs
        .filter((tab): tab is Extract<WorkspaceTab, { type: 'untitled' }> => tab.type === 'untitled')
        .map((tab) => (
          <div key={tab.id} className={cn('document-editor-view', activeWorkspaceTabId === tab.id && 'is-active')} data-testid="untitled-document-view">
            <EditorPaneBoundary paneId="untitled">
              <UntitledPane untitledId={tab.untitledId} name={tab.name} format={tab.format} active={activeWorkspaceTabId === tab.id} />
            </EditorPaneBoundary>
          </div>
        ))}
    </>
  )
}
