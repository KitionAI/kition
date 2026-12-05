import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { describe, expect, it, vi } from 'vitest'

vi.mock('@/services/desktop', () => ({ openExternalURL: vi.fn() }))

import { openExternalURL } from '@/services/desktop'

import { COMMUNITY_LINKS } from './communityLinks'
import { CommunityLinks } from './TopbarCommunity'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

describe('CommunityLinks', () => {
  it('are GitHub, Discord and Reddit at the website’s addresses', () => {
    expect(COMMUNITY_LINKS).toEqual([
      { id: 'github', url: 'https://github.com/KitionAI/kition' },
      { id: 'discord', url: expect.stringMatching(/^https:\/\/discord\.(gg|com)\/\S+$/) },
      { id: 'reddit', url: 'https://www.reddit.com/r/Kition' },
      { id: 'sponsor', url: 'https://sponsor.kition.ai' },
    ])
  })

  it('shows the three marks in order, each opening its page in the browser, and asks no one for anything', async () => {
    const fetcher = vi.spyOn(globalThis, 'fetch')
    const container = document.createElement('div')
    document.body.appendChild(container)
    const root = createRoot(container)
    await act(async () => root.render(createElement(CommunityLinks, { placement: 'sidebar' })))
    const buttons = [...container.querySelectorAll<HTMLButtonElement>('button')]
    expect(buttons.map((button) => button.title)).toEqual(['Star Kition on GitHub', 'Join the Discord', 'Kition on Reddit', 'Sponsor Kition'])
    expect(buttons.map((button) => button.textContent)).toEqual(['', '', '', ''])
    for (const button of buttons) await act(async () => button.click())
    expect(vi.mocked(openExternalURL).mock.calls.map(([url]) => url)).toEqual(COMMUNITY_LINKS.map(({ url }) => url))
    expect(fetcher).not.toHaveBeenCalled()
    await act(async () => root.unmount())
    container.remove()
  })
})
