import type { ReactNode } from 'react'
import type { AgentId } from '@/api/agent'
import { ClaudeLogo, CodexLogo, GeminiLogo, GrokLogo } from '@/components/BrandLogos'
import { KitionLogoMark } from '@/components/KitionLogoMark'
import { cn } from '@/lib/cn'

/** What the badge names: an agent of Kition, or an AI app that uses Kition. */
type LogoId = AgentId | 'cursor'

const LOGOS: Partial<Record<LogoId, () => ReactNode>> = {
  kition: () => <KitionLogoMark small alt="" />,
  codex: () => <CodexLogo />,
  'codex-terminal': () => <CodexLogo />,
  claude: () => <ClaudeLogo />,
  gemini: () => <GeminiLogo />,
  grok: () => <GrokLogo />,
}

/**
 * An agent's logo beside its name; an agent without one shows its first two letters. `large` is
 * the 32 px badge that heads AI Chat's empty state.
 */
export function AgentLogo({ id, size = 'small' }: { id: LogoId; size?: 'small' | 'large' }) {
  return (
    <span aria-hidden="true" className={cn('agent-monogram', size === 'large' && 'is-large')} data-agent={id}>
      {LOGOS[id]?.() ?? id.slice(0, 2)}
    </span>
  )
}
