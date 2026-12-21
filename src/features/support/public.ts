/**
 * Public entry of the support feature for other features: the support and privacy rows of
 * Settings, and the Help menu's actions (Send Feedback opens the window's feedback dialog, which
 * the shell mounts), which the command palette offers too. Import from here, never from internal
 * modules (enforced by tooling/dependency-cruiser.cjs).
 */
export { SupportAndTrustSettings } from './components/SupportAndTrustSettings'
export { KITION_CHANGELOG_URL, KITION_DOCUMENTATION_URL, runHelpAction } from './helpActions'
