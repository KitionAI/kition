/**
 * Public entry of Kition's community links: GitHub (with its star count), Discord and Reddit at the
 * top bar's end, opened in the system's browser. Import from here, never from internal modules
 * (enforced by tooling/dependency-cruiser.cjs).
 */
export { CommunityLinks } from './TopbarCommunity'
export { COMMUNITY_LINKS } from './communityLinks'
