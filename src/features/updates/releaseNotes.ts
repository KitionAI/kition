const RELEASES_BASE = 'https://github.com/KitionAI/kition/releases/tag'

/** The release notes of Kition `version` on GitHub Releases (the changelog of that version). */
export function releaseNotesURL(version: string): string {
  return `${RELEASES_BASE}/v${version}`
}
