/**
 * Composition root for the workspace window: sidebar tree, tab strip, editor
 * panes, and the Agent sidebar. It owns tab state, create
 * flows, and the bridges that feed document and table context to
 * the Agent. It is intentionally being split into focused hooks; do not add
 * new responsibilities here.
 */
import { setInvalidationWorkspaceRoot } from '@/api/invalidation'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { expandedOutlineFiles, withOutlineChildren } from '@/features/workspace/lib/kitOutlineChildren'
import { useKitOutlines } from '@/features/workspace/hooks/useKitOutlines'
import {
  buildPrivateSectionTreeNodes,
  EXPAND_ALL_MAX_ROWS,
} from '@/features/workspace/lib/workspaceTree'
import { getCurrentLocale } from '@/i18n'
import { getKitionAccountLinks, isKitionAccountSessionUsable, useKitionAccount } from '@/features/account/public'
import { sessionAgentId, useAgentChatIndex, useWorkspaceAgent } from '@/features/agent/public'
import { showDocumentHistory } from '@/features/history/public'
import { ONBOARDING_WELCOME_PATH } from '@/features/onboarding/public'
import { useAppShortcut, type SettingsTarget } from '@/features/settings/public'
import { useDesktopSettings } from '@/features/settings/hooks/useDesktopSettings'
import { WorkspaceEditorFrame } from '@/features/workspace/components/WorkspaceEditorFrame'
import { WorkspaceAgentChrome } from '@/features/workspace/components/WorkspaceAgentChrome'
import {
  WorkspaceScreenSidebar,
  WorkspaceScreenSidebarFooter,
} from '@/features/workspace/components/WorkspaceScreenSidebar'
import { WorkspaceLayout } from '@/features/workspace/components/WorkspaceLayout'
import { WorkspaceScreenTopbar } from '@/features/workspace/components/WorkspaceScreenTopbar'
import { useWorkspaceChrome } from '@/features/workspace/hooks/useWorkspaceChrome'
import { useWorkspaceEditorPanels } from '@/features/workspace/hooks/useWorkspaceEditorPanels'
import { useDesktopFileOpens } from '@/features/workspace/hooks/useDesktopFileOpens'
import { useWorkspaceFileOpener, type AgentOpen } from '@/features/workspace/hooks/useWorkspaceFileOpener'
import { recentWorkspaceFiles } from '@/features/workspace/lib/recentFiles'
import { useAgentUnseenFiles } from '@/features/workspace/hooks/useAgentUnseenFiles'
import { useRuntimeOpenRequests } from '@/features/workspace/hooks/useRuntimeOpenRequests'
import { makeKitDocument } from '@/features/workspace/components/kits/kitLinks'
import { useWorkspaceTreeActions } from '@/features/workspace/hooks/useWorkspaceTreeActions'
import { useWorkspaceTreeState } from '@/features/workspace/hooks/useWorkspaceTreeState'
import { useWorkspaceTabs } from '@/features/workspace/hooks/useWorkspaceTabs'
import { useWorkspaceTemplateDialogs } from '@/features/workspace/hooks/useWorkspaceTemplateDialogs'
import { useWorkspaceAgentTurnContext } from '@/features/workspace/hooks/useWorkspaceAgentTurnContext'
import { useWorkspaceTreeRowActions } from '@/features/workspace/hooks/useWorkspaceTreeRowActions'
import { useWorkspaceCreateFlows } from '@/features/workspace/hooks/useWorkspaceCreateFlows'
import { useWorkspaceAgentPanel } from '@/features/workspace/hooks/useWorkspaceAgentPanel'
import { useWorkspaceAgentChatEntryPoints } from '@/features/workspace/hooks/useWorkspaceAgentChatEntryPoints'
import { useWorkspaceTabControllers } from '@/features/workspace/hooks/useWorkspaceTabControllers'
import { useChecklistDestinations } from '@/features/workspace/hooks/useChecklistDestinations'
import { useUnsavedCloseQuestion } from '@/features/workspace/components/UnsavedCloseDialog'
import { useUnsavedLeaveGuard } from '@/features/workspace/hooks/useUnsavedLeaveGuard'
import { useWindowDocument } from '@/features/workspace/hooks/useWindowDocument'
import { WorkspaceDialogs } from '@/features/workspace/components/WorkspaceDialogs'
import { WorkspaceAgentPane } from '@/features/workspace/components/WorkspaceAgentPane'
import { useWorkspaceSidebarNavigation } from '@/features/workspace/hooks/useWorkspaceSidebarNavigation'
import { useWorkspaceCreateMenu } from '@/features/workspace/hooks/useWorkspaceCreateMenu'
import { useKitCreations } from '@/features/workspace/hooks/useKitCreations'
import { useKitFileActions, useNewDocumentRequest } from '@/features/workspace/hooks/useKitFileActions'
import { onShowWorkspaceFile } from '@/features/workspace/lib/workspaceFileRequests'
import { useWorkspaceAgentComposer } from '@/features/workspace/hooks/useWorkspaceAgentComposer'
import { useWorkspaceErrorNotice } from '@/features/workspace/hooks/useWorkspaceErrorNotice'
import { useWorkspaceError } from '@/features/workspace/hooks/useWorkspaceError'
import { inferWorkspaceItemFormat, isEditableWorkspaceFormat, isImageWorkspaceFormat, isVideoWorkspaceFormat } from '@/features/workspace/lib/workspace'
import { resolveAgentActiveDocument } from '@/features/workspace/lib/agentPaneContext'
import { buildWorkspaceAgentTurnUpdate } from '@/features/workspace/lib/agentTurnUpdate'
import { notify } from '@/lib/notify'
import { isDesktopRuntime, revealWorkspaceFolder, type WorkspaceDocumentFormat } from '@/services/desktop'


