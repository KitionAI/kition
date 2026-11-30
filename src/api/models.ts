import request from './request'
import type { AIModel, AIModelForm, ChatRequest, ChatResponse, ModelCapability } from '@/types'

// List AI models
export function getAIModels(capability?: ModelCapability) {
  return request.get<AIModel[]>('/v1/models', {
    params: capability ? { capability } : {}
  })
}

/**
 * One-shot, non-streaming completion. Pass `signal` to cancel; a cancelled
 * call rejects, so callers should check `signal.aborted` before reporting.
 * Errors are left to the caller rather than logged as request failures.
 */
export function chatWithModel(data: ChatRequest, options: { signal?: AbortSignal } = {}) {
  return request.post<ChatResponse>('/v1/ai/chat', data, {
    signal: options.signal,
    suppressErrorMessage: true,
  })
}

// Create AI model

// Update AI model

// Delete AI model
