/**
 * Public entry of the support feature for other features: the support and privacy rows of
 * Settings, opening the feedback dialog (one per window, which the shell mounts), and the Help
 * menu's actions, which the command palette offers too. Import from here, never from internal
 * modules (enforced by tooling/dependency-cruiser.cjs).
 */
export { SupportAndTrustSettings } from './components/SupportAndTrustSettings'
export { openFeedbackDialog } from './feedbackDialog'
export { KITION_CHANGELOG_URL, KITION_DOCUMENTATION_URL, runHelpAction } from './helpActions'
