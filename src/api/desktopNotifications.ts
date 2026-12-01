import type { ApiTimestamp } from '@/types'
import request from './request'
import type { DesktopHook, DesktopHookEvent, DesktopNotificationPolicy } from '@/types/desktopSettings'

export type DesktopNotificationPolicyDTO = {
  system_notifications_enabled: boolean
  on_task_completed: boolean
  on_task_failed: boolean
  on_user_input_needed: boolean
  long_running_threshold_seconds: number
}

export function getNotificationPolicy() {
  return request.get<DesktopNotificationPolicyDTO>('/v1/desktop/notifications')
}

export function putNotificationPolicy(policy: DesktopNotificationPolicyDTO) {
  return request.put<DesktopNotificationPolicyDTO>('/v1/desktop/notifications', policy)
}

export type DesktopLifecycleEvent = 'session_started' | 'on_quit'

export function dispatchLifecycleHook(event: DesktopLifecycleEvent) {
  return request.post<{ message: string }>('/v1/desktop/hooks/lifecycle', { event })
}

export function policyFromDTO(dto: DesktopNotificationPolicyDTO): DesktopNotificationPolicy {
  return {
    systemNotificationsEnabled: dto.system_notifications_enabled,
    onTaskCompleted: dto.on_task_completed,
    onTaskFailed: dto.on_task_failed,
    onUserInputNeeded: dto.on_user_input_needed,
    longRunningThresholdSeconds: dto.long_running_threshold_seconds,
  }
}

export function policyToDTO(policy: DesktopNotificationPolicy): DesktopNotificationPolicyDTO {
  return {
    system_notifications_enabled: policy.systemNotificationsEnabled,
    on_task_completed: policy.onTaskCompleted,
    on_task_failed: policy.onTaskFailed,
    on_user_input_needed: policy.onUserInputNeeded,
    long_running_threshold_seconds: policy.longRunningThresholdSeconds,
  }
}

