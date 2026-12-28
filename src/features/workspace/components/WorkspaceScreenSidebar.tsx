import { FolderOpenIcon as FolderOpen, Settings2Icon as Settings2, UserRoundIcon as UserRound } from '@kition/tessera/icons/react'
import type { ComponentProps } from 'react'
import { useTranslation } from 'react-i18next'

import { CreditUsageBadge } from '@/components/CreditUsageBadge'
import { useKitionAccount } from '@/features/account/hooks/useKitionAccount'
import { isKitionAccountAuthenticated } from '@/features/account/lib/accountState'
import { useAppShortcuts } from '@/features/settings/public'
import { UpdateBanner } from '@/features/updates/UpdateBanner'
import { cn } from '@/lib/cn'
import { shortcutLabel } from '@/lib/shortcutLabel'
import type { useWorkspaceAgentChatEntryPoints } from '@/features/workspace/hooks/useWorkspaceAgentChatEntryPoints'
import type { useWorkspaceCreateMenu } from '@/features/workspace/hooks/useWorkspaceCreateMenu'
import type { useWorkspaceTreeActions } from '@/features/workspace/hooks/useWorkspaceTreeActions'
import type { useWorkspaceTreeRowActions } from '@/features/workspace/hooks/useWorkspaceTreeRowActions'
import type { UseWorkspaceTreeStateResult } from '@/features/workspace/hooks/useWorkspaceTreeState'
import type { WorkspaceTreeNode } from '@/features/workspace/lib/workspace'
import { revealWorkspaceFolder } from '@/services/desktop'

import { WorkspaceSidebarPanel } from './WorkspaceSidebarPanel'

type SidebarPanelProps = ComponentProps<typeof WorkspaceSidebarPanel>

/** What the sidebar needs, as the bundles the workspace hooks already return. */
export type WorkspaceScreenSidebarInput = {
  tree: Pick<
    UseWorkspaceTreeStateResult,
    'collapseAllFolders' | 'createMenuOpen' | 'createMenuTriggerPath' | 'expandAllFolders' | 'expandedPaths'
    | 'foldersOpen' | 'hasFolders' | 'loading' | 'rootPath' | 'setWorkspaceItemIcon' | 'toggleFolder'
    | 'treeMetadata' | 'workspaceDisplayName'
  >
  treeNodes: WorkspaceTreeNode[]
  moveTargets: WorkspaceTreeNode[]
  activePath: string
  modifiedPaths: Set<string>
  createMenuActions: ReturnType<typeof useWorkspaceCreateMenu>
  treeActions: Pick<
    ReturnType<typeof useWorkspaceTreeActions>,
    'dropWorkspaceNode' | 'duplicateDocumentNode' | 'importBrowserFiles' | 'moveWorkspaceNodeToFolder' | 'refreshWorkspaceDocuments'
  >
  rowActions: Pick<ReturnType<typeof useWorkspaceTreeRowActions>, 'handleTreeNodeDelete' | 'handleTreeNodeRename'>
  chat: Pick<ReturnType<typeof useWorkspaceAgentChatEntryPoints>, 'addNodeToChat' | 'addNodeToNewChat'>
  chrome: { privateExpanded: boolean; onTogglePrivate: () => void; onToggleSidebar: () => void }
  /** Desktop-only affordances (reveal in OS, file import and paste) are offered only when true. */
  desktop: boolean
  onOpen: SidebarPanelProps['onOpen']
  /** Called after a manual refresh succeeds. */
  onRefreshed: () => void
  /** Called when "Expand all folders" left some closed: the workspace has too many files to show at once. */
  onFoldersLeftClosed: () => void
  /** The workspace's first-run setup is still running (Shell): the sidebar shows it loading until then. */
  preparing?: boolean
}

/** "Expand all folders" and "Collapse all folders": one button, which closes while a folder shows open. */
function toggleAllFolders({ tree, chrome, onFoldersLeftClosed }: WorkspaceScreenSidebarInput) {
  if (chrome.privateExpanded && tree.foldersOpen) {
    tree.collapseAllFolders()
    return
  }
  // The tree itself may be closed: opening its folders shows it.
  if (!chrome.privateExpanded) chrome.onTogglePrivate()
  if (!tree.expandAllFolders()) onFoldersLeftClosed()
}

