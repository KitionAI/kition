import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { describe, expect, it, vi } from 'vitest'

vi.mock('@/services/desktop', () => ({ openExternalURL: vi.fn() }))

import { openExternalURL } from '@/services/desktop'

import { GITHUB_STARS_STORAGE_KEY } from './communityLinks'
import { CommunityLinks } from './TopbarCommunity'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

describe('CommunityLinks', () => {
  it('shows GitHub with its kept star count, Discord and Reddit, each opening its page in the browser', async () => {
    localStorage.setItem(GITHUB_STARS_STORAGE_KEY, JSON.stringify({ count: 1234, checkedAt: Date.now() }))
    const fetcher = vi.spyOn(globalThis, 'fetch')
    const container = document.createElement('div')
    document.body.appendChild(container)
    const root = createRoot(container)
    await act(async () => root.render(createElement(CommunityLinks)))
    const buttons = [...container.querySelectorAll<HTMLButtonElement>('button')]
    expect(buttons.map((button) => button.title)).toEqual(['Star Kition on GitHub', 'Join the Discord', 'Kition on Reddit'])
    expect(container.querySelector('[data-testid="community-github-stars"]')?.textContent).toBe('★ 1.2k')
    expect(fetcher).not.toHaveBeenCalled()
    for (const button of buttons) await act(async () => button.click())
    expect(vi.mocked(openExternalURL).mock.calls.map(([url]) => url)).toEqual([
      'https://github.com/KitionAI/kition',
      'https://discord.gg/bFSjRDjVY',
      'https://www.reddit.com/r/Kition',
    ])
    await act(async () => root.unmount())
    container.remove()
    localStorage.removeItem(GITHUB_STARS_STORAGE_KEY)
  })
})
