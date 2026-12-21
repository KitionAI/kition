import { useTranslation } from 'react-i18next'
import type { UpdateState } from '@/services/desktopUpdates'
import { formatUpdateBytes, formatUpdateRate } from './formatUpdateBytes'

type DownloadingUpdateState = Extract<UpdateState, { phase: 'downloading' }>

function clampPercent(value: number) {
  if (!Number.isFinite(value)) return 0
  return Math.min(100, Math.max(0, value))
}

type UpdateDownloadProgressProps = {
  state: DownloadingUpdateState
  label: string
}

export function UpdateDownloadProgress({ state, label }: UpdateDownloadProgressProps) {
  const { i18n } = useTranslation()
  const locale = i18n.resolvedLanguage
  const percent = clampPercent(state.percent)
  const roundedPercent = Math.round(percent)

  return (
    <div className="w-[280px] max-w-full space-y-1.5 text-left">
      <div
        className="h-2 overflow-hidden rounded-sm bg-muted"
        role="progressbar"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={roundedPercent}
      >
        <span
          className="block h-full bg-primary transition-[width] duration-200 ease-linear"
          style={{ width: `${percent}%` }}
        />
      </div>
      <div className="flex items-center justify-between gap-3 text-xs tabular-nums text-muted-foreground">
        <span>{formatUpdateBytes(state.transferred, locale)} / {formatUpdateBytes(state.total, locale)}</span>
        <span>{formatUpdateRate(state.bytesPerSecond, locale)}</span>
      </div>
    </div>
  )
}
