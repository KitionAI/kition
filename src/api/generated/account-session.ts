/* eslint-disable */
/**
 * GENERATED FILE. Do not edit.
 * Source: contracts/runtime/account-session.schema.json
 * Regenerate with: pnpm run contracts:generate
 */

export type AccountSessionCreditSummary = {
  credit_total?: number
  credit_balance?: number
  credit_spent?: number
  period_credit_total?: number
  period_credit_balance?: number
  period_credit_spent?: number
  wallet_credit_total?: number
  wallet_credit_balance?: number
  wallet_credit_spent?: number
  plan_code?: string
  plan_display_name?: string
  plan_type?: string
  subscription_status?: string
  credit_purchased_total?: number
  credit_granted_total?: number
  lifetime_credit_total?: number
  credit_reset_cycle?: string
  credit_reset_at?: number | null
}

export type AccountSessionContract = {
  access_token: string
  token_prefix: string
  user_id: number
  user_email: string
  expires_at: number
  credit_total?: number
  credit_balance?: number
  credit_spent?: number
  period_credit_total?: number
  period_credit_balance?: number
  period_credit_spent?: number
  wallet_credit_total?: number
  wallet_credit_balance?: number
  wallet_credit_spent?: number
  plan_code?: string
  plan_display_name?: string
  plan_type?: string
  subscription_status?: string
  credit_purchased_total?: number
  credit_granted_total?: number
  lifetime_credit_total?: number
  credit_reset_cycle?: string
  credit_reset_at?: number | null
  billing_url?: string
  topup_url?: string
  support_url?: string
  terms_url?: string
  privacy_url?: string
  credit_summary?: AccountSessionCreditSummary
}
