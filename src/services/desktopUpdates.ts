import { leaveDesktop, stayInDesktop } from '@/services/desktopLeave'

type UpdatePhase =
  | 'idle' | 'unsupported' | 'checking' | 'up-to-date'
  | 'available' | 'downloading' | 'downloaded' | 'error'

type UpdateErrorKind = 'network' | 'verification' | 'disk' | 'rate-limit' | 'other'

export type UpdateState =
  | { phase: 'idle' }
  | { phase: 'unsupported'; reason: string }
  | { phase: 'checking' }
  | { phase: 'up-to-date'; currentVersion?: string }
  | { phase: 'available'; version?: string; releaseNotes?: string; releaseDate?: string }
  | { phase: 'downloading'; percent: number; transferred: number; total: number; bytesPerSecond: number }
  | { phase: 'downloaded'; version?: string }
  | { phase: 'error'; message: string; errorKind: UpdateErrorKind; phaseAtError: UpdatePhase }

type Bridge = {
  UpdatesGetState?: () => Promise<UpdateState>
  UpdatesCheck?: () => Promise<UpdateState>
  UpdatesDownload?: () => Promise<void>
  UpdatesInstall?: () => Promise<'installed' | 'stayed' | void>
  UpdatesSetBetaChannel?: (enabled: boolean) => Promise<void>
  UpdatesSetAutoCheck?: (enabled: boolean) => Promise<void>
  InstanceSetSharing?: (enabled: boolean) => Promise<void>
  EventsOn?: (name: string, cb: (s: UpdateState) => void) => () => void
  updatesEvent?: string
}

function bridge(): Bridge | null {
  return (globalThis as any).kitionDesktop ?? null
}

const UNSUPPORTED: UpdateState = { phase: 'unsupported', reason: 'web preview' }

export async function getUpdateState(): Promise<UpdateState> {
  return (await bridge()?.UpdatesGetState?.()) ?? UNSUPPORTED
}

export async function checkForUpdates(): Promise<UpdateState> {
  return (await bridge()?.UpdatesCheck?.()) ?? UNSUPPORTED
}

export async function downloadUpdate(): Promise<void> {
  await bridge()?.UpdatesDownload?.()
}

/**
 * Installs the downloaded update; a successful install restarts Kition. Restarting drops the
 * unsaved edits of open editors as quitting does, so it asks first through the same guard
 * (`leaveDesktop('quit')`) and installs nothing when the person stays; the shell then asks Kition's
 * other windows the same. Answers `installed`, or `stayed` when the person kept their edits in one of
 * them: nothing was installed and the updater keeps the download for the next try (its phase stays
 * `downloaded`).
 */
export async function installUpdate(): Promise<'installed' | 'stayed'> {
  let answer: 'installed' | 'stayed' | void
  const leaves = await leaveDesktop('quit', async () => {
    answer = await bridge()?.UpdatesInstall?.()
  })
  if (!leaves) return 'stayed'
  if (answer !== 'stayed') return 'installed'
  stayInDesktop()
  return 'stayed'
}

/** Chooses the channel of the next check; what the other one offered, downloaded or not, is let go. */
export async function setBetaChannel(enabled: boolean): Promise<void> {
  await bridge()?.UpdatesSetBetaChannel?.(enabled)
}

export async function setAutoCheckUpdates(enabled: boolean): Promise<void> {
  await bridge()?.UpdatesSetAutoCheck?.(enabled)
}

/** Whether update checks and sign-in may carry the anonymous install id. */
export async function setShareUsageStats(enabled: boolean): Promise<void> {
  await bridge()?.InstanceSetSharing?.(enabled)
}

export function subscribeToUpdates(cb: (state: UpdateState) => void): () => void {
  const b = bridge()
  if (!b?.EventsOn || !b?.updatesEvent) {
    return () => {}
  }
  return b.EventsOn(b.updatesEvent, cb)
}
