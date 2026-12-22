import { BotIcon as Bot } from '@kition/tessera/icons/react'
import type { ComponentProps } from 'react'
import { useTranslation } from 'react-i18next'
import { AgentChatPanel } from '@/features/agent/components/AgentChatPanel'
import { AgentTerminalPanel } from '@/features/agent/public'
import './WorkspaceAgentPane.css'

export function WorkspaceAgentSidebar({
  panelProps, terminalProps = null, rootPath = '',
}: {
  panelProps: ComponentProps<typeof AgentChatPanel> | null
  /** A session whose agent runs in its own terminal (Claude Code, Codex's command line). */
  terminalProps?: ComponentProps<typeof AgentTerminalPanel> | null
  rootPath?: string
}) {
  const { t } = useTranslation('workspace')
  return (
    <aside className="workspace-agent-sidebar">
      <div className="workspace-agent-sidebar-body">
        {terminalProps ? (
          <AgentTerminalPanel key={`${rootPath}:${terminalProps.sessionId}`} {...terminalProps} />
        ) : panelProps ? (
          <AgentChatPanel key={`${rootPath}:${panelProps.session.id}`} {...panelProps} />
        ) : (
          <div className="workspace-agent-sidebar-empty is-body">
            <Bot className="size-5" />
            <span>{t('agentSidebar.empty')}</span>
          </div>
        )}
      </div>
    </aside>
  )
}
