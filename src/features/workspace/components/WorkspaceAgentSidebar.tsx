import { LoaderCircleIcon as LoaderCircle } from '@kition/tessera/icons/react'
import { Button } from '@kition/tessera/ui'
import type { ComponentProps } from 'react'
import { useTranslation } from 'react-i18next'
import { AgentChatPanel } from '@/features/agent/components/AgentChatPanel'
import { AgentTerminalPanel } from '@/features/agent/public'
import type { AgentPanelEmptyState } from '@/features/workspace/hooks/useWorkspaceAgentPanel'
import './WorkspaceAgentPane.css'

/** The panel without a chat: it says why, and each reason but waiting has the button that ends it. */
function NoChat({ state, onNewChat, onOpenHistory }: {
  state: AgentPanelEmptyState
  onNewChat?: () => void
  onOpenHistory?: () => void
}) {
  const { t } = useTranslation('workspace')
  if (state === 'starting') {
    return (
      <div className="workspace-agent-no-chat" role="status" data-testid="agent-panel-empty" data-state={state}>
        <LoaderCircle className="size-5 animate-spin" />
        <p>{t('agentSidebar.starting')}</p>
      </div>
    )
  }
  const failed = state === 'failed'
  return (
    <div className="workspace-agent-no-chat" role={failed ? 'alert' : undefined} data-testid="agent-panel-empty" data-state={state}>
      <p>{t(failed ? 'agentSidebar.failed' : 'agentSidebar.none')}</p>
      <div className="workspace-agent-no-chat-actions">
        {onNewChat ? <Button size="sm" onClick={onNewChat}>{t(failed ? 'agentSidebar.retry' : 'agentTabs.newChat')}</Button> : null}
        {onOpenHistory ? <Button size="sm" variant="secondary" onClick={onOpenHistory}>{t('agentTabs.viewHistory')}</Button> : null}
      </div>
    </div>
  )
}

export function WorkspaceAgentSidebar({
  panelProps, terminalProps = null, rootPath = '', emptyState = 'none', onNewChat, onOpenHistory,
}: {
  panelProps: ComponentProps<typeof AgentChatPanel> | null
  /** A session whose agent runs in its own terminal (Claude Code, Codex's command line). */
  terminalProps?: ComponentProps<typeof AgentTerminalPanel> | null
  rootPath?: string
  emptyState?: AgentPanelEmptyState
  onNewChat?: () => void
  /** Absent while the workspace has no chats to look through. */
  onOpenHistory?: () => void
}) {
  return (
    <aside className="workspace-agent-sidebar">
      <div className="workspace-agent-sidebar-body">
        {terminalProps ? (
          <AgentTerminalPanel key={`${rootPath}:${terminalProps.sessionId}`} {...terminalProps} />
        ) : panelProps ? (
          <AgentChatPanel key={`${rootPath}:${panelProps.session.id}`} {...panelProps} />
        ) : (
          <NoChat state={emptyState} onNewChat={onNewChat} onOpenHistory={onOpenHistory} />
        )}
      </div>
    </aside>
  )
}
