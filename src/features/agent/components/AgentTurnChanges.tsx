import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { TFunction } from 'i18next'
import { Button } from '@kition/tessera/ui'
import { CrosshairIcon as Crosshair, FileDiffIcon as FileDiff, LoaderCircleIcon as LoaderCircle, Undo2Icon as Undo2 } from '@kition/tessera/icons/react'
import { discardAgentDraft, revealInKit, reviewAgentDraft, useAgentDraft, whenKitDocumentMounted } from '@/features/kits/public'
import { currentDocumentVersion, documentCheckpoints, requestDocumentHistory, restoreDocumentCheckpoint } from '@/features/history/public'
import { notify } from '@/lib/notify'
import { recordChecklistItem } from '@/services/desktopState'
import { agentChangesScope, agentChangesSummary, agentLocateView, type AgentDocumentChanges } from '../lib/agentTurnChanges'
import { agentTurnCheckpoints, decideAgentTurnUndo, type AgentTurnUndo } from '../lib/agentTurnUndo'
import { agentDocumentIcon, agentFileName } from './agentDocumentIcon'
import type { Locale } from '@/i18n/types'

/** Opens `path` and shows its changes there: the changed object and part when the receipts name them. */
export function locateAgentChanges(changes: Pick<AgentDocumentChanges, 'path'> & Partial<AgentDocumentChanges>, open: (path: string) => void) {
  const view = changes.objects ? agentLocateView(changes as AgentDocumentChanges) : null
  if (view) revealInKit(changes.path, view)
  open(changes.path)
}

/** The document open in its kit editor, for an action that reads its history. */
async function openedForHistory(path: string, open: (path: string) => void) {
  open(path)
  return whenKitDocumentMounted(path)
}

/** The turn's checkpoints of `changes.path` and what Undo does with them. */
async function undoDecision(changes: AgentDocumentChanges) {
  const checkpoints = agentTurnCheckpoints(await documentCheckpoints(changes.path), changes.firstAt, changes.lastAt, changes.writes)
  const version = await currentDocumentVersion(changes.path).catch(() => null)
  return { checkpoints, decision: decideAgentTurnUndo({ mode: changes.mode, checkpoints, version }) }
}

/**
 * Compares a turn's changes of one document: a draft opens its review; a live edit opens the
 * document's history at the versions before and after the turn.
 */
export async function compareAgentChanges(changes: AgentDocumentChanges, onOpen: (path: string) => void, t: TFunction<'agent'>) {
  if (changes.mode === 'draft') {
    onOpen(changes.path)
    await whenKitDocumentMounted(changes.path)
    reviewAgentDraft(changes.path)
    return
  }
  if (!(await openedForHistory(changes.path, onOpen))) {
    notify.error(t('turnChanges.notOpen'))
    return
  }
  const { checkpoints } = await undoDecision(changes)
  if (!checkpoints.after) {
    notify.info(t('turnChanges.noVersions'))
    requestDocumentHistory(changes.path)
    return
  }
  requestDocumentHistory(changes.path, { before: checkpoints.before?.id ?? null, after: checkpoints.after.id })
}

type Busy = 'compare' | 'undo' | null
/** What the card says after Undo was asked: done, or why only Compare is offered. */
type Outcome = 'undone' | 'discarded' | Extract<AgentTurnUndo, { reason: string }>['reason'] | null

