import { useCallback } from 'react'
import { useTranslation } from 'react-i18next'
import { notify } from '@/lib/notify'
import type { ChecklistItem } from '@/services/desktopState'

const GO_EVENT = 'kition:checklist:go'

/**
 * Takes the person to where checklist item `item` is done: the window closes Settings and opens
 * the command palette (`src/app/Shell.tsx`); the workspace opens the document, its history or AI
 * Chat (`useChecklistDestinations`). Answers whether a part of the window took the item (none does
 * while no workspace is open).
 */
export function goToChecklistItem(item: ChecklistItem): boolean {
  return !window.dispatchEvent(new CustomEvent(GO_EVENT, { detail: { item }, cancelable: true }))
}

/**
 * Calls `handler` with each item the person asked to be taken to; `handler` answers `true` when it
 * takes the person there. Answers the function that stops it.
 */
export function onChecklistGo(handler: (item: ChecklistItem) => boolean | void): () => void {
  const listener = (event: Event) => {
    const item = (event as CustomEvent<{ item?: ChecklistItem }>).detail?.item
    if (item && handler(item) === true) event.preventDefault()
  }
  window.addEventListener(GO_EVENT, listener)
  return () => window.removeEventListener(GO_EVENT, listener)
}

/**
 * `goToChecklistItem` for a link the person picks: when nothing in the window can take them there
 * (no workspace is open), a notice says so instead of doing nothing.
 */
export function useGoToChecklistItem(): (item: ChecklistItem) => void {
  const { t } = useTranslation('workspace')
  return useCallback((item: ChecklistItem) => {
    if (goToChecklistItem(item)) return
    notify.info(t('checklist.notices.noWorkspace'), { description: t('checklist.notices.noWorkspaceHint') })
  }, [t])
}
