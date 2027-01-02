import { CopyIcon as Copy, FileTextIcon as FileText, RotateCcwIcon as RotateCcw, SquareIcon as Square } from '@kition/tessera/icons/react'
import { FitAddon } from '@xterm/addon-fit'
import { WebglAddon } from '@xterm/addon-webgl'
import { Terminal } from '@xterm/xterm'
import '@xterm/xterm/css/xterm.css'
import { lazy, Suspense, useEffect, useRef, useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@kition/tessera/ui'
import type { AgentId } from '@/api/agent'
import {
  resizeAgentTerminal,
  restartAgentTerminal,
  sendAgentTerminalInput,
  setAgentTerminalDocument,
  streamAgentTerminal,
  terminalBytes,
} from '@/api/agentTerminal'
import { agentTerminalStatus, TERMINAL_QUIET_MS, type AgentTerminalStatus } from '../lib/agentTerminalStatus'
import { agentTerminalTheme, watchAgentTerminalTheme } from '../lib/agentTerminalTheme'
import type { AgentDocumentChanges } from '../lib/agentTurnChanges'
import { AgentLogo } from './AgentLogo'
import { resolveLocale } from '@/i18n/types'

/**
 * Draws the terminal on the graphics card, which draws the box and block characters of an agent's
 * frames and pictures to the edges of their cells: a font leaves gaps between them. Without it, or
 * once its context is lost, xterm draws with the font.
 */
function drawWithWebgl(term: Terminal) {
  try {
    const webgl = new WebglAddon()
    webgl.onContextLoss(() => webgl.dispose())
    term.loadAddon(webgl)
  } catch {
    // No WebGL here: xterm's own renderer stays.
  }
}

/** The changes card, loaded only when a session that changed documents ends. */
const AgentTurnChanges = lazy(() => import('./AgentTurnChanges').then((module) => ({ default: module.AgentTurnChanges })))

type AgentTerminalPanelProps = {
  sessionId: number
  agentId: AgentId
  agentName: string
  /** Who answers the session, to switch to another agent. */
  agentPicker?: ReactNode
  /** The open document, pasted on request. */
  currentDocumentPath?: string
  onError?: (message: string) => void
  /** The person typed into the terminal: the conversation is in use. */
  onUsed?: () => void
  /**
   * What the session changed, document by document, from the kit receipts of its MCP calls as the session's log
   * holds them; shown as the changes card once the session ends.
   */
  changes?: AgentDocumentChanges[]
  /** Opens a changed document (Locate, Compare, Undo). */
  onOpenDocument?: (path: string) => void
  /** The agent exited: the session's log is read again for what it changed. */
  onEnded?: () => void
}

/**
 * An agent's own command line (Claude Code, Codex) in the sidebar, framed as
 * the chat is: the agent's name over a card, here the terminal with its tools
 * under it. The person types in it directly; Kition only shows the output,
 * passes the keys through, and offers to paste the open document's path.
 * Approvals stay in the terminal: Kition never answers them. Its colors follow
 * a switch between light and dark, and once the session ends the changes card
 * shows what it changed.
 */
export function AgentTerminalPanel({
  sessionId,
  agentId,
  agentName,
  agentPicker,
  currentDocumentPath = '',
  onError,
  onUsed,
  changes = [],
  onOpenDocument,
  onEnded,
}: AgentTerminalPanelProps) {
  const { t, i18n } = useTranslation('agent')
  const hostRef = useRef<HTMLDivElement | null>(null)
  const termRef = useRef<Terminal | null>(null)
  const fitRef = useRef<FitAddon | null>(null)
  const lastSeqRef = useRef(0)
  const lastOutputRef = useRef<number | null>(null)
  const [exited, setExited] = useState(false)
  const [conversationMissing, setConversationMissing] = useState(false)
  const [generation, setGeneration] = useState(0)
  const [now, setNow] = useState(() => Date.now())
  const status: AgentTerminalStatus = agentTerminalStatus({ lastOutputAt: lastOutputRef.current, exited, now })
  const onUsedRef = useRef(onUsed)
  onUsedRef.current = onUsed
  const onEndedRef = useRef(onEnded)
  onEndedRef.current = onEnded

  useEffect(() => {
    if (exited) onEndedRef.current?.()
  }, [exited])

  // The terminal itself: one per session.
  useEffect(() => {
    const host = hostRef.current
    if (!host) return undefined
    const theme = agentTerminalTheme()
    const term = new Terminal({
      fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace',
      fontSize: 12,
      cursorBlink: true,
      scrollback: 5000,
      theme,
    })
    // Light or dark, switched while the terminal runs: it redraws in the new colors.
    const stopTheme = watchAgentTerminalTheme(theme, (next) => { term.options.theme = next })
    const fit = new FitAddon()
    term.loadAddon(fit)
    term.open(host)
    drawWithWebgl(term)
    fit.fit()
    termRef.current = term
    fitRef.current = fit
    // Keys go out in order, one request at a time.
    let sending = Promise.resolve()
    const typed = term.onData((data) => {
      // xterm's own replies (focus, device queries) start with ESC; typing does not.
      if (!data.startsWith('\u001b')) onUsedRef.current?.()
      sending = sending
        .then(() => sendAgentTerminalInput(sessionId, data).then(() => undefined))
        .catch(() => undefined)
    })
    let resizeTimer = 0
    const observer = new ResizeObserver(() => {
      window.requestAnimationFrame(() => {
        const before = `${term.cols}x${term.rows}`
        fit.fit()
        if (`${term.cols}x${term.rows}` === before) return
        window.clearTimeout(resizeTimer)
        resizeTimer = window.setTimeout(() => {
          void resizeAgentTerminal(sessionId, { cols: term.cols, rows: term.rows }).catch(() => undefined)
        }, 120)
      })
    })
    observer.observe(host)
    return () => {
      stopTheme()
      observer.disconnect()
      window.clearTimeout(resizeTimer)
      typed.dispose()
      term.dispose()
      termRef.current = null
      fitRef.current = null
    }
  }, [sessionId])

  // The agent cannot see the window: keep the runtime told which document is open beside it.
  useEffect(() => {
    void setAgentTerminalDocument(sessionId, currentDocumentPath || '').catch(() => undefined)
  }, [currentDocumentPath, sessionId])

  // The output stream; it reconnects from the last seen output until the program exits.
  useEffect(() => {
    const term = termRef.current
    if (!term) return undefined
    const controller = new AbortController()
    let ended = false
    const follow = async () => {
      while (!controller.signal.aborted && !ended) {
        try {
          await streamAgentTerminal({
            sessionId,
            after: lastSeqRef.current,
            size: { cols: term.cols, rows: term.rows },
            signal: controller.signal,
            onLine: (line) => {
              if ('conversation' in line) {
                setConversationMissing(true)
                return
              }
              if ('exited' in line) {
                ended = true
                setExited(true)
                return
              }
              lastSeqRef.current = line.seq
              lastOutputRef.current = Date.now()
              term.write(terminalBytes(line.data))
            },
          })
        } catch (error: any) {
          if (controller.signal.aborted) return
          if (error?.status && error.status < 500) {
            onError?.(error.message)
            return
          }
        }
        if (!ended) await new Promise((resolve) => window.setTimeout(resolve, 1000))
      }
    }
    void follow()
    return () => controller.abort()
  }, [generation, onError, sessionId])

  // Re-reads "working" and "waiting" as time passes.
  useEffect(() => {
    if (exited) return undefined
    const timer = window.setInterval(() => setNow(Date.now()), TERMINAL_QUIET_MS / 2)
    return () => window.clearInterval(timer)
  }, [exited])

  const restart = async () => {
    const term = termRef.current
    if (!term) return
    try {
      await restartAgentTerminal(sessionId, { cols: term.cols, rows: term.rows })
    } catch (error: any) {
      onError?.(error?.message || t('terminal.restartFailed'))
      return
    }
    term.reset()
    lastSeqRef.current = 0
    lastOutputRef.current = null
    setConversationMissing(false)
    setExited(false)
    setGeneration((value) => value + 1)
  }

  const copy = () => {
    const selection = termRef.current?.getSelection()
    if (selection) void navigator.clipboard?.writeText(selection)
  }

  // The card waits for the end of the session, as a turn's waits for the end of the turn.
  const shownChanges = exited ? changes : []

  return (
    <div className="agent-terminal" data-testid="agent-terminal" data-agent={agentId}>
      <div className="agent-terminal__bar">
        <AgentLogo id={agentId} />
        <span className="agent-terminal__name">{agentName}</span>
        <span className={`agent-terminal__status is-${status}`} data-testid="agent-terminal-status">
          {t(`terminal.status.${status}`)}
        </span>
        <span className="agent-terminal__spacer" />
        {agentPicker}
      </div>
      {conversationMissing ? (
        <p className="agent-terminal__ended" role="status" data-testid="agent-terminal-conversation-missing">
          {t('terminal.conversationMissing', { agent: agentName })}
        </p>
      ) : null}
      <div className="agent-terminal__frame">
        <div ref={hostRef} className="agent-terminal__screen" />
        <AgentTerminalTools
          currentDocumentPath={exited ? '' : currentDocumentPath}
          exited={exited}
          onPaste={() => termRef.current?.paste(currentDocumentPath)}
          onCopy={copy}
          onRestart={() => void restart()}
          onStop={() => void sendAgentTerminalInput(sessionId, '\u0003').catch(() => undefined)}
        />
      </div>
      {exited ? <p className="agent-terminal__ended">{t('terminal.ended')}</p> : null}
      {shownChanges.length > 0 && onOpenDocument ? (
        <Suspense fallback={null}>
          <AgentTurnChanges
            changes={shownChanges}
            locale={resolveLocale(i18n.resolvedLanguage)}
            onOpen={onOpenDocument}
            label={t('terminal.changes', { agent: agentName })}
          />
        </Suspense>
      ) : null}
    </div>
  )
}

/** The terminal's tools along the bottom of its card: paste the open document's path, copy, and stop or restart. */
function AgentTerminalTools({ currentDocumentPath, exited, onPaste, onCopy, onRestart, onStop }: {
  /** The open document; none while the terminal has ended. */
  currentDocumentPath: string
  exited: boolean
  onPaste: () => void
  onCopy: () => void
  onRestart: () => void
  onStop: () => void
}) {
  const { t } = useTranslation('agent')
  return (
    <div className="agent-terminal__tools">
      <Button
        size="xs"
        variant="ghost"
        disabled={!currentDocumentPath}
        title={currentDocumentPath ? t('terminal.pasteDocumentTitle', { path: currentDocumentPath }) : undefined}
        onClick={onPaste}
      >
        <FileText className="size-3.5" aria-hidden="true" />
        {t('terminal.pasteDocument')}
      </Button>
      <Button size="xs" variant="ghost" onClick={onCopy}>
        <Copy className="size-3.5" aria-hidden="true" />
        {t('terminal.copy')}
      </Button>
      {exited ? (
        <Button size="xs" variant="ghost" onClick={onRestart} data-testid="agent-terminal-restart">
          <RotateCcw className="size-3.5" aria-hidden="true" />
          {t('terminal.restart')}
        </Button>
      ) : (
        <Button size="xs" variant="ghost" title={t('terminal.stopTitle')} onClick={onStop}>
          <Square className="size-3.5" aria-hidden="true" />
          {t('terminal.stop')}
        </Button>
      )}
    </div>
  )
}
