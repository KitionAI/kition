import type { WorkspaceDocumentTreeItem } from '@/services/desktop'
import { ONBOARDING_BASE, fetchOnboardingManifest, type OnboardingManifest, type OnboardingPack } from './onboardingManifest'

export type PackImportDeps = {
  fetchBinary: (url: string) => Promise<Uint8Array>
  importFile: (req: { folder: string; filename: string; base64_content: string }) => Promise<unknown>
}

/** What adding a pack did: the files it wrote, and the files it left alone because they were there. */
export type PackImportResult = { added: number; kept: number }

export function uint8ToBase64(bytes: Uint8Array): string {
  let binary = ''
  const chunk = 0x8000
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode.apply(null, Array.from(bytes.subarray(i, i + chunk)))
  }
  return btoa(binary)
}

/** The workspace folder a pack's files go to: `<manifest folder>/<pack folder>`. */
export function onboardingPackFolder(manifest: Pick<OnboardingManifest, 'folder'>, pack: Pick<OnboardingPack, 'folder'>): string {
  return manifest.folder ? `${manifest.folder}/${pack.folder}` : pack.folder
}

function findItem(items: WorkspaceDocumentTreeItem[], path: string): WorkspaceDocumentTreeItem | undefined {
  for (const item of items) {
    if (item.path === path) return item
    if (item.children && path.startsWith(`${item.path}/`)) {
      const found = findItem(item.children, path)
      if (found) return found
    }
  }
  return undefined
}

/** Whether the pack's folder is in the workspace: the pack was added before. */
export function onboardingPackImported(
  items: WorkspaceDocumentTreeItem[],
  manifest: Pick<OnboardingManifest, 'folder'>,
  pack: Pick<OnboardingPack, 'folder'>,
): boolean {
  return findItem(items, onboardingPackFolder(manifest, pack))?.type === 'folder'
}

/**
 * Every path in the workspace tree, lowercased: a file system that ignores case (macOS, Windows)
 * holds one file for two names that differ only in case.
 */
export function workspacePathSet(items: WorkspaceDocumentTreeItem[], target = new Set<string>()): Set<string> {
  for (const item of items) {
    target.add(item.path.toLowerCase())
    if (item.children) workspacePathSet(item.children, target)
  }
  return target
}

/**
 * Copies the pack's files, byte for byte, into its folder. A file whose path is in
 * `existingPaths` (lowercased, `workspacePathSet`) is kept as it is and not written: importing
 * never replaces a person's file, and the workspace host would otherwise add a numbered copy
 * beside it. Every other file is still tried when one fails; the first failure is thrown after.
 */
export async function importOnboardingPack(
  manifest: Pick<OnboardingManifest, 'folder'>,
  pack: OnboardingPack,
  deps: PackImportDeps,
  existingPaths: ReadonlySet<string> = new Set(),
): Promise<PackImportResult> {
  const folder = onboardingPackFolder(manifest, pack)
  const queue = pack.files.filter((file) => !existingPaths.has(`${folder}/${file.filename}`.toLowerCase()))
  const result: PackImportResult = { added: 0, kept: pack.files.length - queue.length }
  let firstError: unknown = null

  async function worker() {
    while (queue.length > 0) {
      const file = queue.shift()
      if (!file) return
      try {
        const bytes = await deps.fetchBinary(`${ONBOARDING_BASE}/${file.asset}`)
        await deps.importFile({ folder, filename: file.filename, base64_content: uint8ToBase64(bytes) })
        result.added += 1
      } catch (err) {
        firstError ??= err
      }
    }
  }

  await Promise.all(Array.from({ length: 3 }, () => worker()))
  if (firstError) throw firstError
  return result
}

/** The folders the first-run setup writes: Getting Started and each first-run pack's folder. */
export async function firstRunFolders(
  fetchManifest: () => Promise<OnboardingManifest> = fetchOnboardingManifest,
): Promise<string[]> {
  const manifest = await fetchManifest()
  return [
    manifest.folder,
    ...manifest.packs.filter((pack) => pack.firstRun).map((pack) => onboardingPackFolder(manifest, pack)),
  ]
}