export function buildWorkspaceSidebarPanelProps(input: WorkspaceScreenSidebarInput): SidebarPanelProps {
  const { tree, treeActions, rowActions, chat, chrome, desktop } = input
  return {
    activePath: input.activePath,
    createMenuOpen: tree.createMenuOpen,
    createMenuTriggerPath: tree.createMenuTriggerPath,
    foldersOpen: tree.foldersOpen,
    loading: tree.loading || input.preparing === true,
    modifiedPaths: input.modifiedPaths,
    ...input.createMenuActions,
    onDelete: rowActions.handleTreeNodeDelete,
    onDuplicate: (node) => void treeActions.duplicateDocumentNode(node),
    onMoveToFolder: (node, targetNode) => void treeActions.moveWorkspaceNodeToFolder(node, targetNode),
    onAddToChat: (node) => void chat.addNodeToChat(node),
    onAddToNewChat: (node) => void chat.addNodeToNewChat(node),
    onRevealInOS: desktop ? (node) => void revealWorkspaceFolder(node.path) : undefined,
    onOpen: input.onOpen,
    onRefresh: () => {
      void treeActions.refreshWorkspaceDocuments(undefined, { silent: true, treeOnly: true })
        .then((ok) => { if (ok) input.onRefreshed() })
    },
    onRename: rowActions.handleTreeNodeRename,
    onSetIcon: tree.setWorkspaceItemIcon,
    onToggleFolder: tree.toggleFolder,
    onToggleAllFolders: tree.hasFolders ? () => toggleAllFolders(input) : undefined,
    onTogglePrivate: chrome.onTogglePrivate,
    onToggleSidebar: chrome.onToggleSidebar,
    onTreeDrop: (draggedPath, targetPath, position) => void treeActions.dropWorkspaceNode(draggedPath, targetPath, position),
    onImportFiles: desktop ? (files, folder) => void treeActions.importBrowserFiles(files, folder) : undefined,
    onPasteFiles: desktop ? (entries) => void treeActions.importBrowserFiles(entries) : undefined,
    privateExpanded: chrome.privateExpanded,
    rootPath: tree.rootPath,
    treeExpandedPaths: tree.expandedPaths,
    treeIcons: tree.treeMetadata.icons,
    moveTargets: input.moveTargets,
    workspaceDisplayName: tree.workspaceDisplayName,
    workspaceTreeNodes: input.treeNodes,
  }
}

export function WorkspaceScreenSidebar(input: WorkspaceScreenSidebarInput) {
  return <WorkspaceSidebarPanel {...buildWorkspaceSidebarPanelProps(input)} />
}

export function WorkspaceScreenSidebarFooter({
  onOpenProfile,
  onOpenSettings,
  onOpenVaultLauncher,
}: {
  onOpenProfile?: () => void
  onOpenSettings: () => void
  onOpenVaultLauncher?: () => void
}) {
  const { t, i18n } = useTranslation('workspace')
  const shortcuts = useAppShortcuts()
  const kitionAccount = useKitionAccount()
  const portalSession = isKitionAccountAuthenticated(kitionAccount.state.status)
    ? kitionAccount.state.session
    : null
  const creditTotal = portalSession?.credit_total
  const creditBalance = portalSession?.credit_balance
  const showCredits = Number.isFinite(creditTotal) && Number.isFinite(creditBalance)
  const profileLabel = showCredits
    ? t('footer.profileCredits', { credits: new Intl.NumberFormat(i18n.language).format(Math.max(0, Math.round(creditBalance!))) })
    : t('footer.profile')

  return (
    <div className="workspace-sidebar-footer">
      <UpdateBanner />
      <div className="document-agent-nav" data-testid="workspace-sidebar-nav">
        <div className="document-agent-nav-group">
          {onOpenVaultLauncher ? (
            <button
              type="button"
              className="document-agent-settings"
              onClick={onOpenVaultLauncher}
              aria-label={t('footer.switchWorkspace')}
              title={t('footer.switchWorkspaceTitle', { shortcut: shortcutLabel(shortcuts.openWorkspace) })}
              data-testid="workspace-launcher-nav-button"
            >
              <FolderOpen className="size-4" />
            </button>
          ) : null}
          {onOpenProfile ? (
            <button
              type="button"
              className={cn('document-agent-settings', 'document-agent-profile', showCredits && 'has-credits')}
              onClick={onOpenProfile}
              aria-label={profileLabel}
              title={profileLabel}
              data-testid="profile-nav-button"
            >
              <UserRound className="size-4" />
              {showCredits ? (
                <CreditUsageBadge
                  className="document-agent-credit"
                  creditBalance={creditBalance}
                  creditTotal={creditTotal}
                  creditResetAt={portalSession?.credit_reset_at}
                  variant="inline"
                  data-testid="portal-credit-summary"
                />
              ) : null}
            </button>
          ) : null}
        </div>
        <div className="document-agent-nav-group document-agent-nav-end">
          <button
            type="button"
            className="document-agent-settings"
            onClick={onOpenSettings}
            aria-label={t('footer.settings')}
            // Windows and Linux have no app menu: Settings and its shortcut are here.
            title={t('footer.settingsTitle', { shortcut: shortcutLabel('Mod+,') })}
            aria-keyshortcuts="Control+Comma Meta+Comma"
            data-testid="workspace-settings-nav-button"
          >
            <Settings2 className="size-4" />
          </button>
        </div>
      </div>
    </div>
  )
}

