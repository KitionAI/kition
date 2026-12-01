import type { PaginationResponse } from '@/types'

type ApiEnvelope<T> = {
  code?: number
  message?: string
  data?: T
}

const unwrapResponseData = <T>(response: ApiEnvelope<T> | T | null | undefined, fallback: T): T => {
  if (response && typeof response === 'object' && 'data' in response) {
    return ((response as ApiEnvelope<T>).data ?? fallback) as T
  }

  return ((response as T) ?? fallback) as T
}

export const unwrapArrayResponse = <T>(response: ApiEnvelope<T[]> | T[] | null | undefined): T[] => {
  return unwrapResponseData<T[]>(response, [])
}

