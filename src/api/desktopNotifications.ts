import request from './request'

type DesktopLifecycleEvent = 'session_started' | 'on_quit'

export function dispatchLifecycleHook(event: DesktopLifecycleEvent) {
  return request.post<{ message: string }>('/v1/desktop/hooks/lifecycle', { event })
}
