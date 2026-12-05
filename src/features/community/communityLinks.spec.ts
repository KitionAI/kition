import { describe, expect, it, vi } from 'vitest'

import { COMMUNITY_LINKS, formatCompactCount, GITHUB_REPO_API, GITHUB_STARS_STORAGE_KEY, refreshGithubStars, storedGithubStars } from './communityLinks'

const DAY = 24 * 60 * 60 * 1000

function memoryStorage(): Storage {
  const values = new Map<string, string>()
  return {
    get length() { return values.size },
    clear: () => values.clear(),
    getItem: (key) => values.get(key) ?? null,
    key: (index) => [...values.keys()][index] ?? null,
    removeItem: (key) => void values.delete(key),
    setItem: (key, value) => void values.set(key, value),
  }
}

const answer = (body: unknown, ok = true) => vi.fn(async () => ({ ok, json: async () => body }) as Response)

describe('community links', () => {
  it('are GitHub, Discord and Reddit at the website’s addresses', () => {
    expect(COMMUNITY_LINKS).toEqual([
      { id: 'github', url: 'https://github.com/KitionAI/kition' },
      { id: 'discord', url: 'https://discord.gg/bFSjRDjVY' },
      { id: 'reddit', url: 'https://www.reddit.com/r/Kition' },
    ])
  })

  it('shortens counts: as they are below the threshold, then k with one decimal and M with two', () => {
    expect(formatCompactCount(0)).toBe('0')
    expect(formatCompactCount(999)).toBe('999')
    expect(formatCompactCount(1000)).toBe('1k')
    expect(formatCompactCount(1234)).toBe('1.2k')
    expect(formatCompactCount(12_345)).toBe('12.3k')
    expect(formatCompactCount(999_999)).toBe('1M')
    expect(formatCompactCount(1_989_655)).toBe('1.99M')
    expect(formatCompactCount(9_999, { plainBelow: 10_000 })).toBe('9999')
    expect(formatCompactCount(12_345, { plainBelow: 10_000 })).toBe('12.3k')
  })

  it('asks GitHub for the star count at most once a day, and keeps it', async () => {
    const storage = memoryStorage()
    const fetcher = answer({ stargazers_count: 1234 })
    await expect(refreshGithubStars({ storage, fetcher, now: 1_000 })).resolves.toBe(1234)
    expect(fetcher).toHaveBeenCalledWith(GITHUB_REPO_API, expect.anything())
    expect(storedGithubStars(storage)).toBe(1234)
    await expect(refreshGithubStars({ storage, fetcher: answer({ stargazers_count: 9 }), now: 1_000 + DAY - 1 })).resolves.toBe(1234)
    expect(fetcher).toHaveBeenCalledTimes(1)
    const later = answer({ stargazers_count: 1300 })
    await expect(refreshGithubStars({ storage, fetcher: later, now: 1_000 + DAY })).resolves.toBe(1300)
    expect(later).toHaveBeenCalledTimes(1)
  })

  it('shows no count when GitHub cannot be asked, and does not ask again that day', async () => {
    const storage = memoryStorage()
    const failing = vi.fn(async () => { throw new Error('offline') })
    await expect(refreshGithubStars({ storage, fetcher: failing as unknown as typeof fetch, now: 5 })).resolves.toBeNull()
    await expect(refreshGithubStars({ storage, fetcher: failing as unknown as typeof fetch, now: 6 })).resolves.toBeNull()
    expect(failing).toHaveBeenCalledTimes(1)
    const refused = answer({ message: 'rate limited' }, false)
    storage.setItem(GITHUB_STARS_STORAGE_KEY, JSON.stringify({ count: 42, checkedAt: 0 }))
    await expect(refreshGithubStars({ storage, fetcher: refused, now: DAY })).resolves.toBe(42)
    expect(storedGithubStars(storage)).toBe(42)
  })
})
