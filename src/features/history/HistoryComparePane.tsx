import { useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { cn } from '@/lib/cn'
import type { DocumentObjectChange } from '@/services/desktop'
import type { HistoryComparison } from './historyModel'
import { textDiffRows, type DiffLine, type DiffRow, type WordPart } from './textDiff'

/** How many text changes, and how many field edits, the pane shows before "N more". */
const LISTED_TEXTS = 40
const LISTED_EDITS = 200
/** How many characters of a field's value an edit row shows. */
const VALUE_SHOWN = 80

type Counts = { created: number; changed: number; deleted: number; moved: number }

/** Each `$type`'s counts of created, changed, deleted and moved objects, by type name. */
function countsByType(diff: HistoryComparison): Array<[string, Counts]> {
  const byType = new Map<string, Counts>()
  const count = (type: string, key: keyof Counts) => {
    const counts = byType.get(type) ?? { created: 0, changed: 0, deleted: 0, moved: 0 }
    counts[key] += 1
    byType.set(type, counts)
  }
  diff.created.forEach((object) => count(object.type, 'created'))
  diff.changed.forEach((object) => count(object.type, 'changed'))
  diff.deleted.forEach((object) => count(object.type, 'deleted'))
  diff.moved.forEach((object) => count(object.type, 'moved'))
  return [...byType.entries()].sort(([a], [b]) => a.localeCompare(b))
}

/** A field's value as an edit row shows it: a string as is, anything else as JSON, cut to `VALUE_SHOWN`. */
export function shownValue(value: unknown): string {
  const text = value === undefined ? '' : typeof value === 'string' ? JSON.stringify(value) : (JSON.stringify(value) ?? String(value))
  return text.length > VALUE_SHOWN ? `${text.slice(0, VALUE_SHOWN)}…` : text
}

/** The field edits of changed objects that are not a text the pane shows as lines. */
function fieldEdits(diff: HistoryComparison) {
  const texts = new Set(diff.texts.map((text) => `${text.id}\u0000${text.field}`))
  return diff.changed.flatMap((object: DocumentObjectChange) =>
    (object.edits ?? [])
      .filter((edit) => !texts.has(`${object.id}\u0000${edit.field}`))
      .map((edit) => ({ id: object.id, type: object.type, field: edit.named ?? edit.field, before: edit.before, after: edit.after })),
  )
}

function Parts({ parts, kind }: { parts: WordPart[]; kind: 'added' | 'removed' }) {
  return (
    <>
      {parts.map((part, index) =>
        part.changed ? (
          <mark key={index} data-word={kind} className={cn('rounded-[3px] text-inherit', kind === 'added' ? 'bg-success/25' : 'bg-destructive/20')}>
            {part.text}
          </mark>
        ) : (
          <span key={index}>{part.text}</span>
        ),
      )}
    </>
  )
}

function LineRow({ line }: { line: DiffLine }) {
  const sign = line.kind === 'added' ? '+' : line.kind === 'removed' ? '−' : ' '
  return (
    <div
      data-line={line.kind}
      className={cn(
        'flex min-w-0 gap-2 px-2 font-mono text-[12px] leading-5',
        line.kind === 'added' && 'bg-success-background text-success-foreground',
        line.kind === 'removed' && 'bg-destructive-background text-destructive',
        line.kind === 'same' && 'text-secondary-foreground',
      )}
    >
      <span className="w-8 shrink-0 select-none text-right text-muted-foreground">{line.kind === 'added' ? line.after : line.before}</span>
      <span className="w-3 shrink-0 select-none" aria-hidden="true">{sign}</span>
      <span className="min-w-0 flex-1 whitespace-pre-wrap break-words">
        {line.parts && line.kind !== 'same' ? <Parts parts={line.parts} kind={line.kind} /> : line.text || ' '}
      </span>
    </div>
  )
}

function TextChange({ label, before, after }: { label: string; before: string; after: string }) {
  const { t } = useTranslation('history')
  const rows = useMemo<DiffRow[]>(() => textDiffRows(before, after), [before, after])
  return (
    <section className="overflow-hidden rounded-lg border border-border bg-background" data-testid="history-text-change">
      <h4 className="border-b border-border bg-surface-soft px-3 py-1.5 text-[12px] font-medium text-muted-foreground">{label}</h4>
      <div className="py-1">
        {rows.map((row, index) =>
          row.kind === 'skipped' ? (
            <div key={index} className="px-2 py-0.5 text-[12px] text-muted-foreground" data-line="skipped">
              {t('compare.skipped', { count: row.count })}
            </div>
          ) : (
            <LineRow key={index} line={row} />
          ),
        )}
      </div>
    </section>
  )
}

/** What changed between two versions: a summary by object type, each changed text as lines, and the other field edits. */
export function HistoryComparePane({ diff }: { diff: HistoryComparison }) {
  const { t } = useTranslation('history')
  const types = useMemo(() => countsByType(diff), [diff])
  const edits = useMemo(() => fieldEdits(diff), [diff])
  const typeOf = useMemo(() => {
    const types = new Map<string, string>()
    for (const object of [...diff.deleted, ...diff.changed, ...diff.created]) types.set(object.id, object.type)
    return types
  }, [diff])
  const empty = !diff.created.length && !diff.changed.length && !diff.deleted.length && !diff.moved.length

  if (empty) return <p className="p-5 text-[13px] text-muted-foreground" data-testid="history-compare-empty">{t('compare.none')}</p>

  const typeCounts = (counts: Counts) =>
    [
      counts.created ? t('compare.added', { count: counts.created }) : null,
      counts.changed ? t('compare.changed', { count: counts.changed }) : null,
      counts.deleted ? t('compare.removed', { count: counts.deleted }) : null,
      counts.moved ? t('compare.moved', { count: counts.moved }) : null,
    ]
      .filter(Boolean)
      .join(', ')

  return (
    <div className="h-full space-y-4 overflow-y-auto p-5" data-testid="history-compare">
      <section className="space-y-1">
        <p className="text-[14px] font-medium text-foreground" data-testid="history-compare-summary">
          {t('compare.summary', { added: diff.created.length, changed: diff.changed.length, removed: diff.deleted.length })}
          {diff.moved.length ? ` · ${t('compare.moved', { count: diff.moved.length })}` : ''}
        </p>
        <ul className="space-y-0.5 text-[13px] text-muted-foreground" data-testid="history-compare-types">
          {types.map(([type, counts]) => (
            <li key={type}>
              <span className="font-medium text-secondary-foreground">{type || t('compare.untyped')}</span>
              {` · ${typeCounts(counts)}`}
            </li>
          ))}
        </ul>
      </section>
      {diff.texts.length ? (
        <section className="space-y-2">
          <h3 className="text-[12px] font-semibold text-muted-foreground">{t('compare.texts')}</h3>
          {diff.texts.slice(0, LISTED_TEXTS).map((text) => (
            <TextChange key={`${text.id}-${text.field}`} label={`${typeOf.get(text.id) || t('compare.untyped')} · ${text.field}`} before={text.before} after={text.after} />
          ))}
          {diff.texts.length > LISTED_TEXTS ? <p className="text-[12px] text-muted-foreground">{t('compare.more', { count: diff.texts.length - LISTED_TEXTS })}</p> : null}
        </section>
      ) : null}
      {edits.length ? (
        <section className="space-y-2">
          <h3 className="text-[12px] font-semibold text-muted-foreground">{t('compare.fields')}</h3>
          <ul className="divide-y divide-border overflow-hidden rounded-lg border border-border bg-background" data-testid="history-field-edits">
            {edits.slice(0, LISTED_EDITS).map((edit) => (
              <li key={`${edit.id}-${edit.field}`} className="flex min-w-0 flex-wrap items-baseline gap-x-1.5 px-3 py-1.5 text-[13px]" data-testid="history-field-edit">
                <span className="font-medium text-foreground">{edit.type || t('compare.untyped')}</span>
                <span className="text-muted-foreground">·</span>
                <span className="text-secondary-foreground">{edit.field}:</span>
                <code className="break-all font-mono text-[12px] text-destructive">{shownValue(edit.before)}</code>
                <span className="text-muted-foreground" aria-hidden="true">→</span>
                <code className="break-all font-mono text-[12px] text-success-foreground">{shownValue(edit.after)}</code>
              </li>
            ))}
          </ul>
          {edits.length > LISTED_EDITS ? <p className="text-[12px] text-muted-foreground">{t('compare.more', { count: edits.length - LISTED_EDITS })}</p> : null}
        </section>
      ) : null}
    </div>
  )
}
