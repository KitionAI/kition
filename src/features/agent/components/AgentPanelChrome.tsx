import type { ReactNode } from 'react'
import { cn } from '@/lib/cn'

type AgentPanelHeaderProps = {
  title: string
  subtitle: string
  actions?: ReactNode
  className?: string
  copyClassName?: string
  actionsClassName?: string
}

type AgentPanelEmptyStateProps = {
  icon: ReactNode
  title: string
  description: string
  actions?: ReactNode
}

export function AgentPanelEmptyState({
  icon,
  title,
  description,
  actions,
}: AgentPanelEmptyStateProps) {
  return (
    <div className="agent-chat-empty">
      <span className="agent-chat-empty-icon">{icon}</span>
      <strong>{title}</strong>
      <p>{description}</p>
      {actions ? <div className="agent-chat-empty-actions">{actions}</div> : null}
    </div>
  )
}
