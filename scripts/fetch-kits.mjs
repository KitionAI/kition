#!/usr/bin/env node
// Downloads the kit packages pinned in kits/kits.lock.json (by scripts/pin-kits.mjs) into
// public/kits/<kit>-ui, where the build includes them (docs/kits.md, section 4b).
//
//   node scripts/fetch-kits.mjs                   fetch the packages that are missing or not the pinned ones
//   node scripts/fetch-kits.mjs --check           only compare public/kits with the lock
//   ... --lock <file>                             read another lock file
//   ... --kits-dir <dir>                          put the editor packages into <dir> instead of public/kits
//   ... --headless <dir>                          also fetch each pin's platform packages into <dir>/<kit>-<platform>
//   ... --platform <platform>                     with --headless, only that platform's packages (linux-x64, ...)
//   node scripts/fetch-kits.mjs --command <dir> --platform <platform>
//                                                 only bring the kition command line Kition ships, as
//                                                 kits/cli.lock.json pins it (scripts/lib/kitionCommand.mjs)
//   node scripts/fetch-kits.mjs --resources       only bring the fonts and other files the packages there list
//                                                 (with --check: only compare them)
//
// A pin's editor package (`<scope>/<kit>`: the pin's `scope`, scripts/lib/kitNpm.mjs) is downloaded
// from the first registry that serves it with the pinned integrity and size
// (scripts/lib/kitNpm.mjs `registries`: KITION_NPM_REGISTRY, comma-separated; ~/.npmrc's
// <scope>:registry; npm_config_registry or ~/.npmrc's registry; npmjs.org; npmmirror.com); its
// <kit>-ui folder replaces public/kits/<kit>-ui. `--headless` downloads the headless package of
// each platform the pin names, checked the same way, and unpacks it (kit.json and the executable);
// the app ships none of them today. `--platform` limits `--headless` to one platform, which every
// pin must name; CI fetches the runner's own (.github/workflows/ci.yml, "Kit tests").
//
// The fonts and other files the packages list and every document may need come with them, each once
// for all kits, in public/kits/resources/ (scripts/lib/kitResources.mjs).
//
// A fetched package gets a stamp (.kition-package.json) with what it was fetched by. A package
// without it, or with another one (a local build by scripts/build-kit-ui.sh, or another package), is
// not the pinned one even when its version matches, so it is fetched again and `--check` fails. Set
// KITION_KEEP_LOCAL_KITS=1 to keep local builds of the pinned version and commit instead.
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { COMMAND_LOCK, commandProblem, fetchCommand, readCommandLock } from './lib/kitionCommand.mjs'
import { configuredRegistries } from './lib/kitNpm.mjs'
import { installKitResources, kitResourceProblems } from './lib/kitResources.mjs'
import { fetchHeadlessPackages, fetchKitPackage, kitPackageProblem, pinnedPackage, readKitLockFile } from './lib/kitPackages.mjs'

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const args = process.argv.slice(2)
/** The value after `flag`, or `fallback`. */
function value(flag, fallback, what) {
  const at = args.indexOf(flag)
  if (at < 0) return fallback
  if (!args[at + 1] || args[at + 1].startsWith('--')) throw new Error(`${flag} needs ${what}`)
  return args[at + 1]
}
/** The path after `flag`, resolved from the working directory, or `fallback`. */
function option(flag, fallback) {
  const given = value(flag, null, 'a path')
  return given === null ? fallback : path.resolve(given)
}

async function bringResources(kitsDir, list) {
  const { brought, removed } = await installKitResources(kitsDir, list)
  if (brought.length || removed.length) console.log(`the kits' shared files: ${brought.length} brought, ${removed.length} removed`)
}

/** Says what is wrong with those files, and how many problems there are. */
function checkResources(kitsDir) {
  const problems = kitResourceProblems(kitsDir)
  for (const problem of problems) console.error(problem)
  return problems.length
}

async function main() {
  const kitsDir = option('--kits-dir', path.join(repoRoot, 'public', 'kits'))
  const headlessDir = option('--headless', null)
  const platform = value('--platform', null, 'a platform')
  const commandDir = option('--command', null)
  if (platform && !headlessDir && !commandDir) throw new Error('--platform needs --headless or --command')
  if (commandDir && !platform) throw new Error('--command needs --platform')
  const list = configuredRegistries()
  const checkOnly = args.includes('--check')
  const keepLocal = process.env.KITION_KEEP_LOCAL_KITS === '1'
  let problems = 0
  if (commandDir) {
    const pinned = readCommandLock(option('--lock', path.join(repoRoot, COMMAND_LOCK)))
    const problem = commandProblem(commandDir, pinned, platform)
    if (problem && checkOnly) console.error(problem)
    else if (problem) console.log(`fetched the kition command ${pinned.version} for ${platform} from ${await fetchCommand(pinned, platform, commandDir, list)}`)
    else console.log(`the kition command ${pinned.version} for ${platform}: up to date`)
    return problem && checkOnly ? 1 : 0
  }
  if (args.includes('--resources')) {
    if (checkOnly) return checkResources(kitsDir)
    await bringResources(kitsDir, list)
    return 0
  }
  const lock = readKitLockFile(option('--lock', path.join(repoRoot, 'kits', 'kits.lock.json')))
  for (const [kit, pinned] of Object.entries(lock)) {
    const problem = kitPackageProblem(kitsDir, kit, pinned)
    if (!problem) {
      console.log(`${kit} ${pinned.version}: up to date`)
    } else if (!checkOnly && keepLocal && !kitPackageProblem(kitsDir, kit, pinned, { stamp: false })) {
      console.warn(`${problem}; kept (KITION_KEEP_LOCAL_KITS=1)`)
    } else if (checkOnly) {
      console.error(problem)
      problems += 1
    } else {
      const from = await fetchKitPackage(kit, pinned, kitsDir, list)
      console.log(`fetched ${kit} ${pinned.version} (${pinnedPackage(kit, pinned)}) from ${from}`)
    }
    if (headlessDir && !checkOnly) {
      let platforms = pinned.platforms
      if (platform) {
        if (!pinned.platforms[platform]) throw new Error(`${kit} ${pinned.version}: the lock pins no ${platform} package`)
        platforms = { [platform]: pinned.platforms[platform] }
      }
      const fetched = await fetchHeadlessPackages(kit, { ...pinned, platforms }, headlessDir, list)
      for (const [name, from] of Object.entries(fetched)) {
        console.log(`fetched ${kit} ${pinned.version} for ${name} into ${path.join(headlessDir, `${kit}-${name}`)} from ${from}`)
      }
    }
  }
  if (!Object.keys(lock).length) console.log('the lock pins no kits')
  if (checkOnly) problems += checkResources(kitsDir)
  else await bringResources(kitsDir, list)
  return problems
}

try {
  process.exit((await main()) ? 1 : 0)
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error))
  process.exit(1)
}
