import { readBundledAssetText, resolveBundledAssetURL } from '@/lib/bundledAssets'

/** One bundled file of a pack, copied as bytes to `<folder>/<pack folder>/<filename>`. */
type OnboardingPackFile = { asset: string; filename: string }

/**
 * A named set of bundled files that lands in one folder under the manifest's folder. The first
 * run of an empty workspace adds every pack marked `firstRun`; Settings > General > Sample data
 * adds any pack on request.
 */
export type OnboardingPack = {
  id: string
  name: string
  summary: string
  folder: string
  firstRun?: boolean
  files: OnboardingPackFile[]
}

export type OnboardingManifest = {
  version: number
  folder: string
  welcome: {
    filename: string
    asset: string
    folder?: string
  }
  images?: Array<{ asset: string; filename: string }>
  packs: OnboardingPack[]
}

export const ONBOARDING_BASE = resolveBundledAssetURL('onboarding')
export const ONBOARDING_WELCOME_PATH = 'Getting Started/Welcome to Kition.md'

export async function fetchOnboardingManifest(
  fetchText: (url: string) => Promise<string> = defaultFetchText,
): Promise<OnboardingManifest> {
  const text = await fetchText(`${ONBOARDING_BASE}/manifest.json`)
  return JSON.parse(text) as OnboardingManifest
}

async function defaultFetchText(url: string): Promise<string> {
  return readBundledAssetText(url)
}
