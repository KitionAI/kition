import { installKitCatalog, type KitManifest } from '@/lib/kitCatalog'

/**
 * Installs the kit catalog of src/test/setup.ts (the manifests the Rust kit host's tests keep) with
 * one kit that declares an outline (platform K24). No kit of this build declares one since Table
 * 0.2.0, whose tables moved into its own sidebar, but the workspace tree still lists the parts of a
 * kit that does: Table's manifest with the outline command it had stands in for such a kit.
 */
export function installKitsWithAnOutline() {
  const manifests = Object.values(import.meta.glob<KitManifest>('../../crates/kition-kits/tests/fixtures/kits/*.json', { eager: true, import: 'default' }))
  installKitCatalog(manifests.map((manifest) => (manifest.id === 'kit.table' ? { ...manifest, outline: { command: 'file.outline' } } : manifest)))
}
