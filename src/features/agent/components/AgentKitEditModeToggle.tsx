import { useTranslation } from 'react-i18next'
import { Settings2Icon as Settings2 } from '@kition/tessera/icons/react'
import { IconButton, Segmented } from '@kition/tessera/ui'
import { openSettings } from '@/features/settings/public'
import { setAgentKitEditMode, useAgentKitEditMode } from '@/features/agent/lib/agentKitEditMode'
import type { AgentKitEditMode } from '@/api/agent'

/**
 * How the agent writes to kit documents, in words: Edit directly (live) or Draft first (a draft to
 * review), and a link to the same setting's row in Settings › Local agents.
 */
export function AgentKitEditModeToggle({ disabled, fill = false }: { disabled?: boolean; fill?: boolean }) {
  const { t } = useTranslation('agent')
  const mode = useAgentKitEditMode()
  return (
    <span
      className="agent-ai-kit-edit-mode"
      title={mode === 'draft' ? t('kitEditMode.draftHint') : t('kitEditMode.liveHint')}
      data-testid="agent-kit-edit-mode"
      data-mode={mode}
    >
      <Segmented<AgentKitEditMode>
        label={t('kitEditMode.label')}
        value={mode}
        segments={[
          { value: 'live', label: t('kitEditMode.live') },
          { value: 'draft', label: t('kitEditMode.draft') },
        ]}
        disabled={disabled}
        onChange={setAgentKitEditMode}
        size="2xs"
        fill={fill}
        testId="agent-kit-edit-mode"
      />
      <IconButton
        icon={Settings2}
        size="3xs"
        variant="ghost"
        className="agent-ai-kit-edit-mode-settings"
        label={t('kitEditMode.openSettings')}
        onClick={() => openSettings({ page: 'agents', row: 'agents.kitEditMode' })}
        data-testid="agent-kit-edit-mode-settings"
      />
    </span>
  )
}
