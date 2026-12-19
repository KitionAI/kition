/** The Kition credits behind Kition Cloud models, as the agent panel shows them. */
import type { PortalAccountSession } from '@/api/desktop'

/** The balance left and the allowance it is part of; `total` is `null` when the account does not say. */
export type AgentCredits = { balance: number; total: number | null }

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
  return { balance: Math.max(0, balance), total: total !== null && total > 0 ? total : null }
}

/** Less than a tenth of a known allowance is left (and some is): without an allowance there is no hint. */
export function agentCreditsLow(credits: AgentCredits) {
  return credits.total !== null && credits.balance > 0 && credits.balance / credits.total < LOW_SHARE
}

/** A balance as people read it in their language: `1,240`. */
export function formatAgentCredits(balance: number, locale?: string) {
  return new Intl.NumberFormat(locale, { maximumFractionDigits: 0 }).format(balance)
}
