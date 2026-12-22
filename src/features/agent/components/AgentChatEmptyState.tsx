import type { ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { Empty } from '@kition/tessera/ui'
import {
  BookOpenIcon, FilePlusCornerIcon, GroupIcon, ListChecksIcon, ListTreeIcon, ScanSearchIcon, ScrollTextIcon,
  SearchIcon, SparklesIcon, SpellCheckIcon, StarIcon, type IconComponent,
} from '@kition/tessera/icons/react'
import type { AgentId, AgentStatus } from '@/api/agent'
import { KitIcon } from '@/components/KitIcon'
import type { AgentEmptyStarter } from '../lib/paneEmptyState'
import { AgentMonogram } from './AgentPicker'

/** The icon of a starter that is not a kit's, by its key. */
const ACTION_ICONS: Record<string, IconComponent> = {
  outline: ListTreeIcon,
  summarize: ScrollTextIcon,
  proofread: SpellCheckIcon,
  checklist: ListChecksIcon,
  describeEach: ScanSearchIcon,
  groupByTopic: GroupIcon,
  pickHero: StarIcon,
  overview: BookOpenIcon,
  newNote: FilePlusCornerIcon,
  find: SearchIcon,
}

function StarterIcon({ starter }: { starter: AgentEmptyStarter }) {
  if (starter.kit) return <KitIcon kit={starter.kit} small className="size-5" />
  const Icon = ACTION_ICONS[starter.key] ?? SparklesIcon
  return <Icon className="size-4" aria-hidden="true" />
}

/** The marker that stands for the agent list in the local-agents line, so the names can be links. */
const AGENTS_SLOT = '\u0000'

/** "Codex, Gemini, Grok or Claude Code can be used from this computer.", each name linking to its install page. */
function LocalAgentsLine({ agents, onInstall }: { agents: AgentStatus[]; onInstall: (agent: AgentStatus) => void }) {
  const { t, i18n } = useTranslation('agent')
  const [before = '', after = ''] = t('emptyState.localAgents.line', { agents: AGENTS_SLOT }).split(AGENTS_SLOT)
  const parts = new Intl.ListFormat(i18n.resolvedLanguage, { type: 'disjunction' }).formatToParts(agents.map((agent) => agent.name))
  let next = 0
  return (
    <p className="agent-chat-empty__local" data-testid="agent-empty-local-agents">
      {before}
      {parts.map((part, index) => {
        if (part.type !== 'element') return <span key={index}>{part.value}</span>
        const agent = agents[next++]
        return (
          <button
            key={index}
            type="button"
            className="agent-chat-empty__local-link"
            title={t('emptyState.localAgents.install', { agent: agent.name })}
            onClick={() => onInstall(agent)}
          >
            {part.value}
          </button>
        )
      })}
      {after}
    </p>
  )
}

type AgentChatEmptyStateProps = {
  agentId: AgentId
  title: string
  description: string
  starters: AgentEmptyStarter[]
  onPick: (starter: AgentEmptyStarter) => void
  /** What replaces the starters while the agent cannot answer yet (no model, no sign-in). */
  blocker?: ReactNode
  /** The agents that could run on this computer, when none of them is installed. */
  missingLocalAgents?: AgentStatus[]
  onInstallAgent?: (agent: AgentStatus) => void
}

/**
 * AI Chat before the first message, at the bottom of the transcript just above the composer: the
 * agent's badge, "Work on <document> with <agent>" and what it can do in its header, drawn by
 * Tessera's `Empty`, and three starters under it. A starter fills the composer; it never sends.
 */
export function AgentChatEmptyState({
  agentId, title, description, starters, onPick, blocker, missingLocalAgents = [], onInstallAgent,
}: AgentChatEmptyStateProps) {
  const { t } = useTranslation('agent')
  return (
    <section className="agent-chat-empty" aria-label={title} data-testid="agent-empty-state">
      <header>
        <Empty
          className="agent-chat-empty__body"
          image={<AgentMonogram id={agentId} size="large" />}
          title={<h2 className="agent-chat-empty__title">{title}</h2>}
          description={<p className="agent-chat-empty__description">{description}</p>}
        />
      </header>
      {blocker ?? (
        <div className="agent-chat-suggestion-grid" role="list" aria-label={t('emptyState.startersLabel')}>
          {starters.map((starter) => (
            <div role="listitem" key={starter.key}>
              <button
                type="button"
                className="agent-chat-suggestion-card"
                data-testid="agent-empty-starter"
                onClick={() => onPick(starter)}
              >
                <span className="agent-chat-suggestion-card__icon" aria-hidden="true"><StarterIcon starter={starter} /></span>
                <span className="agent-chat-suggestion-card__text">
                  <span className="agent-chat-suggestion-card__label">{starter.label}</span>
                  <span className="agent-chat-suggestion-card__change">{starter.change}</span>
                </span>
              </button>
            </div>
          ))}
        </div>
      )}
      {missingLocalAgents.length && onInstallAgent ? (
        <LocalAgentsLine agents={missingLocalAgents} onInstall={onInstallAgent} />
      ) : null}
    </section>
  )
}
