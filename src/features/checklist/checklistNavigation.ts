import type { ChecklistItem } from '@/services/desktopState'

const GO_EVENT = 'kition:checklist:go'

/**
 * Takes the person to where checklist item `item` is done: the window closes Settings and opens
 * the command palette (`src/app/Shell.tsx`); the workspace opens the document, its history or AI
 * Chat (`useChecklistDestinations`).
 */
export function goToChecklistItem(item: ChecklistItem) {
  window.dispatchEvent(new CustomEvent(GO_EVENT, { detail: { item } }))
}

/** Calls `handler` with each item the person asked to be taken to; answers the function that stops it. */
export function onChecklistGo(handler: (item: ChecklistItem) => void): () => void {
  const listener = (event: Event) => {
    const item = (event as CustomEvent<{ item?: ChecklistItem }>).detail?.item
    if (item) handler(item)
  }
  window.addEventListener(GO_EVENT, listener)
  return () => window.removeEventListener(GO_EVENT, listener)
}
