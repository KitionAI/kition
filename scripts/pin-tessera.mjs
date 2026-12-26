#!/usr/bin/env node
// Pins Kition to one release of Kition Tessera: the one npm package `@kition/tessera` (subpaths
// /tokens, /icons, /ui), built from the public KitionAI/kition-tessera repository, at one exact
// version. Until its first release under @kition, Kition installs a rehearsal copy by alias
// (`npm:@kitionstage/tessera@<version>`), so the code imports the final name. See
// docs/kition-ui-development.md, Kition Tessera.
//
//   node scripts/pin-tessera.mjs <version>                     pin @kition/tessera to <version> (exact, for example 0.1.0); then pnpm install
//   node scripts/pin-tessera.mjs npm:<scope>/tessera@<version>  pin it to a rehearsal copy; then pnpm install
//   node scripts/pin-tessera.mjs --check                       fail unless it names one exact version
import fs from 'node:fs'
import path from 'node:path'
import { execFileSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const repo = execFileSync('git', ['rev-parse', '--show-toplevel'], { cwd: path.dirname(fileURLToPath(import.meta.url)) }).toString().trim()
const file = path.join(repo, 'package.json')
const manifest = JSON.parse(fs.readFileSync(file, 'utf8'))
const VERSION = '\\d+\\.\\d+\\.\\d+(?:-[0-9A-Za-z.-]+)?'
const SPEC = new RegExp(`^(?:${VERSION}|npm:@[a-z0-9][a-z0-9-]*/tessera@${VERSION})$`)
const arg = process.argv[2]
if (arg === '--check') {
  const spec = manifest.dependencies?.['@kition/tessera']
  if (!SPEC.test(spec ?? '')) {
    console.error(`FAIL Kition Tessera: @kition/tessera is ${spec === undefined ? 'missing' : `not one exact version: ${spec}`}; run node scripts/pin-tessera.mjs <version>`)
    process.exit(1)
  }
  console.log(`PASS Kition Tessera pinned to ${spec}`)
} else if (SPEC.test(arg ?? '')) {
  manifest.dependencies['@kition/tessera'] = arg
  fs.writeFileSync(file, JSON.stringify(manifest, null, 2) + '\n')
  console.log(`pinned Kition Tessera to ${arg}; run pnpm install`)
} else {
  console.error('usage: node scripts/pin-tessera.mjs <version> | npm:<scope>/tessera@<version> | --check')
  process.exit(2)
}
