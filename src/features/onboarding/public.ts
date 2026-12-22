/**
 * Public entry of the onboarding feature for other features. Import from
 * here, never from internal modules (enforced by tooling/dependency-cruiser.cjs).
 */
export {
  fetchOnboardingManifest,
  ONBOARDING_WELCOME_PATH,
  type OnboardingManifest,
  type OnboardingPack,
} from './onboardingManifest'
export { ONBOARDING_GUIDE_MANIFEST_URL } from './onboardingGuideManifest'
export {
  importOnboardingPack,
  onboardingPackFolder,
  onboardingPackImported,
  workspacePathSet,
  type PackImportDeps,
  type PackImportResult,
} from './onboardingPacks'
