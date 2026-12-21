/**
 * Public entry of the tips feature for other features: the contextual tips and the "what's new"
 * card the shell mounts. The moments a tip follows are told through the proactive feature
 * (`noteProactiveMoment`). Import from here, never from internal modules (enforced by
 * tooling/dependency-cruiser.cjs).
 */
export { Tips } from './Tips'
export { WhatsNew } from './WhatsNew'
