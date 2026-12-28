import i18next from 'i18next'

import { AiGenerateError, generateForKit, type AiGenerateRequest } from '@/api/aiGenerate'
import { loadDesktopSettings } from '@/services/desktopSettings'
import { buildDesktopRuntimeModel, canUseDesktopProvider, findOwnTextProvider, resolvePreferredDesktopMediaModel } from '@/services/mediaModels'
import { ensurePortalAccountSessionRestored } from '@/services/portalAccount'
import type { DesktopProviderKind, DesktopSettingsState } from '@/types/desktopSettings'
import type { RuntimeWritingModel } from '@/types'
import { GENERATE_PURPOSES, KitRpcError, type KitDefinedGeneratePurpose, type KitGeneratePart, type KitGenerateParams, type KitGenerateResult } from '@kition/sdk/protocol'

/** A refusal of `host/generate` (Kit UI protocol section 7j), with its reason. */
function refuse(reason: string, message: string): never {
  throw new KitRpcError(-32000, message, { reason })
}

/** The words of a refusal the kit shows the person as they are (`kitHost.ai` of the `workspace` strings). */
const words = (key: 'noModel' | 'noImageModel' | 'signIn' | 'accountUnreachable') => i18next.t(`kitHost.ai.${key}`, { ns: 'workspace' })

/** Why the Kition account cannot be used now: nobody is signed in, or it could not be read. */
type AccountFailure = 'signIn' | 'accountUnreachable'

async function kitionAccountFailure(): Promise<AccountFailure | null> {
  try {
    await ensurePortalAccountSessionRestored()
    return null
  } catch (error) {
    return (error as { code?: unknown } | null)?.code === 'temporary_failure' ? 'accountUnreachable' : 'signIn'
  }
}

/**
 * The model the person's settings choose for a kit's generation: the document's preference when
 * it names one of the person's models (`desktop:<provider>:<model>`, as AI fields store it), the
 * preferred image model for images, and the model of the provider in use for text. The kit's
 * preference is a hint only (UI-G2): a model the person has not set up is never used. While the
 * provider in use cannot answer (Kition Cloud before anyone signed in, a provider without a key),
 * the person's own provider that can answers, as in AI Chat. An account that cannot be reached for
 * now is said, not gone around: the person put Kition Cloud in use.
 */
async function resolveGenerateRuntimeModel(output: 'text' | 'image', preference?: string): Promise<RuntimeWritingModel | undefined> {
  const named = preference?.match(/^desktop:([^:]+):(.+)$/)
  const namedKind = named?.[1] as DesktopProviderKind | undefined
  let settings = await loadDesktopSettings()
  let accountFailure: AccountFailure | null = null
  if (namedKind === 'kition_console' || settings.models.activeProvider === 'kition_console') {
    accountFailure = await kitionAccountFailure()
    settings = await loadDesktopSettings()
  }
  const canUse = (kind: DesktopProviderKind) => {
    const provider = settings.providers[kind]
    return Boolean(provider) && !(kind === 'kition_console' && accountFailure) && canUseDesktopProvider(kind, provider)
  }
  if (named && namedKind && canUse(namedKind)) return buildDesktopRuntimeModel(namedKind, settings.providers[namedKind], named[2])
  if (accountFailure === 'accountUnreachable' && settings.models.activeProvider === 'kition_console') refuse('unavailable', words(accountFailure))
  const model = output === 'image' ? resolvePreferredDesktopMediaModel(settings, 'image') : textModel(settings, canUse)
  if (!model && accountFailure) refuse('unavailable', words(accountFailure))
  return model
}

/** The text model of the provider in use, else of the person's own provider that can answer. */
function textModel(settings: DesktopSettingsState, canUse: (kind: DesktopProviderKind) => boolean): RuntimeWritingModel | undefined {
  const active = settings.models.activeProvider
  const own = canUse(active) ? null : findOwnTextProvider(settings)
  if (own) return buildDesktopRuntimeModel(own.kind, settings.providers[own.kind], own.modelName)
  if (!canUse(active)) return undefined
  const provider = settings.providers[active]
  const modelName = settings.models.selectedModelByProvider[active]
    || settings.models.preferredWritingModel
    || settings.models.preferredChatModel
    || settings.models.preferredDefaultModel
    || provider.discoveredModels?.[0]
    || ''
  return modelName ? buildDesktopRuntimeModel(active, provider, modelName) : undefined
}

