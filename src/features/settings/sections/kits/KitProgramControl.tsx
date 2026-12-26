import { LoaderCircleIcon as LoaderCircle, TrashIcon as Trash } from '@kition/tessera/icons/react'
import { Button, IconButton, useConfirm } from '@kition/tessera/ui'
import type { KitsProgram } from '@/api/kits'
import { formatUpdateBytes } from '@/features/updates/public'
import { useTranslation } from '@/i18n'
import { canInstall, type KitProgramsStore } from './useKitPrograms'

/** A kit's program: how it stands, and the one thing to do about it (download, update, remove). */
export function KitProgramControl({ program, title, store }: { program: KitsProgram; title: string; store: KitProgramsStore }) {
  const { t } = useTranslation('settings')
  const confirm = useConfirm()
  const { state } = program

  if (state === 'waiting') {
    return (
      <span className="flex items-center gap-2 text-[13px] text-muted-foreground" role="status">
        <LoaderCircle className="size-4 animate-spin" aria-hidden="true" />
        {t('kits.waiting')}
      </span>
    )
  }
  if (state === 'downloading') {
    const total = program.total || 1
    const percent = Math.min(100, Math.round((program.done ?? 0) / total * 100))
    return (
      <div className="w-40 space-y-1">
        <div
          className="h-1.5 overflow-hidden rounded-full bg-muted"
          role="progressbar"
          aria-label={t('kits.downloadingLabel', { kit: title })}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={percent}
        >
          <span className="block h-full bg-primary transition-[width] duration-200 ease-linear" style={{ width: `${percent}%` }} />
        </div>
        <p className="text-right text-xs tabular-nums text-muted-foreground">
          {formatUpdateBytes(program.done ?? 0)} / {formatUpdateBytes(program.total ?? 0)}
        </p>
      </div>
    )
  }

  const remove = async () => {
    const confirmed = await confirm({
      title: t('kits.removeTitle', { kit: title }),
      message: t('kits.removeMessage', { kit: title }),
      confirmLabel: t('kits.remove'),
      variant: 'danger',
      testId: 'kit-remove-confirm',
    })
    if (confirmed) await store.remove(program.kit)
  }

  return (
    <div className="flex items-center gap-2">
      <span className="text-[13px] tabular-nums text-muted-foreground" data-testid="kit-program-state">{standing(program, t)}</span>
      {canInstall(program) ? (
        <Button
          size="sm"
          variant="secondary"
          onClick={() => void store.install([program.kit])}
          aria-label={t(`kits.${action(program)}Label`, { kit: title })}
          data-testid="kit-install"
        >
          {t(`kits.${action(program)}`)}
        </Button>
      ) : null}
      {program.size > 0 ? (
        <IconButton icon={Trash} size="sm" label={t('kits.removeLabel', { kit: title })} onClick={() => void remove()} data-testid="kit-remove" />
      ) : null}
    </div>
  )
}

function action(program: KitsProgram) {
  if (program.state === 'failed') return 'retry'
  return program.state === 'outdated' ? 'update' : 'download'
}

function standing(program: KitsProgram, t: (key: string, options?: Record<string, unknown>) => string) {
  if (program.state === 'ready') {
    if (program.pinned) return t('kits.pinned', { version: program.inUse ?? '' })
    return t('kits.ready', { size: formatUpdateBytes(program.size) })
  }
  if (program.state === 'failed') return t('kits.failed')
  if (program.downloadSize === null) return t('kits.unavailable')
  if (program.state === 'outdated') return t('kits.outdated', { size: formatUpdateBytes(program.downloadSize) })
  return formatUpdateBytes(program.downloadSize)
}

/** Why the last download did not work, or the last change was refused. */
export function KitProgramProblem({ program, store }: { program: KitsProgram; store: KitProgramsStore }) {
  const { t } = useTranslation('settings')
  const refused = store.refused[program.kit]
  if (!refused && program.state !== 'failed') return null
  return (
    <div className="settings-row-error" role="alert">
      <p>{refused ?? t('kits.failedHint')}</p>
      {!refused && program.why ? <p className="mt-0.5 break-words text-xs text-muted-foreground">{program.why}</p> : null}
    </div>
  )
}
