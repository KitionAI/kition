import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { openExternalURL } from '@/services/desktop'

import { DiscordMark, GithubMark, RedditMark } from './BrandMarks'
import { COMMUNITY_LINKS, formatCompactCount, refreshGithubStars, storedGithubStars, type CommunityLinkId } from './communityLinks'

const MARKS: Record<CommunityLinkId, typeof GithubMark> = { github: GithubMark, discord: DiscordMark, reddit: RedditMark }

/**
 * Kition's community at the top bar's end: GitHub (with the repository's star count), Discord and
 * Reddit, each a quiet brand mark that takes its brand's colour on hover and opens its page in the
 * system's browser.
 */
export function CommunityLinks() {
  const { t } = useTranslation('workspace')
  const [stars, setStars] = useState<number | null>(() => storedGithubStars())
  useEffect(() => {
    let live = true
    void refreshGithubStars().then((count) => {
      if (live) setStars(count)
    })
    return () => {
      live = false
    }
  }, [])
  return (
    <div className="app-topbar-community" data-testid="community-links">
      {COMMUNITY_LINKS.map(({ id, url }) => {
        const Mark = MARKS[id]
        const label = t(`community.${id}`)
        return (
          <button
            key={id}
            type="button"
            className="app-topbar-community-link"
            data-brand={id}
            onClick={() => void openExternalURL(url)}
            aria-label={label}
            title={label}
            data-testid={`community-link-${id}`}
          >
            <Mark />
            {id === 'github' && stars !== null ? (
              <span className="app-topbar-community-count" data-testid="community-github-stars">
                ★ {formatCompactCount(stars)}
              </span>
            ) : null}
          </button>
        )
      })}
    </div>
  )
}