function toBase64(bytes: ArrayBuffer) {
  const view = new Uint8Array(bytes)
  let binary = ''
  for (let index = 0; index < view.length; index += 0x8000) binary += String.fromCharCode(...view.subarray(index, index + 0x8000))
  return btoa(binary)
}

function fromBase64(text: string) {
  const binary = atob(text)
  const bytes = new Uint8Array(binary.length)
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index)
  return bytes.buffer
}

function requestPart(part: KitGeneratePart): AiGenerateRequest['messages'][number]['parts'][number] {
  if (part.type === 'text') return { type: 'text', text: part.text }
  if ('bytes' in part) return { type: 'image', mime: part.mime, data: toBase64(part.bytes) }
  return { type: 'image', url: part.url }
}

/** A purpose section 7j defines, which Kition serves (UI-G4). */
function isDefinedPurpose(purpose: unknown): purpose is KitDefinedGeneratePurpose {
  return (GENERATE_PURPOSES as readonly unknown[]).includes(purpose)
}

/** A kit's own purpose (UI-G4): `<kit>.<name>`, lowercase letters, digits and hyphens. */
function isKitPurpose(purpose: unknown): purpose is string {
  return typeof purpose === 'string' && /^[a-z][a-z0-9-]*\.[a-z][a-z0-9-]*$/.test(purpose)
}

/**
 * `host/generate` for a kit (Kit UI protocol section 7j): runs the kit's prompt on the
 * person's model through the runtime, which logs its usage; the kit writes the answer into its
 * document itself. Kition serves the defined purposes, `ai-field` (an AI field's cell) and
 * `rewrite` (text the person selected, rewritten as they asked), and a kit's own purposes
 * (`<kit>.<name>`, UI-G4), for every kit alike: the same model call, recorded under the purpose
 * the kit named. `mountKit` already refused a purpose that names another kit; any other string is
 * `not-allowed`.
 */
export async function kitionGenerate(params: KitGenerateParams): Promise<KitGenerateResult> {
  const purpose: unknown = params.purpose
  if (!isDefinedPurpose(purpose) && !isKitPurpose(purpose)) refuse('not-allowed', `Kition does not generate for ${JSON.stringify(purpose)}`)
  if (params.output !== 'text' && params.output !== 'image') refuse('failed', `unknown output ${String(params.output)}`)
  if (!Array.isArray(params.messages) || !params.messages.length) refuse('failed', 'the request has no messages')
  const runtimeModel = await resolveGenerateRuntimeModel(params.output, params.model)
    .catch((error: unknown) => (error instanceof KitRpcError ? Promise.reject(error) : refuse('unavailable', error instanceof Error ? error.message : String(error))))
  // An image needs a provider that makes images and a model of it named as one (`gpt-image-1`,
  // `dall-e-3`, `flux…`); a text model set up is not enough, so say which is missing.
  if (!runtimeModel) refuse('unavailable', words(params.output === 'image' ? 'noImageModel' : 'noModel'))
  try {
    const answer = await generateForKit({
      purpose,
      output: params.output,
      runtimeModel: runtimeModel as AiGenerateRequest['runtimeModel'],
      messages: params.messages.map((message) => ({ role: message.role, parts: message.parts.map(requestPart) })),
      ...(params.options ? { options: params.options } : {}),
    })
    return {
      ...(answer.text != null ? { text: answer.text } : {}),
      ...(answer.image ? { image: { mime: answer.image.mime, bytes: fromBase64(answer.image.data) } } : {}),
      model: answer.model,
      ...(answer.usage ? { usage: answer.usage } : {}),
    }
  } catch (error) {
    // A refusal names its reason (`AiGenerateError`); anything else failed.
    const reason = error instanceof AiGenerateError ? error.reason : (error as { reason?: unknown } | null)?.reason
    refuse(typeof reason === 'string' ? reason : 'failed', error instanceof Error ? error.message : String(error))
  }
}
