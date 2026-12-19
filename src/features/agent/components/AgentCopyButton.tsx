import { CheckIcon as Check, CopyIcon as Copy } from '@kition/tessera/icons/react'
import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { IconButton } from '@kition/tessera/ui'

/** How long the check mark stays after a copy. */
const AGENT_COPIED_MS = 1500

/** Copies `text`; its icon turns into a check mark for 1.5 s, with no toast. */
export function AgentCopyButton({ text, label, className, testId }: {
  text: () => string
  label: string
  className?: string
  testId?: string
}) {
  const { t } = useTranslation('agent')
  const [copied, setCopied] = useState(false)
  const timer = useRef<number | null>(null)
  useEffect(() => () => {
    if (timer.current !== null) window.clearTimeout(timer.current)
  }, [])

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text())
    } catch {
      return
    }
    setCopied(true)
    if (timer.current !== null) window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => {
      timer.current = null
      setCopied(false)
    }, AGENT_COPIED_MS)
  }

  return (
    <IconButton
      icon={copied ? Check : Copy}
      label={copied ? t('messageActions.copied') : label}
      size="2xs"
      className={className}
      data-copied={copied ? 'true' : undefined}
      data-testid={testId}
      onClick={() => void copy()}
    />
  )
}
