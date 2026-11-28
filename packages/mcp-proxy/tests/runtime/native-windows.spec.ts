import { mkdir, mkdtemp, readFile, realpath, rm, unlink, writeFile } from 'node:fs/promises'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { basename, dirname, join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { beforeAll, expect, it, onTestFinished } from 'vitest'
import { createHash, randomUUID } from 'node:crypto'
import {
  compileWindowsUriHelper,
  WINDOWS_URI_BUILD_TIMEOUT_MS,
} from '../../scripts/build/native-builder'
import { installWindowsUri, uninstallWindowsUri } from '../reference/runtime/windows-install'
import { extendWin32ProcessBindings } from '@deepseek-ai/dsh-win32-process'

// rustup and Cargo each get the build timeout on a cold runner.
const helperSetupTimeoutMs = 2 * WINDOWS_URI_BUILD_TIMEOUT_MS + 30_000
let hostHelper: Buffer
beforeAll(async () => {
  if (process.platform !== 'win32') return
  const directory = await mkdtemp(join(tmpdir(), 'mcp-uri-host-'))
  try {
    hostHelper = await readFile(
      await compileWindowsUriHelper(directory, WINDOWS_URI_BUILD_TIMEOUT_MS),
    )
  } finally {
    await rm(directory, { recursive: true, force: true })
  }
}, helperSetupTimeoutMs)

async function copyHostHelper(directory: string) {
  await mkdir(directory, { recursive: true })
  const file = join(directory, 'mcp-proxy.exe')
  await writeFile(file, hostHelper)
  return file
}

function shortPath(path: string): string {
  const api = extendWin32ProcessBindings<{
    short(path: string, output: Buffer, length: number): number
  }>(({ kernel32, bind }) => ({
    short: bind(kernel32, 'GetShortPathNameW', 'uint32', ['str16', 'void *', 'uint32']) as (
      path: string,
      output: Buffer,
      length: number,
    ) => number,
  }))
  const output = Buffer.alloc(65536),
    length = api.short(path, output, 32768)
  if (length === 0 || length >= 32768) throw new Error('Cannot query owned short path')
  return output.toString('utf16le', 0, length * 2)
}

it.skipIf(process.platform !== 'win32').each([
  { target: 'x86_64-pc-windows-msvc', machine: 0x8664 },
  { target: 'i686-pc-windows-msvc', machine: 0x14c },
])(
  'builds a branded native URI entry without a CLR runtime dependency for $target',
  { timeout: helperSetupTimeoutMs },
  async ({ target, machine }) => {
    const root = await mkdtemp(join(tmpdir(), 'mcp-uri-rust-'))
    onTestFinished(() => rm(root, { recursive: true, force: true }))
    const bytes = await readFile(
      await compileWindowsUriHelper(root, WINDOWS_URI_BUILD_TIMEOUT_MS, target),
    )
    const pe = bytes.readUInt32LE(0x3c)
    const optional = pe + 24
    expect(bytes.readUInt16LE(pe + 4)).toBe(machine)
    const directories = optional + (bytes.readUInt16LE(optional) === 0x20b ? 112 : 96)
    expect(bytes.readUInt32LE(directories + 14 * 8)).toBe(0)
    expect(bytes.readUInt16LE(optional + 68)).toBe(2) // GUI subsystem: no console flash.
    // Windows uses FileDescription for the handler's name in the browser prompt.
    const key = Buffer.from('FileDescription\0', 'utf16le')
    const description = bytes.indexOf(key)
    expect(description).toBeGreaterThan(0)
    const value = (description + key.length + 3) & ~3
    const brand = Buffer.from('mcp-proxy\0', 'utf16le')
    expect(bytes.subarray(value, value + brand.length)).toEqual(brand)
  },
)

it.skipIf(process.platform !== 'win32').each([{ pairing: false }, { pairing: true }])(
  'launches fixed profile arguments through a GUI executable, mode=%o',
  { timeout: 15000 },
  async ({ pairing }) => {
    const root = await mkdtemp(join(tmpdir(), 'mcp proxy & native-'))
    const spec = {
      profileDir: root,
      home: root,
      profile: 'mcp-proxy',
      node: join(root, 'native desktop.exe'),
      cli: join(root, 'dsh fixture.mjs'),
      settings: join(root, 'received.json'),
      desktop: true,
      registryKey: `Software\\mcp-proxy-test-${randomUUID()}`,
      localAppData: join(root, 'isolated-data'),
    }
    onTestFinished(async () => {
      try {
        await uninstallWindowsUri(spec, 5000, new AbortController().signal)
      } finally {
        await rm(root, { recursive: true, force: true })
      }
    })
    const helper = await copyHostHelper(join(root, 'build'))
    const output = join(root, 'received.json')
    await promisify(execFile)(
      'rustc',
      [
        '--edition=2021',
        '--crate-name',
        'native_desktop_fixture',
        resolve(import.meta.dirname, '../utils/native-uri/desktop.rs'),
        '-o',
        spec.node,
      ],
      { timeout: 10000, windowsHide: true },
    )
    const executable = await installWindowsUri(spec, helper, 5000, new AbortController().signal)
    const uri =
      `mcp-proxy://associate/${'a'.repeat(43)}` +
      (pairing ? '?v=2&origin=https%3A%2F%2Fdsh.example' : '')
    await promisify(execFile)(executable, [uri], { timeout: 5000, windowsHide: true })
    await expect
      .poll(async () => {
        try {
          return JSON.parse(await readFile(output, 'utf8')) as unknown
        } catch (_error) {
          return undefined
        }
      })
      .toEqual({
        args: ['--config', output, uri],
        home: root,
        nodeMode: null,
        localAppData: spec.localAppData,
      })
    const events = await readFile(
      join(dirname(executable), basename(executable, '.exe') + '.activation.log'),
      'utf8',
    )
    expect(events).toContain('activation-received')
    expect(events).toContain('child-spawned')
    expect(events).not.toContain('a'.repeat(43))
  },
)

// Compilation, native path probes and multiple bounded registry transactions
it.skipIf(process.platform !== 'win32')(
  'refuses retired non-desktop runtime receipts without launching Node',
  { timeout: 15000 },
  async () => {
    const root = await mkdtemp(join(tmpdir(), 'mcp-retired-uri-'))
    onTestFinished(() => rm(root, { recursive: true, force: true }))
    const helper = await copyHostHelper(root)
    await writeFile(
      join(root, 'launcher.json'),
      JSON.stringify({
        version: 1,
        node: process.execPath,
        associateArgs: '--version',
        home: root,
        desktop: false,
        installTimeoutMs: 5000,
      }),
    )
    await expect(
      promisify(execFile)(helper, [`mcp-proxy://associate/${'a'.repeat(43)}`], {
        timeout: 5000,
        windowsHide: true,
      }),
    ).rejects.toMatchObject({ code: 1 })
  },
)

// need an aggregate budget; each installer transaction still retains its 5s limit.
it.skipIf(process.platform !== 'win32').each(['native', 'short'] as const)(
  'installs and upgrades an owned launcher through %s paths',
  { timeout: 90000 },
  async (mode, context) => {
    const created = await mkdtemp(join(tmpdir(), 'mcp-proxy-install-long-directory-'))
    onTestFinished(() => rm(created, { recursive: true, force: true }))
    const canonical = await realpath(created)
    const short = mode === 'short' ? shortPath(canonical) : canonical
    if (mode === 'short' && short === canonical) {
      context.skip()
      return
    } // Volume has 8.3 aliases disabled.
    const root = mode === 'short' ? short : created
    const helper = await copyHostHelper(join(root, 'build'))
    const spec = {
      profileDir: root,
      home: root,
      profile: 'mcp-proxy',
      node: process.execPath,
      cli: join(root, 'dsh.js'),
      settings: join(root, 'settings.json'),
      registryKey: `Software\\mcp-proxy-test-${randomUUID()}`,
    }
    onTestFinished(async () => {
      try {
        await uninstallWindowsUri(spec, 5000, new AbortController().signal)
      } finally {
        await rm(root, { recursive: true, force: true })
      }
    })
    const filename = await installWindowsUri(spec, helper, 5000, new AbortController().signal)
    expect(await readFile(filename)).toEqual(await readFile(helper))
    const activationPath = mode === 'short' ? shortPath(filename) : filename
    await expect(
      promisify(execFile)(activationPath, [`mcp-proxy://associate/${'b'.repeat(42)}`], {
        timeout: 5000,
        windowsHide: true,
      }),
    ).rejects.toMatchObject({ code: 1 })
    const trace = await readFile(
      join(dirname(filename), basename(filename, '.exe') + '.activation.log'),
      'utf8',
    )
    expect(trace).toContain('uri-path-length-invalid')
    expect(trace).toContain('activation-invalid')
    expect(trace).not.toContain('b'.repeat(42))
    const replacement = Buffer.concat([await readFile(helper), Buffer.from('updated-build')])
    await writeFile(helper, replacement)
    const nextName = `mcp-proxy-${createHash('sha256').update(replacement).digest('hex').slice(0, 12)}.exe`
    const receiptFile = join(root, 'mcp-proxy-os', 'launcher.json')
    const receipt = JSON.parse(await readFile(receiptFile, 'utf8')) as Record<string, unknown>
    // A crash after committing metadata leaves the registered command on the predecessor.
    await writeFile(join(root, 'mcp-proxy-os', nextName), replacement)
    await writeFile(
      receiptFile,
      JSON.stringify({
        ...receipt,
        currentHelper: nextName,
        previousLauncher: filename.split(/[\\/]/u).at(-1),
      }),
    )
    const successor = await installWindowsUri(spec, helper, 5000, new AbortController().signal)
    expect(successor).toBe(join(root, 'mcp-proxy-os', nextName))
    expect(await installWindowsUri(spec, helper, 5000, new AbortController().signal)).toBe(
      successor,
    )
    // A crash between predecessor deletion and receipt publication must remain recoverable.
    const retiredReceipt = JSON.parse(await readFile(receiptFile, 'utf8')) as Record<
      string,
      unknown
    >
    await writeFile(
      receiptFile,
      JSON.stringify({ ...retiredReceipt, previousLauncher: basename(filename) }),
    )
    expect(await installWindowsUri(spec, helper, 5000, new AbortController().signal)).toBe(
      successor,
    )
    const userFile = join(root, 'mcp-proxy-os', 'keep-user.txt')
    await writeFile(userFile, 'keep')
    await uninstallWindowsUri(spec, 5000, new AbortController().signal)
    expect(await readFile(userFile, 'utf8')).toBe('keep')
    await expect(readFile(filename)).rejects.toMatchObject({ code: 'ENOENT' })
    await expect(readFile(successor)).rejects.toMatchObject({ code: 'ENOENT' })
    const installed = await installWindowsUri(spec, helper, 5000, new AbortController().signal)
    await promisify(execFile)(installed, ['--unregister'], { timeout: 5000, windowsHide: true })
    const removal = JSON.parse(await readFile(receiptFile, 'utf8')) as Record<string, unknown>
    await writeFile(receiptFile, JSON.stringify({ ...removal, phase: 'unregistered' }))
    await unlink(installed)
    await uninstallWindowsUri(spec, 5000, new AbortController().signal)
    await expect(readFile(receiptFile)).rejects.toMatchObject({ code: 'ENOENT' })
  },
)

it.skipIf(process.platform !== 'win32')(
  'registers and removes only its owned URI key in an isolated registry namespace',
  { timeout: 15000 },
  async () => {
    const root = await mkdtemp(join(tmpdir(), 'mcp-proxy-registry-'))
    const executable = await copyHostHelper(root)
    const owner = 'a'.repeat(64)
    const metadata = {
      version: 1,
      node: process.execPath,
      associateArgs: '--version',
      home: root,
      registryKey: `Software\\mcp-proxy-test-${randomUUID()}`,
      owner,
      installTimeoutMs: 5000,
    }
    const save = async (value: string) =>
      writeFile(join(root, 'launcher.json'), JSON.stringify({ ...metadata, owner: value }))
    onTestFinished(async () => {
      try {
        await save(owner)
        await promisify(execFile)(executable, ['--unregister'], {
          timeout: 5000,
          windowsHide: true,
        })
      } finally {
        await rm(root, { recursive: true, force: true })
      }
    })
    await writeFile(join(root, 'launcher.json'), JSON.stringify({ ...metadata, version: 2 }))
    await expect(
      promisify(execFile)(executable, ['--register'], { timeout: 5000, windowsHide: true }),
    ).rejects.toMatchObject({ code: 1 })
    await save(owner)
    await promisify(execFile)(executable, ['--register'], { timeout: 5000, windowsHide: true })
    const commandKey = `HKCU\\${metadata.registryKey}\\shell\\open\\command`
    const setCommand = (value: string) =>
      promisify(execFile)(
        'reg.exe',
        ['add', commandKey, '/ve', '/t', 'REG_SZ', '/d', value, '/f'],
        { windowsHide: true },
      )
    try {
      await setCommand('"C:\\unrelated.exe" "%1"')
      await expect(
        promisify(execFile)(executable, ['--register'], { timeout: 5000, windowsHide: true }),
      ).rejects.toMatchObject({ code: 2 })
      await expect(
        promisify(execFile)(executable, ['--unregister'], { timeout: 5000, windowsHide: true }),
      ).rejects.toMatchObject({ code: 2 })
    } finally {
      await setCommand(`"${await realpath(executable)}" "%1"`)
    }
    await save('b'.repeat(64))
    await expect(
      promisify(execFile)(executable, ['--register'], { timeout: 5000, windowsHide: true }),
    ).rejects.toMatchObject({ code: 2 })
    await expect(
      promisify(execFile)(executable, ['--unregister'], { timeout: 5000, windowsHide: true }),
    ).rejects.toMatchObject({ code: 2 })
    await save(owner)
    await promisify(execFile)(executable, ['--unregister'], { timeout: 5000, windowsHide: true })
  },
)
