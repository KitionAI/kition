import type { ComponentType } from 'react'
import { useTranslation } from 'react-i18next'

import { cn } from '@/lib/cn'
import { openExternalURL } from '@/services/desktop'

import { DiscordMark, GithubMark, HeartMark, RedditMark } from './BrandMarks'
import { COMMUNITY_LINKS, type CommunityLinkId } from './communityLinks'

const MARKS: Record<CommunityLinkId, ComponentType> = { github: GithubMark, discord: DiscordMark, reddit: RedditMark, sponsor: HeartMark }

/**
 * Kition's community at the window's top left, after the macOS window controls: the GitHub,
 * Discord and Reddit marks and Sponsor (a heart), quiet until hovered (then in their brand's colour), each opening its
 * page in the system's browser. The sidebar's header shows them while the sidebar is open, the top
 * bar while it is collapsed (`placement`).
 */
export function CommunityLinks({ placement }: { placement: 'sidebar' | 'topbar' }) {
  const { t } = useTranslation('workspace')
  return (
    <div className={cn('community-links', placement === 'topbar' ? 'community-links--topbar' : 'community-links--sidebar')} data-testid={`community-links-${placement}`}>
      {COMMUNITY_LINKS.map(({ id, url }) => {
        const Mark = MARKS[id]
        const label = t(`community.${id}`)
        return (
          <button
            key={id}
            type="button"
            className="community-link"
            data-brand={id}
            onClick={() => void openExternalURL(url)}
            aria-label={label}
            title={label}
            data-testid={`community-link-${id}`}
          >
            <Mark />
          </button>
        )
      })}
    </div>
  )
}
