import request from './request'
import type { DiscoverProviderModelsPayload, DiscoverProviderModelsResponse } from '@/types/desktopSettings'

export function discoverProviderModels(data: DiscoverProviderModelsPayload) {
  return request
    .post<DiscoverProviderModelsResponse | { data?: DiscoverProviderModelsResponse }>(
      '/v1/desktop/providers/discover-models',
      data,
    )
    .then((response: any) => response?.data || response)
}

export type PortalConnectStartResponse = {
  session_id: string
  authorize_url: string
  expires_at: number
  poll_interval_ms: number
}

export type PortalAccountSession = {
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
  credit_summary?: PortalCreditSummary
}

export type PortalCreditSummary = {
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

export type PortalConnectResultResponse = {
  status: 'pending' | 'completed' | 'error' | 'expired'
  expires_at: number
  session?: PortalAccountSession
  error_message?: string
}

export type PortalSessionStatusResponse = {
  authenticated: boolean
  user_id?: number
  user_email?: string
  token_prefix?: string
  expires_at?: number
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
  credit_summary?: PortalCreditSummary
}

export function startPortalConnect() {
  return request
    .post<PortalConnectStartResponse | { data?: PortalConnectStartResponse }>(
      '/v1/desktop/portal/connect/start',
      {},
    )
    .then((response: any) => response?.data || response)
}

export function getPortalConnectResult(sessionID: string) {
  return request
    .get<PortalConnectResultResponse | { data?: PortalConnectResultResponse }>(
      `/v1/desktop/portal/connect/result/${encodeURIComponent(sessionID)}`,
    )
    .then((response: any) => response?.data || response)
}

export function getPortalSessionStatus(accessToken: string) {
  return request
    .post<PortalSessionStatusResponse | { data?: PortalSessionStatusResponse }>(
      '/v1/desktop/portal/session/status',
      { access_token: accessToken },
    )
    .then((response: any) => response?.data || response)
}

export function logoutPortalSession(accessToken: string) {
  return request
    .post<{ success: boolean } | { data?: { success: boolean } }>(
      '/v1/desktop/portal/logout',
      { access_token: accessToken },
    )
    .then((response: any) => response?.data || response)
}
