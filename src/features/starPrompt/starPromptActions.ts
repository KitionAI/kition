import { useEffect, useState } from 'react'
import { COMMUNITY_LINKS } from '@/features/community/public'
import { openExternalURL } from '@/services/desktop'
import { claimDesktopState, loadDesktopState, subscribeDesktopState } from '@/services/desktopState'
import { withStarPromptStarred } from './starPromptRules'

/** Kition's repository, from `community-links.json` (the address the Help menu's row opens too). */
const GITHUB_URL = COMMUNITY_LINKS.find((link) => link.id === 'github')?.url ?? ''

/**
 * The renderer action the native Help menu sends after its "Star Kition on GitHub" row opened the
 * page (`src-tauri/src/menu.rs`).
 */
export const HELP_MENU_STARRED_ACTION = 'community.github'

/** An answer this window could not store yet: kept in memory and tried again (`storeUnstoredStarAnswer`). */
let unstored = false
let storing: Promise<void> | null = null

function storeAnswer(): Promise<void> {
  storing ??= claimDesktopState((state) => (state.starPrompt.completed ? null : withStarPromptStarred(state)))
    .then(
      () => {
        unstored = false
      },
      (error: unknown) => console.warn('[star-prompt] could not store the answer; it is tried again at the next change', error),
    )
    .finally(() => {
      storing = null
    })
  return storing
}

/**
 * Answers the star prompt for good: it never shows again (after the page opened from the card or
 * Settings › About). The Help menu's row stores the answer in the shell itself, since no window may
 * be open; its renderer action then lands here, which reads that answer (`refresh`) and stores it
 * only if it is not stored yet. An answer that cannot be stored is kept until it is: the prompt
 * tries it again at the next change of the state and when it starts, and never asks meanwhile.
 */
export function completeStarPrompt(): Promise<void> {
  unstored = true
  return storing ? storing.then(storeAnswer) : storeAnswer()
}

/** Whether this window has an answer it could not store yet. */
export function starAnswerUnstored(): boolean {
  return unstored
}

/** Tries again to store an answer this window could not store, unless it is being stored. */
export function storeUnstoredStarAnswer(): void {
  if (unstored && !storing) void storeAnswer()
}

/**
 * Opens Kition's GitHub page in the system's browser (never in the app, and nothing is asked of
 * the site) and, once the opener confirmed it opened, answers the star prompt for good. A page that
 * did not open (no browser, a blocked pop-up in the web preview) answers nothing.
 */
export async function starKitionOnGitHub(): Promise<void> {
  let opened = false
  try {
    opened = await openExternalURL(GITHUB_URL)
  } catch (error) {
    console.warn('[star-prompt] could not open the page', error)
    return
  }
  if (!opened) {
    console.warn('[star-prompt] the page did not open')
    return
  }
  await completeStarPrompt()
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
