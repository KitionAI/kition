import { useEffect } from 'react'

import { useTranslation } from 'react-i18next'

import { notify } from '@/lib/notify'

type UseWorkspaceErrorNoticeOptions = {
  error: string
  /** The error is the Agent asking for a model; offer the settings shortcut. */
  agentNeedsModelConfig: boolean
  onOpenModelSettings?: () => void
}

/** One persistent toast for the workspace-level error, cleared when the error clears. */
export function useWorkspaceErrorNotice({ error, agentNeedsModelConfig, onOpenModelSettings }: UseWorkspaceErrorNoticeOptions) {
  const { t } = useTranslation('agent')
  const openSettings = agentNeedsModelConfig ? onOpenModelSettings : undefined
  // Only the toast with the settings action is named again on a change of language: an error
  // toast that has gone must not come back.
  const configureLabel = openSettings ? t('composer.configure') : null
  useEffect(() => {
    const id = 'workspace-error'
    if (!error) {
      notify.dismiss(id)
      return
    }
    if (openSettings && configureLabel) {
      notify.persistentError(error, { label: configureLabel, onClick: openSettings }, { id })
    } else {
      notify.error(error, { id })
    }
  }, [error, openSettings, configureLabel])
}
