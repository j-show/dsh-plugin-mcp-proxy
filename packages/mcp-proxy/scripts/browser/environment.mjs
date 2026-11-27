/** Owned real DSH Web fixture for headed browser acceptance. Logs remain private. */
import { spawn, execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { mkdir, readFile, copyFile, writeFile } from 'node:fs/promises'
import { createHash } from 'node:crypto'
import { createServer } from 'node:net'
import { once } from 'node:events'
import { dirname, isAbsolute, join, relative, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { findPackageJSON } from 'node:module'
import { packageBin } from '../command/bin.mjs'
import { generateDevelopmentTls } from '../init/tls.mjs'
import { createDevelopmentProxy } from './proxy.mjs'
import { eventually } from './cdp.mjs'
const execute = promisify(execFile)
export function isolatedEnvironment(home, localData) {
  return {
    ...Object.fromEntries(
      Object.entries(process.env).filter(
        ([name]) =>
          !/^DSH_|^MCP_PROXY_|^ELECTRON_|API_KEY|TOKEN|SECRET|PASSWORD|CREDENTIAL/i.test(name),
      ),
    ),
    DSH_HOME: home,
    LOCALAPPDATA: localData,
    npm_config_registry: 'https://registry.npmjs.org/',
  }
}
export function alive(pid) {
  try {
    process.kill(pid, 0)
    return true
  } catch (error) {
    if (error instanceof Error && 'code' in error && error.code === 'ESRCH') return false
    throw error
  }
}
async function port() {
  const server = createServer()
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const address = server.address()
  if (!address || typeof address === 'string') throw new Error('No loopback port')
  await new Promise((resolve) => server.close(() => resolve()))
  return address.port
}
async function frameworkVersions(packageRoot, home, cli) {
  const entries = []
  const within = (parent, child) => {
    const path = relative(parent, child)
    return path === '' || (!path.startsWith('..') && !isAbsolute(path))
  }
  for (const [anchor, file] of [
    ['profile', join(home, 'profiles/web/package.json')],
    ['cli', cli],
  ]) {
    for (const name of [
      '@deepseek-ai/dsh',
      '@deepseek-ai/cordis',
      '@deepseek-ai/dsh-app-boot',
      '@deepseek-ai/dsh-client-modules',
      '@deepseek-ai/dsh-client-locale',
      '@deepseek-ai/dsh-client-ui-slots',
      '@deepseek-ai/dsh-client-ui-renderer',
      '@jshow/dsh-plugin-mcp-proxy',
    ]) {
      const before = entries.length
      try {
        const metadata = findPackageJSON(name, pathToFileURL(file))
        if (!metadata) throw new Error('Missing package metadata')
        const bytes = await readFile(metadata)
        const value = JSON.parse(bytes.toString('utf8'))
        if (value.name !== name || !/^[A-Za-z0-9.+-]{1,100}$/.test(value.version))
          throw new Error('Invalid package metadata')
        const directory = dirname(metadata)
        entries.push({
          name,
          version: value.version,
          anchor,
          source: within(home, directory)
            ? 'fixture'
            : within(packageRoot, directory)
              ? 'repository'
              : 'external',
          packageSha256: createHash('sha256').update(bytes).digest('hex'),
        })
      } catch {
        /* Missing resolvers are evidence; do not substitute a presumed version. */
      }
      if (entries.length === before)
        entries.push({
          name,
          version: 'unresolved',
          anchor,
          source: 'unresolved',
          packageSha256: '',
        })
    }
  }
  return entries
}
export async function bindServerArtifact(packageRoot, directory, releaseFile) {
  let source = join(packageRoot, '.local/browser-plugin.tgz')
  if (releaseFile !== undefined) {
    const receipt = resolve(packageRoot, releaseFile)
    const release = JSON.parse(await readFile(receipt, 'utf8'))
    if (
      release?.format !== 1 ||
      typeof release.archive !== 'string' ||
      !/^[A-Za-z0-9_-][A-Za-z0-9_.-]*\.tgz$/.test(release.archive)
    )
      throw new Error('Invalid plugin release metadata')
    source = join(dirname(receipt), release.archive)
  }
  const archive = join(resolve(directory), 'server-plugin.tgz')
  const sha256 = createHash('sha256')
    .update(await readFile(source))
    .digest('hex')
  await copyFile(source, archive)
  if (
    createHash('sha256')
      .update(await readFile(archive))
      .digest('hex') !== sha256
  )
    throw new Error('Server artifact changed during binding')
  return { archive, sha256 }
}
export async function startBrowserWeb(packageRoot, directory, bound) {
  const state = resolve(directory)
  const home = join(state, 'server-home'),
    tls = join(state, 'tls'),
    workspace = join(state, 'server-workspace')
  for (const dir of [home, tls, workspace]) await mkdir(dir, { recursive: true })
  await generateDevelopmentTls(tls)
  const emptyNpm = join(state, 'public.npmrc')
  await writeFile(emptyNpm, 'registry=https://registry.npmjs.org/\n')
  const temp = join(state, 'server-temp'),
    roaming = join(state, 'server-roaming')
  for (const path of [temp, roaming]) await mkdir(path, { recursive: true })
  const env = {
    ...isolatedEnvironment(home, join(state, 'server-app-data')),
    APPDATA: roaming,
    TEMP: temp,
    TMP: temp,
    npm_config_cache: join(state, 'npm-cache'),
    npm_config_userconfig: emptyNpm,
  }
  const artifact = bound ?? (await bindServerArtifact(packageRoot, state))
  const archive = artifact.archive,
    pluginSha256 = artifact.sha256
  if (
    createHash('sha256')
      .update(await readFile(archive))
      .digest('hex') !== pluginSha256
  )
    throw new Error('Bound server artifact hash mismatch')
  const cli = packageBin('@deepseek-ai/dsh', 'dsh')
  await execute(
    process.execPath,
    [cli, 'plugin', '--profile', 'web', 'add', archive, '--config.verify-deps-before-run=false'],
    { cwd: workspace, env, timeout: 180000, windowsHide: true, maxBuffer: 4194304 },
  ).catch(async (error) => {
    await writeFile(
      join(state, 'server-install.log'),
      String(error.stdout ?? '') + String(error.stderr ?? ''),
    )
    throw new Error('Private DSH profile installation failed')
  })
  const backend = await port()
  const requests = []
  const proxy = createDevelopmentProxy(
    await readFile(join(tls, 'server.pfx')),
    backend,
    (entry) => {
      if (requests.length < 256) requests.push(entry)
    },
  )
  proxy.server.listen(0, '127.0.0.1')
  await once(proxy.server, 'listening')
  const address = proxy.server.address()
  if (!address || typeof address === 'string') throw new Error('No TLS port')
  const origin = `https://localhost:${address.port}`
  let output = ''
  const child = spawn(
    process.execPath,
    [
      '--import',
      new URL('./signals.mjs', import.meta.url).href,
      cli,
      '--profile',
      'web',
      '--host',
      '127.0.0.1',
      '--port',
      String(backend),
      '--no-open',
      '--trusted-host',
      `localhost:${address.port}`,
    ],
    {
      cwd: workspace,
      env: { ...env, MCP_PROXY_ORIGIN: origin },
      stdio: ['ignore', 'pipe', 'pipe', 'ipc'],
      windowsHide: true,
    },
  )
  const exit = once(child, 'exit')
  void exit.catch(() => {})
  child.stdout?.on('data', (bytes) => {
    output += String(bytes)
  })
  child.stderr?.on('data', (bytes) => {
    output += String(bytes)
  })
  const stop = async () => {
    if (child.connected) child.send('mcp-development-stop')
    try {
      await eventually(
        async () => child.exitCode !== null || child.signalCode !== null,
        'owned DSH shutdown',
        15000,
      )
      await exit
    } finally {
      await proxy.close()
      await writeFile(join(state, 'server.log'), output)
    }
  }
  try {
    const token = await eventually(
      async () => {
        if (child.exitCode !== null) throw new Error('Isolated DSH exited before Web readiness')
        return /http:\/\/127\.0\.0\.1:\d+\/\?token=([^\s]+)/.exec(output)?.[1]
      },
      'DSH Web startup',
      90000,
    )
    return {
      origin,
      bootstrap: `${origin}/?token=${token}`,
      caFile: join(tls, 'ca.pem'),
      pluginSha256,
      frameworks: await frameworkVersions(packageRoot, home, cli),
      diagnostics: () => [...requests],
      stop,
    }
  } catch (error) {
    await stop()
    throw error
  }
}
