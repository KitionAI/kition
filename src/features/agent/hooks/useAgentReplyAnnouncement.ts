import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { AgentTurnView } from '../lib/agentSessionView'
import { agentReplyAnnouncementText, agentTurnToAnnounce } from '../lib/agentReplyAnnouncement'

/**
 * What the chat's polite status region says: "<agent> replied: …" once for each reply that
 * finishes while the chat is open. Streaming text, the turn's timers and its steps are not
 * announced; neither are the turns already in the log when the chat opens.
 */
export function useAgentReplyAnnouncement(turns: AgentTurnView[], author: string) {
  const { t } = useTranslation('agent')
  const seenRunning = useRef(new Set<number>())
  const announced = useRef(new Set<number>())
  const [message, setMessage] = useState('')

  useEffect(() => {
    for (const turn of turns) {
      if (!turn.end) seenRunning.current.add(turn.turn)
    }
    const turn = agentTurnToAnnounce(turns, seenRunning.current, announced.current)
    if (!turn) return
    announced.current.add(turn.turn)
    setMessage(t('conversation.replied', {
      agent: author,
      reply: agentReplyAnnouncementText(turn.reply || turn.partialReply || ''),
      interpolation: { escapeValue: false },
    }))
  }, [author, t, turns])

  return message
}
