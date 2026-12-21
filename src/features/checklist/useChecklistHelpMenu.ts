import { useEffect } from 'react'
import { useTranslation } from 'react-i18next'
import { nameNativeMenu } from '@/services/desktopClient/runtime'
import type { ChecklistProgress } from './checklistModel'
import { useChecklistProgress } from './useChecklistProgress'

/**
 * Names the menu bar in the window's language, the Help menu's Getting Started with the checklist's
 * progress; answers that progress (`null` until it is read) for the command palette's items.
 */
export function useChecklistHelpMenu(): ChecklistProgress | null {
  const { i18n } = useTranslation('workspace')
  const progress = useChecklistProgress()
  const done = progress?.done ?? 0
  const total = progress?.total ?? 0
  useEffect(() => {
    void nameNativeMenu({ done, total })
      .catch((error: unknown) => console.warn('[checklist] could not update the Help menu', error))
  }, [done, total, i18n.language])
  return progress
}
