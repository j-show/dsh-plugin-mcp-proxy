import { isEnvironmentOwner } from './owner.mjs'
/** Project-owned development state; never uses a consumer checkout or user profile. */
import {
  access,
  lstat,
  mkdir,
  readFile,
  readdir,
  realpath,
  symlink,
  writeFile,
} from 'node:fs/promises'
import { constants, existsSync } from 'node:fs'
import { createRequire, findPackageJSON } from 'node:module'
import { dirname, join, resolve, win32 } from 'node:path'
import { pathToFileURL } from 'node:url'
import { promisify } from 'node:util'
import { execFile } from 'node:child_process'
import { generateDevelopmentTls } from './tls.mjs'
const DEVELOPMENT_ORIGIN = 'https://localhost:3443'
const execute = promisify(execFile)
/** Avoid GNU/MSYS namesakes on PATH when applying Windows directory permissions. */
function windowsExecutable(name) {
  const root = process.env.SystemRoot ?? process.env.windir
  if (!root || !win32.isAbsolute(root)) throw new Error('Windows system directory unavailable')
  const directory =
    process.arch === 'ia32' && process.env.PROCESSOR_ARCHITEW6432 ? 'Sysnative' : 'System32'
  return win32.join(root, directory, name + '.exe')
}
/** All generated absolute paths derive from this checkout, never committed machine paths. */
export function developmentPaths(project) {
  const base = resolve(project, '.local/dev'),
    root = existsSync(join(base, 'tauri/owner.json')) ? join(base, 'tauri') : base
  return {
    root,
    home: join(root, 'server-home'),
    localHome: join(root, 'client-home'),
    tls: join(base, 'tls'),
    workspace: join(root, 'workspace'),
    localAppData: join(root, 'local-app-data'),
    logs: join(root, 'logs'),
    settings: join(root, 'settings.json'),
    presets: join(root, 'connection-presets.json'),
  }
}
/** Verify the initialized checkout before consuming its private state. */
export async function checkDevelopmentDirectory(project, paths) {
  const base = resolve(project, '.local/dev')
  const packageRoot = await realpath(project)
  for (const path of [
    dirname(base),
    base,
    paths.root,
    paths.workspace,
    paths.localAppData,
    paths.home,
    paths.localHome,
    paths.tls,
    join(paths.root, 'os-home'),
  ]) {
    const stat = await lstat(path).catch((error) => {
      if (error.code === 'ENOENT')
        throw new Error('Missing development environment. Run pnpm init:local dev.')
      throw error
    })
    if (!stat.isDirectory() || stat.isSymbolicLink())
      throw new Error('Invalid development directory')
  }
  for (const path of new Set([base, paths.root])) {
    const marker = join(path, 'owner.json')
    if (
      !(await lstat(marker)).isFile() ||
      !isEnvironmentOwner(JSON.parse(await readFile(marker, 'utf8')), packageRoot)
    )
      throw new Error('Development directory is not owned by this checkout')
  }
  for (const path of [
    paths.presets,
    paths.settings,
    join(paths.tls, 'ca.pem'),
    join(paths.tls, 'server.pfx'),
  ])
    if (!(await lstat(path)).isFile()) throw new Error('Invalid development file')
}
async function regularDirectory(path) {
  await mkdir(path, { recursive: true })
  const stat = await lstat(path)
  if (!stat.isDirectory() || stat.isSymbolicLink())
    throw new Error('Development paths must not be symbolic links')
}
async function createFile(path, contents) {
  try {
    await writeFile(path, contents, { flag: 'wx', mode: 0o600 })
  } catch (error) {
    if (!(error instanceof Error) || !('code' in error) || error.code !== 'EEXIST') throw error
    const stat = await lstat(path)
    if (!stat.isFile() || stat.isSymbolicLink())
      throw new Error('Development file must be a regular file')
  }
}
async function exists(path) {
  try {
    await access(path, constants.F_OK)
    return true
  } catch (error) {
    if (error instanceof Error && 'code' in error && error.code === 'ENOENT') return false
    throw error
  }
}
/** Claim an empty development directory, preserving all existing settings on retries. */
export async function initializeDevelopment(
  project,
  generateTls = generateDevelopmentTls,
  protect = true,
) {
  const p = developmentPaths(project)
  await regularDirectory(join(resolve(project), '.local'))
  const base = resolve(project, '.local/dev')
  await regularDirectory(base)
  await regularDirectory(p.root)
  const marker = join(p.root, 'owner.json')
  const packageRoot = await realpath(project)
  if (p.root !== base) {
    const parentMarker = join(base, 'owner.json')
    if (
      !(await lstat(parentMarker)).isFile() ||
      !isEnvironmentOwner(JSON.parse(await readFile(parentMarker, 'utf8')), packageRoot)
    )
      throw new Error('Development directory is not owned by this checkout')
  }
  if (!(await exists(marker)) && (await readdir(p.root)).length !== 0)
    throw new Error('Development directory is not owned by this checkout')
  await createFile(marker, JSON.stringify({ version: 1, repository: packageRoot }))
  if (!isEnvironmentOwner(JSON.parse(await readFile(marker, 'utf8')), packageRoot))
    throw new Error('Development directory is not owned by this checkout')
  if (protect && process.platform === 'win32') {
    const { stdout } = await execute(windowsExecutable('whoami'), ['/user', '/fo', 'csv', '/nh'], {
      windowsHide: true,
    })
    const sid = /S-1-[\d-]+/.exec(stdout)?.[0]
    if (!sid) throw new Error('Unable to protect private development state')
    await execute(
      windowsExecutable('icacls'),
      [p.root, '/inheritance:r', '/grant:r', `*${sid}:(OI)(CI)F`, '*S-1-5-18:(OI)(CI)F'],
      { windowsHide: true },
    )
  }
  for (const directory of [p.home, p.localHome, p.tls, p.workspace, p.localAppData, p.logs])
    await regularDirectory(directory)
  await regularDirectory(join(p.root, 'os-home'))
  const ca = await exists(join(p.tls, 'ca.pem'))
  const key = await exists(join(p.tls, 'server.pfx'))
  if (ca !== key)
    throw new Error(
      'Incomplete development TLS; retain diagnostics and explicitly replace the tls directory',
    )
  if (!ca) await generateTls(p.tls)
  for (const file of ['ca.pem', 'server.pfx']) {
    const stat = await lstat(join(p.tls, file))
    if (!stat.isFile() || stat.isSymbolicLink())
      throw new Error('Development TLS must use regular files')
  }
  await createFile(
    p.settings,
    JSON.stringify(
      {
        version: 2,
        directory: p.workspace,
        identityFile: join(p.root, 'identity.yaml'),
        servers: [],
        services: [
          {
            service: 'files',
            transport: 'stdio',
            command: process.execPath,
            args: [join(resolve(project), 'tests/local/fixtures/files.mjs')],
            cwd: p.workspace,
            roots: [p.workspace],
            env: {},
          },
        ],
      },
      null,
      2,
    ) + '\n',
  )
  await createFile(
    p.presets,
    JSON.stringify(
      [{ origin: DEVELOPMENT_ORIGIN, certificate: await readFile(join(p.tls, 'ca.pem'), 'utf8') }],
      null,
      2,
    ) + '\n',
  )
  await createFile(
    join(p.home, '.env'),
    '# Personal model keys may be added here. Never commit this file.\n',
  )
  await createFile(join(p.home, 'cordis.patch.yml'), '[]\n')
  await createFile(join(p.localHome, 'cordis.patch.yml'), '[]\n')
  return p
}
/** Public app-boot owns profile construction; project-local junctions expose this checkout's packages. */
export async function initializeDevelopmentProfiles(project, p) {
  const { initProfile } = await import('@deepseek-ai/dsh-app-boot')
  const profiles = [
    {
      home: p.home,
      name: 'web',
      bundles: ['@deepseek-ai/dsh-base', '@deepseek-ai/dsh-web-app', '@jshow/dsh-plugin-mcp-proxy'],
      package: '@jshow/dsh-plugin-mcp-proxy',
    },
  ]
  for (const profile of profiles) {
    const directory = join(profile.home, 'profiles', profile.name)
    await regularDirectory(join(profile.home, 'profiles'))
    await regularDirectory(directory)
    initProfile(directory, profile.bundles)
    const filename = join(directory, 'package.json')
    for (const file of ['package.json', 'cordis.patch.yml', 'pnpm-workspace.yaml']) {
      const stat = await lstat(join(directory, file))
      if (!stat.isFile() || stat.isSymbolicLink())
        throw new Error('Development profile files must be regular files')
    }
    const manifest = JSON.parse(await readFile(filename, 'utf8'))
    if (!manifest.dsh?.profile?.bundles?.includes(profile.package))
      throw new Error(
        'Existing development profile is missing its local bundle; inspect before changing it',
      )
    if (!manifest.dependencies?.[profile.package]) {
      await writeFile(
        filename,
        JSON.stringify(
          { ...manifest, dependencies: { ...manifest.dependencies, [profile.package]: '0.1.0' } },
          null,
          2,
        ) + '\n',
      )
    }
    const metadata = findPackageJSON(profile.package, pathToFileURL(join(project, 'package.json')))
    if (!metadata) throw new Error('Missing development plugin dependency: ' + profile.package)
    const target = await realpath(dirname(metadata))
    const [dependencies] = createRequire(filename).resolve.paths(profile.package)
    const link = join(dependencies, profile.package)
    await regularDirectory(dependencies)
    await regularDirectory(dirname(link))
    if (await exists(link)) {
      if ((await realpath(link)) !== target)
        throw new Error('Development profile package points to another checkout')
    } else await symlink(target, link, process.platform === 'win32' ? 'junction' : 'dir')
  }
}
