import { useCallback, useState } from 'react'
import i18next from 'i18next'
import {
  importWorkspaceFile,
  listWorkspaceDocuments,
  type WorkspaceDocumentTreeItem,
} from '@/services/desktop'
import {
  importOnboardingPack,
  workspacePathSet,
  type OnboardingManifest,
  type OnboardingPack,
  type PackImportDeps,
  type PackImportResult,
} from '@/features/onboarding/public'
import { readBundledAssetBytes } from '@/lib/bundledAssets'

export type OnboardingPackImportStatus =
  | { kind: 'idle' }
  | { kind: 'running'; packId: string }
  | ({ kind: 'done'; packId: string } & PackImportResult)
  | { kind: 'error'; packId: string; message: string }

export type PackWorkspaceDeps = PackImportDeps & {
  listDocuments: () => Promise<{ items: WorkspaceDocumentTreeItem[] }>
}

const defaultDeps: PackWorkspaceDeps = {
  listDocuments: () => listWorkspaceDocuments(),
  fetchBinary: readBundledAssetBytes,
  importFile: (req) => importWorkspaceFile(req),
}

/**
 * Adds a pack to the open workspace, reading the workspace just before: a file that is already
 * there (also one added since Settings opened) is kept, never replaced or copied beside.
 */
export async function importOnboardingPackIntoWorkspace(
  manifest: OnboardingManifest,
  pack: OnboardingPack,
  deps: PackWorkspaceDeps = defaultDeps,
): Promise<PackImportResult> {
  const { items } = await deps.listDocuments()
  return importOnboardingPack(manifest, pack, deps, workspacePathSet(items))
}

export function useImportOnboardingPacks(
  manifest: OnboardingManifest,
  refreshWorkspace: () => Promise<void>,
  deps: PackWorkspaceDeps = defaultDeps,
) {
  const [status, setStatus] = useState<OnboardingPackImportStatus>({ kind: 'idle' })

  const importPack = useCallback(async (packId: string) => {
    const pack = manifest.packs.find((each) => each.id === packId)
    if (!pack) return
    setStatus({ kind: 'running', packId })
    try {
      const result = await importOnboardingPackIntoWorkspace(manifest, pack, deps)
      setStatus({ kind: 'done', packId, ...result })
    } catch (err) {
      setStatus({ kind: 'error', packId, message: (err as Error).message || i18next.t('onboardingGuides.noDetails', { ns: 'settings' }) })
    }
    await refreshWorkspace().catch(() => {})
  }, [manifest, refreshWorkspace, deps])

  return { status, importPack }
}
