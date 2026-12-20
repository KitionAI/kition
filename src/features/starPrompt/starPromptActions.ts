import { useEffect, useState } from 'react'
import { COMMUNITY_LINKS } from '@/features/community/public'
import { openExternalURL } from '@/services/desktop'
import { loadDesktopState, subscribeDesktopState, updateDesktopState, type DesktopUsageState } from '@/services/desktopState'
import { withStarPromptPutOff, withStarPromptStarred } from './starPromptRules'

/** Kition's repository, from `community-links.json` (the address the Help menu's row opens too). */
const GITHUB_URL = COMMUNITY_LINKS.find((link) => link.id === 'github')?.url ?? ''

/**
 * The renderer action the native Help menu sends after its "Star Kition on GitHub" row opened the
 * page (`src-tauri/src/menu.rs`).
 */
export const HELP_MENU_STARRED_ACTION = 'community.github'

function store(change: (state: DesktopUsageState) => DesktopUsageState) {
  return updateDesktopState(change).then(
    () => undefined,
    (error: unknown) => console.warn('[star-prompt] could not store the answer', error),
  )
}

/** Answers the star prompt for good: it never shows again (the Help menu's row, or after the page opened). */
export function completeStarPrompt(): Promise<void> {
  return store(withStarPromptStarred)
}

/** Later, × or Escape on the card: the next ask waits 14 days and twice the use. */
export function putOffStarPrompt(now = new Date()): Promise<void> {
  return store((state) => withStarPromptPutOff(state, now))
}

/**
 * Opens Kition's GitHub page in the system's browser (never in the app, and nothing is asked of
 * the site) and answers the star prompt for good.
 */
export function starKitionOnGitHub(): Promise<void> {
  const opened = openExternalURL(GITHUB_URL).catch((error: unknown) => console.warn('[star-prompt] could not open the page', error))
  return Promise.all([opened, completeStarPrompt()]).then(() => undefined)
}

/** Whether the person used a "Star on GitHub" (the card, Settings › About or the Help menu); follows changes. */
export function useStarredOnGitHub(): boolean {
  const [starred, setStarred] = useState(false)
  useEffect(() => {
    let live = true
    const stop = subscribeDesktopState((state) => setStarred(state.starPrompt.completed))
    void loadDesktopState().then(
      (state) => {
        if (live) setStarred((known) => known || state.starPrompt.completed)
      },
      () => undefined,
    )
    return () => {
      live = false
      stop()
    }
  }, [])
  return starred
}
