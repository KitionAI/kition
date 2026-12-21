import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { AgentTurnView } from '../lib/agentSessionView'
import { agentReplyAnnouncementText, agentReplyToAnnounce } from '../lib/agentReplyAnnouncement'

/** What the polite status region says, keyed by its turn: a new turn's text is a new node, even when it reads the same. */
export type AgentReplyAnnouncement = { key: string; text: string }

/**
 * What the chat's polite status region says: "<agent> replied: …" once for each reply its stream sees end while the
 * chat is open (`liveEndedTurn`, from the stream and never from a log read). Streaming text, the turn's timers and its
 * steps are not announced; neither are the replies in the log, however its pages come, nor one that ended live before
 * the chat was opened.
 */
export function useAgentReplyAnnouncement({ sessionId, turns, liveEndedTurn, author }: {
  sessionId: number
  turns: AgentTurnView[]
  liveEndedTurn: number | null
  author: string
}): AgentReplyAnnouncement | null {
  const { t } = useTranslation('agent')
  // The turn told of last, or that had ended live already when the chat was opened.
  const told = useRef({ sessionId, turn: liveEndedTurn })
  const [announcement, setAnnouncement] = useState<AgentReplyAnnouncement | null>(null)

  useEffect(() => {
    if (told.current.sessionId !== sessionId) {
      told.current = { sessionId, turn: liveEndedTurn }
      setAnnouncement(null)
      return
    }
    if (liveEndedTurn === told.current.turn) return
    const turn = agentReplyToAnnounce(turns, liveEndedTurn)
    if (!turn) return
    told.current = { sessionId, turn: turn.turn }
    setAnnouncement({
      key: `${sessionId}:${turn.turn}`,
      text: t('conversation.replied', {
        agent: author,
        reply: agentReplyAnnouncementText(turn.reply || turn.partialReply || ''),
        interpolation: { escapeValue: false },
      }),
    })
  }, [author, liveEndedTurn, sessionId, t, turns])

  return announcement
}
