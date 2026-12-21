/** The values of a custom provider's choices; Settings names each from `settings.json` (`models.authSchemes`, `models.wireApis`, `models.webSearchVersions`, `models.reasoning`). */
export const customAuthSchemeOptions = ['bearer', 'raw', 'x-api-key'] as const

export const customWireApiOptions = ['responses', 'chat_completions', 'anthropic_messages'] as const

export const hostedWebSearchVersionOptions = ['20260209', '20250305'] as const

export const customReasoningOptions = ['minimal', 'low', 'medium', 'high', 'xhigh', 'max'] as const