function DocumentChanges({ changes, locale, onOpen }: {
  changes: AgentDocumentChanges
  locale: Locale
  onOpen: (path: string) => void
}) {
  const { t } = useTranslation('agent')
  const [busy, setBusy] = useState<Busy>(null)
  const [outcome, setOutcome] = useState<Outcome>(null)
  const hasDraft = useAgentDraft(changes.path)
  const Icon = agentDocumentIcon(changes.path)
  const name = agentFileName(changes.path)
  const scope = agentChangesScope(changes, locale)
  const summary = agentChangesSummary(changes, locale)
  const draft = changes.mode === 'draft'

  const run = async (kind: Exclude<Busy, null>, work: () => Promise<void>) => {
    if (busy) return
    setBusy(kind)
    try {
      await work()
    } catch (error) {
      notify.error(t(kind === 'compare' ? 'turnChanges.compareFailed' : 'turnChanges.undoFailed'), {
        description: error instanceof Error ? error.message : String(error),
      })
    } finally {
      setBusy(null)
    }
  }

  const compare = () => run('compare', () => compareAgentChanges(changes, onOpen, t))

  const undo = () => run('undo', async () => {
    if (draft) {
      if ((await discardAgentDraft(changes.path)) === 'stale') {
        notify.info(t('turnChanges.draftChanged'))
        return
      }
      setOutcome('discarded')
      notify.info(t('turnChanges.discarded'))
      return
    }
    if (!(await openedForHistory(changes.path, onOpen))) {
      setOutcome('not-open')
      return
    }
    const { decision } = await undoDecision(changes)
    if (decision.action === 'restore') {
      await restoreDocumentCheckpoint(changes.path, decision.checkpoint, t('turnChanges.undoLabel'))
      // The person undid the agent's change (Getting Started, kept on this computer only).
      void recordChecklistItem('agentChange')
      setOutcome('undone')
      notify.success(t('turnChanges.undone'), { description: t('turnChanges.undoneHint') })
      return
    }
    if (decision.action === 'compare-only' || decision.action === 'unavailable') setOutcome(decision.reason)
  })

  // Undo is offered until it ran or was found not to be safe; a draft only while it is there.
  const canUndo = outcome === null && (!draft || hasDraft)

  return (
    <li className="agent-turn-change" data-testid="agent-turn-change" data-mode={changes.mode}>
      <div className="agent-turn-change-head">
        <Icon className="agent-turn-change-icon size-4" aria-hidden="true" />
        <span className="agent-turn-change-name" title={changes.path}>{name}</span>
        {scope ? <span className="agent-turn-change-scope">{scope}</span> : null}
      </div>
      <p className="agent-turn-change-summary">{summary}</p>
      {draft && hasDraft && !outcome ? <p className="agent-turn-change-note">{t('turnChanges.draftNote')}</p> : null}
      {outcome ? <p className="agent-turn-change-note" role="status" data-testid="agent-turn-change-note">{t(`turnChanges.notes.${outcome}`)}</p> : null}
      <div className="agent-turn-change-actions">
        <Button
          size="2xs"
          variant="ghost"
          onClick={() => locateAgentChanges(changes, onOpen)}
          aria-label={t('turnChanges.locateLabel', { name })}
          data-testid="agent-turn-change-locate"
        >
          <Crosshair className="size-3.5" aria-hidden="true" />
          {t('turnChanges.locate')}
        </Button>
        <Button
          size="2xs"
          variant="ghost"
          onClick={() => void compare()}
          disabled={busy !== null || (draft && !hasDraft)}
          aria-label={t(draft ? 'turnChanges.reviewLabel' : 'turnChanges.compareLabel', { name })}
          data-testid="agent-turn-change-compare"
        >
          {busy === 'compare' ? <LoaderCircle className="size-3.5 animate-spin" aria-hidden="true" /> : <FileDiff className="size-3.5" aria-hidden="true" />}
          {t(draft ? 'turnChanges.review' : 'turnChanges.compare')}
        </Button>
        {canUndo ? (
          <Button
            size="2xs"
            variant="ghost"
            onClick={() => void undo()}
            disabled={busy !== null}
            aria-label={t(draft ? 'turnChanges.discardLabel' : 'turnChanges.undoTurnLabel', { name })}
            data-testid="agent-turn-change-undo"
          >
            {busy === 'undo' ? <LoaderCircle className="size-3.5 animate-spin" aria-hidden="true" /> : <Undo2 className="size-3.5" aria-hidden="true" />}
            {t(draft ? 'turnChanges.discard' : 'turnChanges.undoTurn')}
          </Button>
        ) : null}
      </div>
    </li>
  )
}

/**
 * The changes card under a turn (or at the end of an agent's terminal session): each document it changed, with
 * Locate, Compare and Undo this turn.
 */
export function AgentTurnChanges({ changes, locale, onOpen, label }: {
  changes: AgentDocumentChanges[]
  locale: Locale
  onOpen: (path: string) => void
  /** The card's name for assistive technology; "Changes in this turn" by default. */
  label?: string
}) {
  const { t } = useTranslation('agent')
  if (!changes.length) return null
  return (
    <section className="agent-turn-changes" aria-label={label ?? t('turnChanges.title')} data-testid="agent-turn-changes">
      <ul className="agent-turn-changes-list">
        {changes.map((each) => <DocumentChanges key={each.path} changes={each} locale={locale} onOpen={onOpen} />)}
      </ul>
    </section>
  )
}
