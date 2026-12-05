/**
 * Kition's community: the same addresses as the website's `SITE_LINKS` (kition-websites
 * `content/site/site-links.ts`: `discord`, `reddit`, `githubRepo`) and the native Help menu
 * (`src-tauri/src/menu.rs`, `COMMUNITY`). They open in the system's browser, never in the app.
 */
export const COMMUNITY_LINKS = [
  { id: 'discord', url: 'https://discord.gg/bFSjRDjVY' },
  { id: 'reddit', url: 'https://www.reddit.com/r/Kition' },
  { id: 'github', url: 'https://github.com/KitionAI/kition' },
] as const

export type CommunityLinkId = (typeof COMMUNITY_LINKS)[number]['id']
