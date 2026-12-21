/**
 * Public entry of the account feature for other features. Import from
 * here, never from internal modules (enforced by tooling/dependency-cruiser.cjs).
 */
export { useKitionAccount } from './hooks/useKitionAccount'
export { onKitionSignOut } from './lib/signOut'
export { getKitionAccountLinks } from './lib/accountLinks'
export { isKitionAccountSessionUsable } from './lib/accountState'
export { KitionAccountPanel } from './components/KitionAccountPanel'
export type { KitionAccountStatus } from './lib/accountState'
