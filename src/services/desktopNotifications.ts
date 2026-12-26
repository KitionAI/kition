import i18next from 'i18next'
import { showDesktopNotification } from '@/services/desktop'
import type { DesktopNotificationSettings } from '@/types/desktopSettings'
import {
  createDefaultDesktopNotificationSettings,
  loadDesktopSettings,
  readStoredNotificationSettings,
  subscribeDesktopSettingsUpdated,
} from '@/services/desktopSettings'

let cachedSettings: DesktopNotificationSettings = createDefaultDesktopNotificationSettings()
let loaded = false
let loadPromise: Promise<DesktopNotificationSettings> | null = null

/**
 * Reads Settings › Notifications once and follows every later save, so a change applies to the
 * next agent event without a restart.
 */
export async function ensureNotificationPolicyLoaded(): Promise<DesktopNotificationSettings> {
  if (loaded) return cachedSettings
  if (!loadPromise) {
    loadPromise = (async () => {
      subscribeDesktopSettingsUpdated((settings) => {
        cachedSettings = settings.notifications
      })
      try {
        cachedSettings = (await loadDesktopSettings()).notifications
      } catch {
        cachedSettings = createDefaultDesktopNotificationSettings()
      } finally {
        loaded = true
        loadPromise = null
      }
      return cachedSettings
    })()
  }
  return loadPromise
}

/**
 * Reads Settings › Notifications again, as stored now (another window may have saved them), and
 * keeps them: for a decision that must not rest on what this window read before.
 */
export async function refreshNotificationPolicy(): Promise<DesktopNotificationSettings> {
  await ensureNotificationPolicyLoaded()
  try {
    cachedSettings = await readStoredNotificationSettings()
  } catch {
    // Kept as read before.
  }
  return cachedSettings
}

/** The agent events Kition tells the person about: it finished (or failed), or it needs approval. */
const agentEventTitles: Record<string, string> = {
  'task.completed': 'notifications.agentFinished',
  'task.failed': 'notifications.agentFailed',
  'user.input_needed': 'notifications.agentNeedsApproval',
}

// notifyFromAgentEvent tells the person about a live agent event as Settings › Notifications says:
// a system notification, a sound, both or neither. Returns true if it did either (useful for
// tests / debug). Never throws: a failed notification must not reach the agent stream.
export async function notifyFromAgentEvent(event: {
  event_type?: string
  label?: string
  message?: string
}): Promise<boolean> {
  if (!event) return false
  const title = agentEventTitles[event.event_type || '']
  if (!title) return false
  const settings = cachedSettings
  if (settings.sound) playNotificationSound()
  if (!settings.systemNotifications) return settings.sound
  const body = event.label || event.message || ''
  try {
    await showDesktopNotification(i18next.t(title, { ns: 'settings' }), body)
    return true
  } catch {
    return settings.sound
  }
}

/** A short two-note chime, made here so no sound file ships. */
function playNotificationSound() {
  try {
    const AudioContextClass = window.AudioContext ?? (window as Window & { webkitAudioContext?: typeof AudioContext }).webkitAudioContext
    if (!AudioContextClass) return
    const context = new AudioContextClass()
    const start = context.currentTime
    for (const [index, frequency] of [880, 1320].entries()) {
      const oscillator = context.createOscillator()
      const gain = context.createGain()
      const at = start + index * 0.12
      oscillator.type = 'sine'
      oscillator.frequency.value = frequency
      gain.gain.setValueAtTime(0.0001, at)
      gain.gain.exponentialRampToValueAtTime(0.12, at + 0.02)
      gain.gain.exponentialRampToValueAtTime(0.0001, at + 0.3)
      oscillator.connect(gain).connect(context.destination)
      oscillator.start(at)
      oscillator.stop(at + 0.32)
    }
    window.setTimeout(() => void context.close().catch(() => undefined), 800)
  } catch {
    // A sound is a courtesy; no audio device is not an error.
  }
}