type WorkspaceScreenProps = {
  /** Opens Settings at a page (and a row on it). */
  onOpenSettings?: (target: SettingsTarget) => void
  onOpenProfile?: () => void
  topbarActionsPortal: HTMLElement | null
  topbarLeadingPortal: HTMLElement | null
  desktopPlatform?: boolean
  onOpenVaultLauncher?: () => void
  /**
   * The workspace's first-run setup (Getting Started and the activation dialog) is still running:
   * the sidebar and the empty home show loading until it settles, so the setup's tree reload and
   * dialog never close a menu or dialog the person has just opened.
   */
  preparing?: boolean
  /** AI Chat opens or closes: below 480px the shell's narrow-window notice steps aside for its drawer. */
  onAgentOpenChange?: (open: boolean) => void
}


export function WorkspaceScreen({
  onOpenSettings,
  onOpenProfile,
  topbarActionsPortal,
  topbarLeadingPortal,
  desktopPlatform = false,
  onOpenVaultLauncher,
  preparing = false,
  onAgentOpenChange,
}: WorkspaceScreenProps) {
  const { t } = useTranslation('workspace')
  const { settings, setSettings } = useDesktopSettings()
  const kitionAccount = useKitionAccount()
  const ensureHostedAccountReady = useCallback(
    async () => isKitionAccountSessionUsable(await kitionAccount.ensureReady()),
    [kitionAccount.ensureReady],
  )
  const kitionAccountLinks = getKitionAccountLinks(kitionAccount.state.session)
  const workspaceTree = useWorkspaceTreeState()
  const {
    createMenuFolder,
    files,
    openCreateFormatMenu,
    rootPath,
    treeItems,
    treeMetadata,
  } = workspaceTree
  const fileTreeNodes = useMemo(
    () => buildPrivateSectionTreeNodes(treeItems, treeMetadata),
    [treeItems, treeMetadata],
  )
  // An expanded file whose kit has an outline lists its parts, read through the kit.
  const expandedOutlines = useMemo(
    () => expandedOutlineFiles(fileTreeNodes, workspaceTree.expandedPaths),
    [fileTreeNodes, workspaceTree.expandedPaths],
  )
  const kitOutlines = useKitOutlines(expandedOutlines)
  const workspaceTreeNodes = useMemo(
    () => withOutlineChildren(fileTreeNodes, kitOutlines),
    [fileTreeNodes, kitOutlines],
  )
  useEffect(() => {
    setInvalidationWorkspaceRoot(rootPath)
  }, [rootPath])
  const { error, setError, setAgentError, agentNeedsModelConfig } = useWorkspaceError()
  const [, setFeedback] = useState('')
  const [saving, setSaving] = useState(false)
  const chrome = useWorkspaceChrome()
  const {
    agentSidebarWidth,
    effectiveSidebarWidth,
    handleAgentSidebarResize,
    handleWorkspaceSidebarResize,
    resizeAgentSidebarBy,
    setSidebarSectionsExpanded,
    sidebarSectionsExpanded,
    toggleSidebarCollapsed,
    toggleSidebarSection,
  } = chrome
  const openFileViewerTabRef = useRef<
    (path: string, format: WorkspaceDocumentFormat, forAgent?: AgentOpen) => void
  >(() => {})
  const setActiveWorkspaceTabIdRef = useRef<(tabId: string) => void>(() => {})
  const refreshWorkspaceDocumentsRef = useRef<
    (preferredPath?: string, options?: { silent?: boolean; treeOnly?: boolean }) => Promise<boolean>
  >(async () => true)
  const agentDocumentStateRef = useRef({
    clearModifiedPath: (_path: string) => {},
    modifiedPaths: new Set<string>(),
  })
  const agentTurn = useWorkspaceAgentTurnContext()
  const getAgentTurnContext = agentTurn.getTurnContext
  const {
    activeResourcePath,
    setActiveResourcePath,
    applyWorkspaceDocument,
    openDocument,
    recentPaths,
  } = useWorkspaceFileOpener({
    files,
    rootPath,
    onError: setError,
    onFeedback: setFeedback,
    onOpenFileViewerTab: (path, format, forAgent) => openFileViewerTabRef.current(path, format, forAgent),
    setTreeItems: workspaceTree.setTreeItems,
  })
  const workspaceAgent = useWorkspaceAgent({
    settings,
    rootPath,
    workspaceTreeItems: treeItems,
    onError: setAgentError,
    onFeedback: setFeedback,
    ensureHostedAccountReady,
    onSettingsSaved: setSettings,
    onWorkspaceArtifactsSaved: async () => {
      await refreshWorkspaceDocumentsRef.current(undefined, { silent: true, treeOnly: true })
    },
    onWorkspaceDocumentsModified: async () => {
      await refreshWorkspaceDocumentsRef.current(undefined, { silent: true, treeOnly: true })
    },
    getTurnContext: getAgentTurnContext,
  })
  // An agent, Kition's own or one on this computer, asks the window to open the documents it makes or works on.
  useRuntimeOpenRequests({
    enabled: workspaceAgent.agentSessions.length > 0,
    makeDocument: makeKitDocument,
    openDocument,
    refreshTree: (path) => refreshWorkspaceDocumentsRef.current(path, { silent: true, treeOnly: true }),
  })
  const {
    agentBusySessions,
    agentDrafts,
    agentLocalSources,
    agentModifiedDocumentPaths,
    agentSessions,
    agentSessionsListed,
    agentSessionViews,
    clearPendingFocusedSessionId,
    clearModifiedDocumentPath,
    createNewAgentChat,
    addAgentDocumentContext,
    addAgentLocalSource,
    openAgentSession,
    pendingFocusedSessionId,
    refreshAgentSessions,
    followAgentOpenDocument,
    selectedAgentModel,
    sendAgentContextAction,
    sendAiComposerMessage,
    setAgentDraft,
    takeAgentTurn,
    setAgentModifiedDocumentPaths,
    stopAgentMessage,
  } = workspaceAgent
  // A chat deleted from the history is hidden at once and deleted after its Undo has passed.
  const agentChats = useAgentChatIndex({
    rootPath,
    sessions: agentSessions,
    views: agentSessionViews,
    histories: workspaceAgent.agentChatHistories,
    pendingUserText: workspaceAgent.agentPendingUserText,
    updateChat: workspaceAgent.updateAgentChat,
    deleteChat: workspaceAgent.deleteAgentChat,
    suspendChat: workspaceAgent.suspendAgentChat,
  })
  agentDocumentStateRef.current = {
    clearModifiedPath: clearModifiedDocumentPath,
    modifiedPaths: agentModifiedDocumentPaths,
  }

  const {
    activeWorkspaceTab,
    activeWorkspaceTabId,
    activateWorkspaceTab,
    closeUnseenFile,
    closeWorkspaceTab,
    filterWorkspaceTabs,
    notePersonClosed,
    personClosedPaths,
    remapWorkspaceTabPaths,
    setActiveWorkspaceTabId,
    showTabForAgent,
    unseenFiles,
    upsertWorkspaceTab,
    workspaceTabs,
  } = useWorkspaceTabs({
    rootPath,
    onActivateGallery: (kind) => {
      setActiveResourcePath('')
      setSidebarSectionsExpanded((current) => ({ ...current, [kind]: true }))
    },
  })
  setActiveWorkspaceTabIdRef.current = setActiveWorkspaceTabId
  useAgentUnseenFiles({ unseenFiles, closedByPerson: personClosedPaths, show: showTabForAgent, close: closeUnseenFile })

  const unsavedClose = useUnsavedCloseQuestion()
  useUnsavedLeaveGuard(unsavedClose.ask)
  useWindowDocument(activeWorkspaceTab)
  const { handleCloseWorkspaceTabById, openFileViewerTab } = useWorkspaceTabControllers({
    workspaceTabs,
    activeWorkspaceTabId,
    closeWorkspaceTab,
    notePersonClosed,
    showTabForAgent,
    upsertWorkspaceTab,
    openDocument,
    askUnsavedClose: unsavedClose.ask,
  })

  agentTurn.updateTurnContext(buildWorkspaceAgentTurnUpdate({ activeWorkspaceTab }))
  const activeWorkspaceDocumentPath = resolveAgentActiveDocument(activeWorkspaceTab).path
  const agentPanel = useWorkspaceAgentPanel({
    rootPath,
    agentSessions: agentChats.sessions,
    agentSessionsListed,
    deletingChats: agentChats.deletingCount,
    refreshAgentSessions,
    createNewAgentChat,
    openAgentSession,
    pendingFocusedSessionId,
    clearPendingFocusedSessionId,
    activeDocumentPath: activeWorkspaceDocumentPath,
    followAgentOpenDocument,
    agentSidebarWidth,
  })
  const {
    open: workspaceAgentOpen,
    setOpen: setWorkspaceAgentOpen,
    setHistoryOpen: setWorkspaceAgentHistoryOpen,
    activeSessionId: activeWorkspaceAgentSessionId,
    setActiveSessionId: setActiveWorkspaceAgentSessionId,
    activeSession: activeWorkspaceAgentSession,
  } = agentPanel

  const treeActions = useWorkspaceTreeActions({
    activeResourcePath,
    applyWorkspaceDocument,
    filterWorkspaceTabs,
    remapWorkspaceTabPaths,
    setActiveResourcePath,
    setActiveWorkspaceTabId,
    setAgentModifiedDocumentPaths,
    setError,
    setFeedback,
    setSaving,
    treeState: workspaceTree,
  })
  const {
    createDocument,
    createDocumentInside,
    createFolder,
    deleteDocumentNode,
    importBrowserFiles,
    openWorkspaceFolder,
    refreshWorkspaceDocuments,
    renameWorkspaceNode,
  } = treeActions

  refreshWorkspaceDocumentsRef.current = refreshWorkspaceDocuments
  useDesktopFileOpens(preparing || workspaceTree.loading ? '' : rootPath, openDocument)

  const templateDialogs = useWorkspaceTemplateDialogs({ createDocument })
  const { openDocumentTemplateDialog } = templateDialogs

  const rowActions = useWorkspaceTreeRowActions({
    deleteDocumentNode,
    renameWorkspaceNode,
  })

  const createFlows = useWorkspaceCreateFlows({
    createMenuFolder,
    createFolder,
  })

  const workspaceMoveTargets = useMemo(
    () => workspaceTree.flatTreeNodes.filter(
      (node) => !node.virtual && (node.type === 'folder' || isEditableWorkspaceFormat(node.format)),
    ),
    [workspaceTree.flatTreeNodes],
  )

  const imageFiles = useMemo(
    () => files.filter((item) => isImageWorkspaceFormat(item.format || inferWorkspaceItemFormat(item.path))),
    [files],
  )
  const videoFiles = useMemo(
    () => files.filter((item) => isVideoWorkspaceFormat(item.format || inferWorkspaceItemFormat(item.path))),
    [files],
  )

  openFileViewerTabRef.current = openFileViewerTab

  // Getting Started's welcome note, while the workspace has it: the empty home and Help & feedback open it.
  const welcomeGuidePath = files.some((item) => item.path === ONBOARDING_WELCOME_PATH) ? ONBOARDING_WELCOME_PATH : ''

  const openWorkspaceAgentPanel = useCallback(() => {
    setWorkspaceAgentOpen(true)
    setWorkspaceAgentHistoryOpen(false)
  }, [setWorkspaceAgentHistoryOpen, setWorkspaceAgentOpen])
  const chatEntryPoints = useWorkspaceAgentChatEntryPoints({
    openPanel: openWorkspaceAgentPanel,
    activeSessionId: activeWorkspaceAgentSessionId,
    setActiveSessionId: setActiveWorkspaceAgentSessionId,
    startChat: agentPanel.startChat,
    agentDrafts,
    addAgentDocumentContext,
    openDocument,
    welcomeGuidePath,
  })

  const { galleryPanelProps } =
    useWorkspaceEditorPanels({
      activeWorkspaceTab,
      imageFiles,
      onOpenDocument: openDocument,
      videoFiles,
    })

  const openModelSettings = useMemo(
    () => (onOpenSettings ? () => onOpenSettings({ page: 'models', row: 'providers.apiKey' }) : undefined),
    [onOpenSettings],
  )
  useWorkspaceErrorNotice({ error, agentNeedsModelConfig, onOpenModelSettings: openModelSettings })


  const agentComposer = useWorkspaceAgentComposer({
    activeSession: activeWorkspaceAgentSession,
    agentDrafts,
    agentLocalSources,
    addAgentLocalSource,
    sendAiComposerMessage,
    takeAgentTurn,
    setError: setAgentError,
  })

  const workspaceRightPane = workspaceAgentOpen ? (
    <WorkspaceAgentPane
      rootPath={rootPath}
      agent={workspaceAgent}
      session={activeWorkspaceAgentSession}
      emptyState={agentPanel.emptyState}
      activeWorkspaceTab={activeWorkspaceTab}
      activeWorkspaceDocumentPath={activeWorkspaceDocumentPath}
      kitionAccount={kitionAccount}
      kitionAccountLinks={kitionAccountLinks}
      onOpenSettings={onOpenSettings}
      onAddLocalSource={() => void agentComposer.addLocalAnalysisSource()}
      onSend={(sessionId) => void agentComposer.sendMessage(sessionId)}
      onOpenDocument={(path) => void openDocument(path)}
      onReviewModifiedArtifact={(path) => void openDocument(path)}
      onImportFiles={(files, target) => importBrowserFiles(files, target)}
      openDocumentPaths={workspaceTabs.flatMap((tab) => tab.type === 'file-viewer' ? [tab.path] : [])}
      onNewChat={() => void agentPanel.createChat()}
      onOpenHistory={() => agentPanel.setHistoryOpen(true)}
    />
  ) : null

  useEffect(() => {
    onAgentOpenChange?.(workspaceAgentOpen)
    return () => onAgentOpenChange?.(false)
  }, [onAgentOpenChange, workspaceAgentOpen])

  const { openSidebarPath } = useWorkspaceSidebarNavigation({
    openDocument,
  })

  // A kit wrote a new file (an export, a project from a clip): show it, and open it when asked.
  useEffect(() => onShowWorkspaceFile(({ path, open }) => {
    // The tree only: a full refresh would also open the last document open, closed or not.
    void Promise.resolve(refreshWorkspaceDocuments(path, { silent: true, treeOnly: true })).then(() => {
      if (open) openSidebarPath(path)
    })
  }), [openSidebarPath, refreshWorkspaceDocuments])

  const kitCreations = useKitCreations({
    refreshWorkspaceDocuments,
    openPath: openSidebarPath,
    onError: setError,
  })

  const newDocumentRequest = useNewDocumentRequest(workspaceTree.createMenuOpen)
  const createMenuActions = useWorkspaceCreateMenu({
    createFlows,
    createMenuFolder,
    closeCreateMenu: () => workspaceTree.setCreateMenuOpen(false),
    openCreateFormatMenu,
    expandPrivateSection: () => setSidebarSectionsExpanded((current) => ({ ...current, private: true })),
    createDocumentInside,
    openDocumentTemplateDialog,
    kitCreations,
    onChosen: newDocumentRequest.chosen,
  })

  // The sidebar's New menu, opened from a kit's File menu or with New document's shortcut.
  const openNewMenu = () => {
    if (chrome.sidebarCollapsed) toggleSidebarCollapsed()
    createMenuActions.onOpenCreateMenu()
  }
  useAppShortcut('newDocument', openNewMenu)

  // Each Getting Started item on the checklist takes the person where it is done.
  useChecklistDestinations({
    rootPath,
    nodes: workspaceTree.flatTreeNodes,
    activePath: activeWorkspaceDocumentPath,
    openDocument,
    openAgent: (path) => {
      const node = path ? workspaceTree.flatTreeNodes.find((each) => each.path === path) : undefined
      if (node) void chatEntryPoints.addNodeToChat(node)
      else openWorkspaceAgentPanel()
    },
    openNewMenu,
  })

  // A kit's File menu: the same New, Rename, Move to, Show in Finder and Delete as the sidebar's.
  const kitFileActions = useKitFileActions({
    nodes: workspaceTree.flatTreeNodes,
    moveTargets: workspaceMoveTargets,
    newDocument: () => newDocumentRequest.request(openNewMenu),
    rename: renameWorkspaceNode,
    move: treeActions.moveWorkspaceNodeToFolder,
    remove: deleteDocumentNode,
    reveal: isDesktopRuntime() ? revealWorkspaceFolder : undefined,
    history: showDocumentHistory,
  })

  return (
    <>
      <WorkspaceScreenTopbar
        tabsPortal={topbarLeadingPortal}
        chrome={chrome}
        tabs={{ workspaceTabs, activeWorkspaceTab, activeWorkspaceTabId, activateWorkspaceTab, closeTab: handleCloseWorkspaceTabById }}
      />
      <WorkspaceAgentChrome portal={topbarActionsPortal} panel={agentPanel} sessions={agentChats.sessions} activeWorkspaceTab={activeWorkspaceTab} chats={agentChats} />
      {unsavedClose.dialog}
      <WorkspaceDialogs
        saving={saving}
        createFlows={createFlows}
        templateDialogs={templateDialogs}
        documentDialogs={kitFileActions}
        treeIcons={treeMetadata.icons}
      />
      <WorkspaceLayout
        sidebarWidth={effectiveSidebarWidth}
        rightPane={workspaceRightPane}
        rightPaneWidth={workspaceRightPane ? agentSidebarWidth : undefined}
        onResizeSidebar={handleWorkspaceSidebarResize}
        onResizeRightPane={handleAgentSidebarResize}
        onResizeRightPaneBy={resizeAgentSidebarBy}
        sidebar={
          <WorkspaceScreenSidebar
            tree={workspaceTree}
            treeNodes={workspaceTreeNodes}
            moveTargets={workspaceMoveTargets}
            activePath={activeResourcePath}
            modifiedPaths={agentModifiedDocumentPaths}
            createMenuActions={createMenuActions}
            treeActions={treeActions}
            rowActions={rowActions}
            chat={chatEntryPoints}
            chrome={{
              privateExpanded: sidebarSectionsExpanded.private,
              onTogglePrivate: () => toggleSidebarSection('private'),
              onToggleSidebar: toggleSidebarCollapsed,
            }}
            desktop={isDesktopRuntime()}
            onOpen={openSidebarPath}
            onRefreshed={() => notify.success(t('feedback.refreshed'))}
            onFoldersLeftClosed={() => notify.info(t('feedback.foldersLeftClosed', { limit: EXPAND_ALL_MAX_ROWS.toLocaleString(getCurrentLocale()) }))}
            preparing={preparing}
          />
        }
        sidebarFooter={
          onOpenSettings ? (
            <WorkspaceScreenSidebarFooter
              onOpenProfile={onOpenProfile}
              onOpenSettings={() => onOpenSettings({ page: 'general' })}
              onOpenVaultLauncher={onOpenVaultLauncher}
            />
          ) : null
        }
        editor={(
          <WorkspaceEditorFrame
            editor={{
              workspaceTabs,
              unseenFiles,
              activeWorkspaceTab,
              activeWorkspaceTabId,
              galleryPanelProps,
              agentPanel,
              templateDialogs,
              kitCreations,
              kitFileActions: kitFileActions.actionsFor,
              preparing,
              recentFiles: recentWorkspaceFiles(recentPaths, files),
              onOpenRecentFile: (path) => void openDocument(path),
              onOpenWelcomeGuide: welcomeGuidePath ? () => openSidebarPath(welcomeGuidePath) : undefined,
            }}
          />
        )}
      />
    </>
  )
}
