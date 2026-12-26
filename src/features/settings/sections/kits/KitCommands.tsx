import { useEffect, useState } from 'react'
import { ChevronRightIcon as ChevronRight } from '@kition/tessera/icons/react'
import { Button, Disclosure } from '@kition/tessera/ui'
import { kitProgramCommands } from '@/api/kits'
import type { KitCommand } from '@/features/kits/public'
import { SettingsGroup } from '@/features/settings/ui/SettingsPage'
import { useTranslation } from '@/i18n'
import type { KitCatalogEntry } from '@/lib/kitCatalog'
import { cn } from '@/lib/cn'
import { useDelayedFlag } from '@/lib/useDelayedFlag'
import { commandFamilies, commandParameters, matchingCommands, offeredCommands } from './kitCommandText'
import { KitSearchField } from './KitSearchField'

/** The most matches a search shows at once. */
const MOST_MATCHES = 50

type Loaded = { commands: KitCommand[] } | 'loading' | 'failed'

/** The commands of the kit, read from its engine when the page opens. */
async function read(entry: KitCatalogEntry) {
  const { kitCommands } = await import('@/features/kits/public')
  const [commands, kept] = await Promise.all([kitCommands(entry), kitProgramCommands(entry.name)])
  return offeredCommands(commands, kept)
}

/** What other AI apps and scripts can do to the kit's files: its commands by family, or those a search finds. */
export function KitCommands({ entry }: { entry: KitCatalogEntry }) {
  const { t } = useTranslation('settings')
  const [loaded, setLoaded] = useState<Loaded>('loading')
  const [attempt, setAttempt] = useState(0)
  const [query, setQuery] = useState('')
  const [open, setOpen] = useState<string | null>(null)
  const slow = useDelayedFlag(loaded === 'loading', 200)

  useEffect(() => {
    let current = true
    setLoaded('loading')
    read(entry).then(
      (commands) => current && setLoaded({ commands }),
      () => current && setLoaded('failed'),
    )
    return () => {
      current = false
    }
  }, [entry, attempt])

  if (loaded === 'loading') {
    return <SettingsGroup title={t('kits.commands')}><p className="settings-pane-loading" role="status">{slow ? t('kits.loading') : null}</p></SettingsGroup>
  }
  if (loaded === 'failed') {
    return (
      <SettingsGroup title={t('kits.commands')}>
        <div className="flex items-center justify-between gap-3 px-4 py-3 text-sm" role="alert">
          {t('kits.commandsFailed')}
          <Button size="sm" variant="secondary" onClick={() => setAttempt((count) => count + 1)}>{t('kits.retry')}</Button>
        </div>
      </SettingsGroup>
    )
  }

  const { commands } = loaded
  const found = query.trim() ? matchingCommands(commands, query) : null
  return (
    <SettingsGroup title={t('kits.commandCount', { count: commands.length })} description={t('kits.commandsDescription')}>
      <div className="px-4 py-3">
        <KitSearchField query={query} onQueryChange={setQuery} label={t('kits.findCommand')} testId="kit-command-filter" />
      </div>
      {found ? (
        <div className="px-2 py-1" data-testid="kit-command-matches">
          {found.length ? <CommandList commands={found.slice(0, MOST_MATCHES)} /> : <p className="px-2 py-2 text-sm text-muted-foreground">{t('kits.noMatch')}</p>}
          {found.length > MOST_MATCHES ? <p className="px-2 py-2 text-[13px] text-muted-foreground">{t('kits.moreMatches', { count: found.length - MOST_MATCHES })}</p> : null}
        </div>
      ) : commandFamilies(commands).map((family) => (
        <Disclosure
          key={family.name}
          className="settings-kit-family"
          title={<span className="flex items-baseline gap-2"><code className="font-mono text-[13px]">{family.name}</code><span className="text-xs font-normal text-muted-foreground">{family.commands.length}</span></span>}
          open={open === family.name}
          onOpenChange={(next) => setOpen(next ? family.name : null)}
          testId="kit-command-family"
        >
          {open === family.name ? <CommandList commands={family.commands} /> : null}
        </Disclosure>
      ))}
    </SettingsGroup>
  )
}

function CommandList({ commands }: { commands: readonly KitCommand[] }) {
  return <ul>{commands.map((command) => <CommandItem key={command.id} command={command} />)}</ul>
}

function CommandItem({ command }: { command: KitCommand }) {
  const { t } = useTranslation('settings')
  const [open, setOpen] = useState(false)
  const parameters = open ? commandParameters(command) : []
  return (
    <li data-testid="kit-command" data-command={command.id}>
      <button type="button" className="settings-kit-command" aria-expanded={open} onClick={() => setOpen((now) => !now)}>
        <ChevronRight className={cn('mt-0.5 size-3.5 shrink-0 text-muted-foreground transition-transform', open && 'rotate-90')} aria-hidden="true" />
        <span className="min-w-0">
          <span className="flex flex-wrap items-baseline gap-x-2"><code className="font-mono text-[13px] text-foreground">{command.id}</code><span className="text-[13px] text-muted-foreground">{command.title}</span></span>
          {open && command.description ? <span className="mt-1 block whitespace-pre-line text-[13px] leading-5 text-secondary-foreground">{command.description}</span> : null}
        </span>
      </button>
      {open && parameters.length ? (
        <dl className="mb-2 ml-8 mr-2 space-y-1.5 border-l pl-3 text-[13px]" aria-label={t('kits.parameters')}>
          {parameters.map((parameter) => (
            <div key={parameter.name}>
              <dt className="flex flex-wrap items-baseline gap-x-2">
                <code className="font-mono text-foreground">{parameter.name}</code>
                <span className="break-all font-mono text-xs text-muted-foreground">{parameter.type}</span>
                {parameter.required ? <span className="text-xs text-muted-foreground">{t('kits.required')}</span> : null}
              </dt>
              {parameter.description ? <dd className="text-muted-foreground">{parameter.description}</dd> : null}
            </div>
          ))}
        </dl>
      ) : null}
    </li>
  )
}
