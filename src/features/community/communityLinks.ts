import addresses from './community-links.json'

/**
 * Kition's community, in the order the window shows it. The addresses live in
 * `community-links.json` alone, which the native Help menu reads too (`src-tauri/src/menu.rs`). They
 * open in the system's browser, never in the app.
 */
export const COMMUNITY_LINKS = [
  { id: 'github', url: addresses.github },
  { id: 'discord', url: addresses.discord },
  { id: 'reddit', url: addresses.reddit },
  { id: 'sponsor', url: addresses.sponsor },
] as const

export type CommunityLinkId = (typeof COMMUNITY_LINKS)[number]['id']
