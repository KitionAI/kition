import type { KitsSharedFile } from '@/api/kits'

/** One resource of a kind: a font with its styles and licence, an instrument with its recordings. */
export type SharedResource = {
  /** Its folder: `fonts/noto-sans-sc`. */
  id: string
  title: string
  files: number
  size: number
  /** The licences' SPDX identifiers. */
  licenses: string[]
  kits: string[]
  /** `included` with this Kition, `here` on this computer, or got when a document `needs` it. */
  standing: 'included' | 'here' | 'needs'
}

/** `noto-sans-sc` as a title: Noto Sans SC. */
function titled(name: string) {
  return name.split('-').map((word) => (word.length < 3 ? word.toUpperCase() : word[0].toUpperCase() + word.slice(1))).join(' ')
}

/** The listed files by kind (`fonts`), each kind's resources by name. */
export function sharedResources(files: readonly KitsSharedFile[]): { kind: string; title: string; resources: SharedResource[] }[] {
  const folders = new Map<string, KitsSharedFile[]>()
  for (const file of files) {
    if (!file.path) continue
    const id = file.path.split('/').slice(0, 2).join('/')
    folders.set(id, [...(folders.get(id) ?? []), file])
  }
  const kinds = new Map<string, SharedResource[]>()
  for (const [id, members] of [...folders].sort(([a], [b]) => a.localeCompare(b))) {
    const [kind, name] = id.split('/')
    const all = (has: (file: KitsSharedFile) => boolean) => members.every(has)
    const resource: SharedResource = {
      id,
      title: titled(name),
      files: members.length,
      size: members.reduce((sum, file) => sum + file.size, 0),
      licenses: [...new Set(members.flatMap((file) => file.license ?? []))],
      kits: [...new Set(members.flatMap((file) => file.kits))].sort(),
      standing: all((file) => file.included) ? 'included' : all((file) => file.here || file.included) ? 'here' : 'needs',
    }
    kinds.set(kind, [...(kinds.get(kind) ?? []), resource])
  }
  return [...kinds].map(([kind, resources]) => ({ kind, title: titled(kind), resources }))
}
