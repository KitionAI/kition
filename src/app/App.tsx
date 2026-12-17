import { useEffect, useRef } from 'react'

import { applyDesktopAppearance, loadDesktopSettings, subscribeDesktopSettingsUpdated } from '@/services/desktopSettings'
import {
  dispatchOnQuit,
  dispatchSessionStarted,
  ensureNotificationPolicyLoaded,
} from '@/services/desktopNotifications'
import { setAutoCheckUpdates, setBetaChannel, setShareUsageStats } from '@/services/desktopUpdates'
import { isDesktopRuntime } from '@/services/desktop'
import type { DesktopSettingsState } from '@/types/desktopSettings'
import { setCurrentLocale } from '@/i18n'

import { AppErrorBoundary } from '@/components/AppErrorBoundary'
import { AppShell } from './Shell'
import { TesseraStrings } from './TesseraStrings'

export function App() {
  const persistedThemeRef = useRef<DesktopSettingsState['general']['theme'] | null>(null)

  useEffect(() => {
    let mounted = true

    loadDesktopSettings().then((settings) => {
      if (mounted) {
        persistedThemeRef.current = settings.general.theme
        applyDesktopAppearance(settings.general.theme)
        setCurrentLocale(settings.general.language)
        void setBetaChannel(settings.general.updateBetaChannel === true)
        void setAutoCheckUpdates(settings.general.autoCheckUpdates !== false)
        void setShareUsageStats(settings.general.shareUsageStats !== false)
      }
    })

    const desktopRuntime = isDesktopRuntime()
    const handleBeforeUnload = () => dispatchOnQuit()
    if (desktopRuntime) {
      void ensureNotificationPolicyLoaded()
        .then(() => dispatchSessionStarted())
        .catch(() => undefined)
      window.addEventListener('beforeunload', handleBeforeUnload)
    }

    const unsubscribe = subscribeDesktopSettingsUpdated((settings) => {
      const nextTheme = settings.general.theme

      // Unrelated settings saves should not clobber an unsaved live theme preview.
      if (persistedThemeRef.current !== nextTheme) {
        persistedThemeRef.current = nextTheme
        applyDesktopAppearance(nextTheme)
      } else {
        persistedThemeRef.current = nextTheme
      }

      setCurrentLocale(settings.general.language)
      void setShareUsageStats(settings.general.shareUsageStats !== false)
    })

    return () => {
      mounted = false
      if (desktopRuntime) {
        window.removeEventListener('beforeunload', handleBeforeUnload)
      }
      unsubscribe()
    }
  }, [])

  return (
    <TesseraStrings>
      <AppErrorBoundary scope="app">
        <AppShell />
      </AppErrorBoundary>
    </TesseraStrings>
  )
}
