import {
  createWorkspaceFolder,
  importWorkspaceFile,
  writeWorkspaceDocument,
} from '@/services/desktop'
import { readBundledAssetBytes, readBundledAssetText } from '@/lib/bundledAssets'
import {
  ONBOARDING_BASE,
  fetchOnboardingManifest,
} from './onboardingManifest'
import { importOnboardingPack, uint8ToBase64 } from './onboardingPacks'

export type SeedDeps = {
  fetchText: (url: string) => Promise<string>
  fetchBinary: (url: string) => Promise<Uint8Array>
  createFolder: (req: { parent_folder: string; name: string }) => Promise<unknown>
  writeDocument: (path: string, content: string) => Promise<unknown>
  importFile: (req: { folder: string; filename: string; base64_content: string }) => Promise<unknown>
}

const defaultDeps: SeedDeps = {
  fetchText: readBundledAssetText,
  fetchBinary: readBundledAssetBytes,
  createFolder: (req) => createWorkspaceFolder(req),
  writeDocument: (path, content) => writeWorkspaceDocument(path, content),
  importFile: (req) => importWorkspaceFile(req),
}

/**
 * Adds the first-run files to an empty workspace: the welcome note, the images, and every pack
 * marked `firstRun`, each file copied as it was built. Returns the welcome document path.
 */
export async function seedOnboardingPack(deps: SeedDeps = defaultDeps): Promise<string> {
  const manifest = await fetchOnboardingManifest(deps.fetchText)
  const folder = manifest.folder

  await deps.createFolder({ parent_folder: '', name: folder })

  const welcomeBody = await deps.fetchText(`${ONBOARDING_BASE}/${manifest.welcome.asset}`)
  const welcomeFolder = manifest.welcome.folder === undefined
    ? folder
    : manifest.welcome.folder.trim()
  const welcomePath = welcomeFolder
    ? `${welcomeFolder}/${manifest.welcome.filename}`
    : manifest.welcome.filename
  await deps.writeDocument(welcomePath, welcomeBody)

  for (const image of manifest.images ?? []) {
    const bytes = await deps.fetchBinary(`${ONBOARDING_BASE}/${image.asset}`)
    await deps.importFile({
      folder,
      filename: image.filename,
      base64_content: uint8ToBase64(bytes),
    })
  }

  for (const pack of manifest.packs.filter((each) => each.firstRun)) {
    await importOnboardingPack(manifest, pack, deps)
  }

  return welcomePath
}
