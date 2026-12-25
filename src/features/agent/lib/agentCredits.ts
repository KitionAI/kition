/** The Kition credits behind Kition Cloud models, as the agent panel shows them. */
import type { PortalAccountSession } from '@/api/desktop'

/** The balance left and the allowance it is part of; `total` is `null` when the account does not say. */
export type AgentCredits = {
  balance: number
  total: number | null
  /** Set when the account rents compute: when its next monthly credits come (Unix ms), or `null` when none will. */
  rental?: { nextCreditsAt: number | null }
}

/** Below this share of the allowance, the panel shows its one low-balance hint. */
const LOW_SHARE = 0.1

function finite(value: unknown): number | null {
  return typeof value === 'number' && Number.isFinite(value) ? value : null
}

/** The account's credits, or `null` when it reports no balance. */
export function agentCreditsOf(session: PortalAccountSession | null | undefined): AgentCredits | null {
  const balance = finite(session?.credit_balance)
  if (balance === null) return null
  const total = finite(session?.credit_total)
  const credits: AgentCredits = { balance: Math.max(0, balance), total: total !== null && total > 0 ? total : null }
  if (session?.plan_type === 'subscription') credits.rental = { nextCreditsAt: finite(session.credit_reset_at) }
  return credits
}

/**
 * How to go on once the credits are used up. An account without a rental is offered one; a rental says when its
 * next credits come, unless that is past (the account is about to be read again) or never.
 */
export function agentCreditsWayOn(credits: AgentCredits | null | undefined, now: number): { key: 'rent' | 'renews' | 'pack'; at?: number } {
  if (!credits?.rental) return { key: 'rent' }
  const at = credits.rental.nextCreditsAt
  return at !== null && at > now ? { key: 'renews', at } : { key: 'pack' }
}

/** Less than a tenth of a known allowance is left (and some is): without an allowance there is no hint. */
export function agentCreditsLow(credits: AgentCredits) {
  return credits.total !== null && credits.balance > 0 && credits.balance / credits.total < LOW_SHARE
}

/** A balance as people read it in their language: `1,240`. */
export function formatAgentCredits(balance: number, locale?: string) {
  return new Intl.NumberFormat(locale, { maximumFractionDigits: 0 }).format(balance)
}
