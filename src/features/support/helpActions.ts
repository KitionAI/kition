import { COMMUNITY_LINKS } from '@/features/community/public'
import { leaveSettings, openSettings } from '@/features/settings/public'
import { openExternalURL } from '@/services/desktop'
import { checkForUpdates } from '@/services/desktopUpdates'
import { openFeedbackDialog } from './feedbackDialog'

const repository = COMMUNITY_LINKS.find((link) => link.id === 'github')?.url ?? ''

/** Kition's documentation (its repository's README) and its changelog (the release notes of every release), on GitHub. */
export const KITION_DOCUMENTATION_URL = `${repository}#readme`
export const KITION_CHANGELOG_URL = `${repository}/releases`

/** The address of a community page (`community-links.json`). */
const community = (id: (typeof COMMUNITY_LINKS)[number]['id']) => () => {
  const url = COMMUNITY_LINKS.find((link) => link.id === id)?.url
  if (url) void openExternalURL(url)
}

/**
 * The Help menu's rows that the window handles (their ids in `src-tauri/src/menu.rs`); Getting
 * Started and Reopen Onboarding are the shell's. The command palette and Settings › Help & feedback
 * offer the same, so Windows and Linux, which have no menu bar, reach every one. The community rows
 * of the menu open their page in the shell; the palette opens them here. A row that shows a
 * Settings page leaves the page open now as Back does (`leaveSettings`: asking first when a typed
 * secret is not saved).
 */
const HELP_ACTIONS = {
  'help.keyboardShortcuts': () => leaveSettings(() => openSettings({ page: 'shortcuts' })),
  'help.sendFeedback': openFeedbackDialog,
  'help.documentation': () => void openExternalURL(KITION_DOCUMENTATION_URL),
  'help.changelog': () => void openExternalURL(KITION_CHANGELOG_URL),
  // Settings › Updates is where the check shows its result (and Download or Restart after it).
  'help.checkForUpdates': () => leaveSettings(() => {
    openSettings({ page: 'updates' })
    void checkForUpdates().catch(() => undefined)
  }),
  'community:discord': community('discord'),
  'community:reddit': community('reddit'),
  // TODO(star prompt, #93): Star also completes the star prompt, as the menu row does there.
  'community:github': community('github'),
  'community:sponsor': community('sponsor'),
} as const

type HelpAction = keyof typeof HELP_ACTIONS

/** Runs the Help action `action`; false when it is not one. */
export function runHelpAction(action: string): boolean {
  if (!Object.hasOwn(HELP_ACTIONS, action)) return false
  HELP_ACTIONS[action as HelpAction]()
  return true
}
