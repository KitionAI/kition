/**
 * The workspace files each open document links (`links/changed`, Kit UI protocol section 7i, KitLinks
 * LK4): the latest set its kit reported, by document path, so File ▸ Send a Copy… packs them with the
 * document (a film's media). Paths stay as the kit stores them, relative to the document's folder;
 * the desktop shell resolves them inside the workspace (`src-tauri/src/workspace/package.rs`).
 */
import type { KitLink } from '@kition/sdk/protocol'

const reported = new Map<string, KitLink[]>()

/** Keeps `links` as the document `path`'s live link set. */
export function setKitLinks(path: string, links: readonly KitLink[]) {
  reported.set(path, [...links])
}

/** Forgets the document's links (its editor closed). */
export function forgetKitLinks(path: string) {
  reported.delete(path)
}

/** The document-relative paths of the files the document `path` links, each once, in its order. */
export function kitLinkPaths(path: string): string[] {
  const out: string[] = []
  for (const link of reported.get(path) ?? []) {
    const target = link.target.path
    if (target && !out.includes(target)) out.push(target)
  }
  return out
}
