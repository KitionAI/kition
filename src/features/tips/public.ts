/**
 * Public entry of the tips feature for other features: the contextual tips and the "what's new"
 * card the shell mounts, and the moments a tip may follow. Import from here, never from internal
 * modules (enforced by tooling/dependency-cruiser.cjs).
 */
export { Tips } from './Tips'
export { WhatsNew } from './WhatsNew'
export { noteDocumentSaved, noteTipMoment } from './tipMoments'
