import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { integrityOf } from '../../scripts/lib/kitNpm.mjs'
import { bringCommand, commandBundle, commandPlatform, lineProblem, lineWords, otherProcessor, PLACE_COMMAND_HOOK, REMOVE_COMMAND_HOOK, versionProblem } from './bundled-command.mjs'
import { describeTarget } from './release-artifacts.mjs'

let work: string
beforeEach(() => { work = fs.mkdtempSync(path.join(os.tmpdir(), 'bundled-command-')) })
afterEach(() => { fs.rmSync(work, { recursive: true, force: true }) })

/** Where `command.rs` looks for the program, by the text that names the place. */
const shell = fs.readFileSync('src-tauri/src/command.rs', 'utf8')

describe('the kition command in the installers', () => {
  it.each([
    ['aarch64-apple-darwin', 'darwin-arm64'],
    ['x86_64-pc-windows-msvc', 'win32-x64'],
    ['x86_64-unknown-linux-gnu', 'linux-x64'],
  ])('is the one of the target (%s)', (triple, platform) => {
    expect(commandPlatform(describeTarget(triple))).toBe(platform)
  })

  it('is an external program of the macOS app, which the packager signs', () => {
    const program = path.join(work, 'kition')
    fs.writeFileSync(program, 'the program')
    const triple = 'aarch64-apple-darwin'
    const { externalBin: [named], ...rest } = commandBundle({ os: 'macos', triple, program, entry: '' }) as { externalBin: string[] }
    expect(rest).toEqual({})
    expect(fs.readFileSync(`${named}-${triple}`, 'utf8')).toBe('the program')
    expect(shell).toContain(`with_file_name("${path.basename(named)}")`)
  })

  it('is among the resources of Windows, with its entry, and of Linux', () => {
    const at = { triple: '', program: '/a/program', entry: '/b/entry' }
    expect(commandBundle({ os: 'windows', ...at })).toEqual({ resources: { '/a/program': 'resources/bin/kition.exe', '/b/entry': 'resources/bin/kition-entry.exe' } })
    expect(commandBundle({ os: 'linux', ...at })).toEqual({ resources: { '/a/program': 'bin/kition' } })
    expect(shell).toContain('resources.join("resources").join("bin").join("kition.exe")')
    expect(shell).toContain('resources.join("bin").join("kition")')
  })

  it('is put in place by the Windows installer, which does not wait for it without end', () => {
    const flag = /PLACE_FLAG: &str = "(.*)"/.exec(shell)?.[1]
    expect(flag).toBe('--kition-place-command')
    expect(PLACE_COMMAND_HOOK.join('\n')).toContain(`/TIMEOUT=10000 '"$INSTDIR\\\${MAINBINARYNAME}.exe" ${flag}'`)
    // What the installer keeps in $0 is there again.
    const count = (word: string) => PLACE_COMMAND_HOOK.filter((line) => line.trim() === `${word} $0`).length
    expect([count('Push'), count('Pop')]).toEqual([1, 2])
  })

  it('is taken away by the Windows uninstaller, and not by an update', () => {
    const flag = /REMOVE_FLAG: &str = "(.*)"/.exec(shell)?.[1]
    expect(flag).toBe('--kition-remove-command')
    const lines = REMOVE_COMMAND_HOOK.map((line) => line.trim())
    expect([lines[0], lines.at(-1)]).toEqual(['${If} $UpdateMode <> 1', '${EndIf}'])
    expect(lines).toContain(`nsExec::ExecToLog /TIMEOUT=10000 '"$INSTDIR\\\${MAINBINARYNAME}.exe" ${flag}'`)
    const count = (word: string) => lines.filter((line) => line === `${word} $0`).length
    expect([count('Push'), count('Pop')]).toEqual([1, 2])
  })

  // The check of a packaged app (check-bundled-command.mjs), which only the desktop build runs.
  it('is not taken for one of another processor when it fails to start for any other reason', () => {
    expect(otherProcessor({ errno: -86 })).toBe(true)
    const { error } = spawnSync(path.join(work, 'nothing'))
    expect(error).toBeDefined()
    expect(otherProcessor(error)).toBe(false)
    expect(otherProcessor(undefined)).toBe(false)
  })

  it.skipIf(process.platform === 'win32')('is of the version it says only when it also ends well', () => {
    const program = path.join(work, 'kition')
    const problem = (commands: string) => {
      fs.writeFileSync(program, `#!/bin/sh\n${commands}\n`, { mode: 0o755 })
      return versionProblem(program, '1.2.0')
    }
    const said = "echo 'kition 1.2.0 (kit protocol 3, index format 1)'"
    expect(problem(said)).toBeNull()
    expect(problem(`${said}; exit 3`)).toBe('it does not run: it ended with 3')
    expect(problem("echo 'kition 1.2.01 (kit protocol 3)'")).toBe('it is another version')
    expect(versionProblem(path.join(work, 'nothing'), '1.2.0')).toContain('ENOENT')
  })

  it.skipIf(process.platform === 'win32')('is connected by the line of Settings, or the check says what is wrong', () => {
    expect(fs.readFileSync('crates/kition-command/src/lib.rs', 'utf8')).toContain(`format!("${lineWords('{id}').join(' ')}")`)
    const [bin, person] = ['bin', 'person'].map((name) => path.join(work, name))
    fs.mkdirSync(path.join(bin, '1.2.0'), { recursive: true })
    fs.mkdirSync(path.join(person, '.cursor'), { recursive: true })
    const program = path.join(bin, 'kition')
    fs.symlinkSync(path.join('1.2.0', 'kition'), program)
    /** The line's outcome when the command writes `server` for Cursor, and then runs `after`. */
    const outcome = (server: object, after = 'exit 0') => {
      const text = JSON.stringify({ mcpServers: { kition: server } })
      fs.writeFileSync(path.join(bin, '1.2.0', 'kition'), `#!/bin/sh\n[ "$*" = '${lineWords('cursor').join(' ')}' ] || exit 2\necho '${text}' > "$HOME/.cursor/mcp.json"\n${after}\n`, { mode: 0o755 })
      return lineProblem(program, person)
    }
    const args = ['mcp', '--app', 'cursor', '--workspace', '${workspaceFolder}']
    expect(outcome({ command: program, args })).toBeNull()
    for (const damaged of [undefined, [], ['mcp'], ['cursor', ...args], args.slice(1), args.slice(0, 3), args.toSpliced(1, 1), args.with(2, 'claude')]) {
      expect(outcome({ command: program, args: damaged }), String(damaged)).toContain('Cursor is told to start')
    }
    // What a person has in it, such as a key, is not said.
    expect(outcome({ command: program, args: ['mcp'], env: { KEY: 'secret' } })).not.toContain('secret')
    expect(outcome({ command: path.join(bin, '1.2.0', 'kition'), args })).toContain('Cursor is told to start')
    expect(outcome({ command: program, args }, 'echo "unknown flag --app" >&2; exit 1')).toBe('the line does not run: unknown flag --app')
  })

  it('is not downloaded again while it is the program that was downloaded', async () => {
    const pinned = { scope: '@kition', version: '1.2.0', platforms: { 'linux-x64': { integrity: integrityOf(Buffer.from('the package')), size: 1 } } }
    const [program, stamp] = [path.join(work, 'kition'), path.join(work, '.kition-package.json')]
    fs.writeFileSync(program, 'the program')
    fs.writeFileSync(stamp, JSON.stringify({ scope: '@kition', version: '1.2.0', platform: 'linux-x64', integrity: pinned.platforms['linux-x64'].integrity, program: integrityOf(Buffer.from('the program')) }))
    const asked: string[] = []
    const fetchImpl = async (url: string) => { asked.push(url); return new Response('', { status: 404 }) }
    const at = { pinned, platform: 'linux-x64', folder: work, registries: ['https://a.example.test/'], fetchImpl }
    expect(await bringCommand(at)).toBe(program)
    expect(asked).toEqual([])
    await expect(bringCommand({ ...at, pinned: { ...pinned, version: '1.3.0' } })).rejects.toThrow(/no registry has it/)

    // Other bytes under the same stamp, and the right ones behind a link: neither goes into an installer.
    fs.writeFileSync(program, 'the program?')
    await expect(bringCommand(at)).rejects.toThrow(/no registry has it/)
    fs.writeFileSync(path.join(work, 'elsewhere'), 'the program')
    fs.rmSync(program)
    fs.symlinkSync(path.join(work, 'elsewhere'), program)
    await expect(bringCommand(at)).rejects.toThrow(/no registry has it/)
  })
})
