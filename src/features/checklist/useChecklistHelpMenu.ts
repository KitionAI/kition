import { useEffect } from 'react'
import { useTranslation } from 'react-i18next'
import { nameNativeMenu } from '@/services/desktopClient/runtime'
import { useChecklistProgress } from './useChecklistProgress'

/** Names the menu bar in the window's language, the Help menu's Getting Started with the checklist's progress. */
export function useChecklistHelpMenu() {
  const { i18n } = useTranslation('workspace')
  const progress = useChecklistProgress()
  const done = progress?.done ?? 0
  const total = progress?.total ?? 0
  useEffect(() => {
    void nameNativeMenu({ done, total })
      .catch((error: unknown) => console.warn('[checklist] could not update the Help menu', error))
  }, [done, total, i18n.language])
}
