import type { ReactNode } from 'react'
import { NetworkIcon } from '@kition/tessera/icons/react'
import type { DesktopProviderKind } from '@/types/desktopSettings'
import { cn } from '@/lib/cn'
import { AnthropicLogo, DeepSeekLogo, KimiLogo, OpenAiLogo } from './BrandLogos'
import { KitionLogoMark } from './KitionLogoMark'

const LOGOS: Record<DesktopProviderKind, () => ReactNode> = {
  kition_console: () => <KitionLogoMark small alt="" />,
  openai: () => <OpenAiLogo />,
  anthropic: () => <AnthropicLogo />,
  deepseek: () => <DeepSeekLogo />,
  kimi: () => <KimiLogo />,
  custom: () => <NetworkIcon />,
}

/** An AI provider's logo beside its name; 16 px unless `className` says another size. */
export function ProviderLogo({ kind, className }: { kind: DesktopProviderKind; className?: string }) {
  return (
    <span aria-hidden="true" className={cn('inline-grid size-4 shrink-0 text-foreground [&>*]:size-full', className)} data-provider={kind}>
      {LOGOS[kind]()}
    </span>
  )
}
