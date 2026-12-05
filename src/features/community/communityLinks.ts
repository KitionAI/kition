export { formatCompactCount } from '@/lib/compactCount'

/**
 * Kition's community: the same addresses as the website's `SITE_LINKS` (kition-websites
 * `content/site/site-links.ts`: `githubRepo`, `discord`, `reddit`) and the native Help menu
 * (`src-tauri/src/menu.rs`, `COMMUNITY`). They open in the system's browser, never in the app.
 */
export const COMMUNITY_LINKS = [
  { id: 'github', url: 'https://github.com/KitionAI/kition' },
  { id: 'discord', url: 'https://discord.gg/bFSjRDjVY' },
  { id: 'reddit', url: 'https://www.reddit.com/r/Kition' },
] as const

export type CommunityLinkId = (typeof COMMUNITY_LINKS)[number]['id']

/** The repository whose stargazer count the GitHub button shows. */
export const GITHUB_REPO_API = 'https://api.github.com/repos/KitionAI/kition'

/** Where the count is kept between runs, with when it was last asked for. */
export const GITHUB_STARS_STORAGE_KEY = 'kition.community.github-stars.v1'

/** GitHub is asked at most once a day, whether or not it answered. */
const GITHUB_STARS_MAX_AGE_MS = 24 * 60 * 60 * 1000

type StoredStars = { count: number | null; checkedAt: number }

function readStored(storage: Storage): StoredStars | null {
  try {
    const value = JSON.parse(storage.getItem(GITHUB_STARS_STORAGE_KEY) ?? 'null') as Partial<StoredStars> | null
    if (!value || typeof value.checkedAt !== 'number') return null
    return { count: typeof value.count === 'number' && Number.isFinite(value.count) ? value.count : null, checkedAt: value.checkedAt }
  } catch {
    return null
  }
}

/** The count kept from the last time GitHub was asked, or null. */
export function storedGithubStars(storage: Storage = localStorage): number | null {
  return readStored(storage)?.count ?? null
}

/**
 * The repository's stargazer count: the kept one while it is less than a day old, else GitHub's
 * answer (kept with the time it was asked). A failed request keeps the last count and is not
 * repeated within the day; it never throws.
 */
export async function refreshGithubStars(
  { storage = localStorage, fetcher = fetch, now = Date.now() }: { storage?: Storage; fetcher?: typeof fetch; now?: number } = {},
): Promise<number | null> {
  const stored = readStored(storage)
  if (stored && now - stored.checkedAt >= 0 && now - stored.checkedAt < GITHUB_STARS_MAX_AGE_MS) return stored.count
  let count = stored?.count ?? null
  try {
    const response = await fetcher(GITHUB_REPO_API, { headers: { Accept: 'application/vnd.github+json' } })
    if (response.ok) {
      const body = (await response.json()) as { stargazers_count?: unknown }
      if (typeof body.stargazers_count === 'number' && Number.isFinite(body.stargazers_count)) count = body.stargazers_count
    }
  } catch {
    // Offline or refused: the button shows the kept count, or none.
  }
  try {
    storage.setItem(GITHUB_STARS_STORAGE_KEY, JSON.stringify({ count, checkedAt: now }))
  } catch {
    // Storage full or blocked: asked again next run.
  }
  return count
}
