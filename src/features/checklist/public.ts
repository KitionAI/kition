/**
 * Public entry of the Getting Started checklist for other features: six items, each checked off
 * when the person does the real thing (recorded in the install-level usage state,
 * `src/services/desktopState.ts`), shown on the workspace's home, in Settings › Help & feedback and
 * in the Help menu. Import from here, never from internal modules (enforced by
 * tooling/dependency-cruiser.cjs).
 */
export type { ChecklistProgress } from './checklistModel'
export { goToChecklistItem, onChecklistGo, useGoToChecklistItem } from './checklistNavigation'
export { GettingStartedChecklist } from './GettingStartedChecklist'
export { useChecklistHelpMenu } from './useChecklistHelpMenu'
export { useChecklistProgress } from './useChecklistProgress'
