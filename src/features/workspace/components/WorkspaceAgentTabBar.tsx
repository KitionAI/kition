import { ChevronsRightIcon as ChevronsRight, RotateCcwClockIcon as History, PlusIcon as Plus, SparklesIcon as Sparkles, XIcon as X } from '@kition/tessera/icons/react'
import { useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useTranslation } from 'react-i18next'
import type { AgentSession } from '@/api/agent'
import { WorkspaceAgentHistory, type AgentChatHistoryModel } from '@/features/workspace/components/WorkspaceAgentHistory'
import { WorkspaceTabContextMenu, type WorkspaceTabContextMenuItem } from '@/features/workspace/components/WorkspaceTabContextMenu'
import { cn } from '@/lib/cn'

/** The history of chats that keeps nothing of its own: the runtime's titles, no pins, no search of messages. */
const plainChats: AgentChatHistoryModel = {
  titleOf: (session) => session.title,
  isPinned: () => false,
  contentOf: () => '',
}

export function WorkspaceAgentTabBar({
  portal,
  open,
  showOpenButton = true,
  activeSessionId,
  sessions,
  openSessions,
  historyOpen,
  onToggleOpen,
  onCreateSession,
  onCloseSession,
  onCloseOtherSessions,
  onCloseAllSessions,
  onCloseLeftSessions,
  onCloseRightSessions,
  onCopySessionRef,
  onSelectSession,
  onToggleHistory,
  chats = plainChats,
}: {
  portal: HTMLElement | null
  open: boolean
  /** Whether Open AI Chat shows while the pane is closed (not beside a kit editor's own Ask Agent). */
  showOpenButton?: boolean
  activeSessionId: number | null
  sessions: AgentSession[]
  openSessions: AgentSession[]
  historyOpen: boolean
  onToggleOpen: () => void
  onCreateSession: () => void
  onCloseSession: (session: AgentSession) => void
  onCloseOtherSessions?: (session: AgentSession) => void
  onCloseAllSessions?: () => void
  onCloseLeftSessions?: (session: AgentSession) => void
  onCloseRightSessions?: (session: AgentSession) => void
  onCopySessionRef?: (session: AgentSession) => void
  onSelectSession: (session: AgentSession) => void
  onToggleHistory: () => void
  /** Titles, pins, the search of messages, Rename and Delete of the chats (`useAgentChatIndex`). */
  chats?: AgentChatHistoryModel
}) {
  const { t } = useTranslation('workspace')
  const [contextMenu, setContextMenu] = useState<{ sessionId: number; x: number; y: number } | null>(null)
  const tabsCleanupRef = useRef<(() => void) | null>(null)
  const tabTitle = (session: AgentSession) => chats.titleOf(session) || t('agentTabs.newChatTitle')

  const tabsRef = (node: HTMLDivElement | null) => {
    tabsCleanupRef.current?.()
    tabsCleanupRef.current = null
    if (!node) {
      return
    }

    function handleWheel(event: WheelEvent) {
      if (event.ctrlKey || Math.abs(event.deltaX) >= Math.abs(event.deltaY)) {
        return
      }
      if (node.scrollWidth <= node.clientWidth) {
        return
      }
      event.preventDefault()
      node.scrollLeft += event.deltaY
    }

    node.addEventListener('wheel', handleWheel, { passive: false })
    tabsCleanupRef.current = () => node.removeEventListener('wheel', handleWheel)
  }

  if (!portal) {
    return null
  }

  function openContextMenu(event: React.MouseEvent, sessionId: number) {
    event.preventDefault()
    event.stopPropagation()
    setContextMenu({ sessionId, x: event.clientX, y: event.clientY })
  }

  function buildContextMenuItems(sessionId: number): WorkspaceTabContextMenuItem[] {
    const session = openSessions.find((item) => item.id === sessionId)
    if (!session) {
      return []
    }
    const index = openSessions.findIndex((item) => item.id === sessionId)
    const hasLeft = index > 0
    const hasRight = index >= 0 && index < openSessions.length - 1
    const hasOthers = openSessions.length > 1
    return [
      {
        key: 'close',
        label: t('tabs.close'),
        onSelect: () => onCloseSession(session),
      },
      {
        key: 'close-others',
        label: t('tabs.closeOthers'),
        disabled: !hasOthers || !onCloseOtherSessions,
        onSelect: () => onCloseOtherSessions?.(session),
      },
      {
        key: 'close-all',
        label: t('tabs.closeAll'),
        disabled: !openSessions.length || !onCloseAllSessions,
        onSelect: () => onCloseAllSessions?.(),
      },
      {
        key: 'close-left',
        label: t('tabs.closeLeft'),
        disabled: !hasLeft || !onCloseLeftSessions,
        onSelect: () => onCloseLeftSessions?.(session),
      },
      {
        key: 'close-right',
        label: t('tabs.closeRight'),
        disabled: !hasRight || !onCloseRightSessions,
        onSelect: () => onCloseRightSessions?.(session),
      },
      { key: 'sep', label: '', separator: true },
      {
        key: 'copy-ref',
        label: t('tabs.copyReference'),
        disabled: !onCopySessionRef,
        onSelect: () => onCopySessionRef?.(session),
      },
    ]
  }

  if (!open) {
    if (!showOpenButton) return null
    return createPortal(
      <button
        type="button"
        className="workspace-agent-sidebar-icon ml-auto"
        onClick={onToggleOpen}
        title={t('agentTabs.openChat')}
        aria-label={t('agentTabs.openChat')}
        data-testid="workspace-agent-open"
      >
        <Sparkles className="size-4" />
      </button>,
      portal,
    )
  }

  return createPortal(
    <div className="workspace-agent-topbar">
      <div className="workspace-agent-tabs" role="tablist" ref={tabsRef}>
        {openSessions.length ? (
          openSessions.map((session) => (
            <div
              key={session.id}
              className={cn(
                'workspace-agent-tab',
                activeSessionId === session.id && 'is-active',
              )}
              onContextMenu={(event) => openContextMenu(event, session.id)}
            >
              <button
                type="button"
                role="tab"
                aria-selected={activeSessionId === session.id}
                className="workspace-agent-tab-label"
                title={tabTitle(session)}
                onClick={() => onSelectSession(session)}
              >
                {tabTitle(session)}
              </button>
              <button
                type="button"
                className="workspace-agent-tab-close"
                title={t('agentTabs.closeChat')}
                aria-label={t('agentTabs.closeChat')}
                onClick={(event) => {
                  event.stopPropagation()
                  onCloseSession(session)
                }}
              >
                <X className="size-3" />
              </button>
            </div>
          ))
        ) : (
          <span className="workspace-agent-tabs-empty">{t('agentTabs.emptyTitle')}</span>
        )}
      </div>
      <div className="workspace-agent-topbar-actions">
        <button
          type="button"
          className="workspace-agent-sidebar-icon"
          onClick={onCreateSession}
          title={t('agentTabs.newChat')}
          aria-label={t('agentTabs.newChat')}
        >
          <Plus className="size-4" />
        </button>
        <WorkspaceAgentHistory
          open={historyOpen}
          onOpenChange={(next) => { if (next !== historyOpen) onToggleHistory() }}
          sessions={sessions}
          activeSessionId={activeSessionId}
          chats={chats}
          onSelectSession={onSelectSession}
          anchor={(
            <button
              type="button"
              className={cn('workspace-agent-sidebar-icon', historyOpen && 'is-active')}
              onClick={onToggleHistory}
              title={t('agentTabs.viewHistory')}
              aria-label={t('agentTabs.viewHistory')}
              aria-expanded={historyOpen}
            >
              <History className="size-4" />
            </button>
          )}
        />
        <button
          type="button"
          className="workspace-agent-sidebar-icon"
          onClick={onToggleOpen}
          title={t('agentTabs.collapseChat')}
          aria-label={t('agentTabs.collapseChat')}
          data-testid="workspace-agent-collapse"
        >
          <ChevronsRight className="size-4" />
        </button>
      </div>

      {contextMenu ? (
        <WorkspaceTabContextMenu
          position={{ x: contextMenu.x, y: contextMenu.y }}
          items={buildContextMenuItems(contextMenu.sessionId)}
          onClose={() => setContextMenu(null)}
        />
      ) : null}
    </div>,
    portal,
  )
}
