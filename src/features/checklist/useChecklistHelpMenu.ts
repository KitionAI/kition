import { useEffect } from 'react'
import { useTranslation } from 'react-i18next'
import { setHelpMenuLabels } from '@/services/desktopClient/runtime'
import { useChecklistProgress } from './useChecklistProgress'

/** Names the Help menu's Getting Started rows in the window's language, Getting Started with the checklist's progress. */
export function useChecklistHelpMenu() {
  const { t, i18n } = useTranslation('workspace')
  const progress = useChecklistProgress()
  const done = progress?.done ?? 0
  const total = progress?.total ?? 0
  useEffect(() => {
    const gettingStarted = total > 0 && done < total
      ? t('checklist.menu.progress', { done, total })
      : t('checklist.menu.gettingStarted')
    void setHelpMenuLabels({ gettingStarted, reopenOnboarding: t('checklist.menu.reopenOnboarding') })
      .catch((error: unknown) => console.warn('[checklist] could not update the Help menu', error))
  }, [done, total, t, i18n.language])
}
