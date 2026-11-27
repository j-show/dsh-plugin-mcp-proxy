/** Bind each Tauri installer, application executable and runtime to the same successful build. */
import { createHash, randomUUID } from 'node:crypto'
import { copyFile, lstat, mkdir, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { basename, dirname, join, relative, resolve, sep } from 'node:path'
import { withFileLock } from '@deepseek-ai/dsh-atomic-write'
import { appTargets } from '../build/targets.mjs'
const releaseDirectory = 'release'
const digest = (value) => createHash('sha256').update(value).digest('hex')
const local = (root, path) => relative(root, path).split(sep).join('/')
async function safePath(root, path) {
  let current = resolve(root)
  for (const part of path.split('/')) {
    // oxlint-disable-next-line no-control-regex -- Reject control characters in untrusted URI or installation paths.
    if (!part || part === '.' || part === '..' || /[\\:\x00-\x1f]/.test(part))
      throw new Error('Invalid product build path')
    current = join(current, part)
    if ((await lstat(current)).isSymbolicLink()) throw new Error('Linked product build path')
  }
  return current
}
async function replaceFrom(source, destination) {
  const pending = destination + '.' + randomUUID() + '.pending'
  try {
    await copyFile(source, pending)
    await rename(pending, destination)
  } catch (error) {
    await rm(pending, { force: true })
    throw error
  }
}
/** A lock cleanup error after commit cannot roll the private target back on its own. */
async function withPublicationLock(latest, publish) {
  let committed = false
  try {
    await withFileLock(latest, async () => {
      await publish()
      committed = true
    })
  } catch (error) {
    if (!committed) throw error
    process.emitWarning(
      `Release committed. Inspect the writer lock at ${latest}.lock: ${error.message}`,
    )
  }
}
export async function writeProductBuild(
  root,
  published,
  runtime,
  executable = join(runtime, 'mcp-proxy.exe'),
  target = 'win-64',
  installer = join(dirname(runtime), 'installer', basename(published)),
) {
  const buildId = local(join(root, '.local'), dirname(runtime))
  const manifest = await safePath(root, local(root, join(runtime, 'resources/mcp-runtime.json')))
  const value = {
    version: 2,
    target,
    buildId,
    executable: local(root, executable),
    runtime: local(root, runtime),
    installer: local(root, installer),
    publishedInstaller: local(root, published),
    executableSha256: digest(await readFile(await safePath(root, local(root, executable)))),
    installerSha256: digest(await readFile(await safePath(root, local(root, installer)))),
    manifestSha256: digest(await readFile(manifest)),
  }
  validate(value, releaseDirectory)
  const release = await safePath(root, releaseDirectory)
  const targetDirectory = await safePath(root, `${releaseDirectory}/${target}`)
  const latest = join(release, 'product-build.json')
  const receipt = JSON.stringify(value, null, 2) + '\n'
  await withPublicationLock(latest, async () => {
    const work = join(await safePath(root, '.local'), 'release-publication')
    await mkdir(work, { mode: 0o700 })
    const committed = []
    let retainBackups = false
    try {
      const record = join(work, 'receipt')
      await writeFile(record, receipt)
      for (const [name, source, file] of [
        ['installer', installer, published],
        ['target', record, join(targetDirectory, 'product-build.json')],
        ['latest', record, latest],
      ]) {
        let backup
        try {
          if (!(await lstat(file)).isFile()) throw new Error('Invalid release destination: ' + file)
          backup = join(work, name + '.previous')
          await copyFile(file, backup)
        } catch (error) {
          if (error.code !== 'ENOENT') throw error
          backup = undefined
        }
        await replaceFrom(source, file)
        committed.push({ file, backup })
      }
    } catch (error) {
      const failures = []
      for (const { file, backup } of committed.reverse()) {
        try {
          if (backup) await replaceFrom(backup, file)
          else await rm(file, { force: true })
        } catch (cause) {
          failures.push(cause)
        }
      }
      if (failures.length) {
        retainBackups = true
        throw new AggregateError(
          [error, ...failures],
          'Release rollback incomplete. Inspect ' + work,
        )
      }
      throw error
    } finally {
      // Cleanup after a successful commit must not trigger a rollback of the private target.
      if (!retainBackups)
        await rm(work, { recursive: true, force: true, maxRetries: 3 }).catch((error) =>
          process.emitWarning(error),
        )
    }
  })
}
function validate(value, directory) {
  const target = appTargets[value.target]
  const base = `.local/${value.buildId}`
  const binary = target?.platform === 'win32' ? 'mcp-proxy.exe' : 'mcp-proxy'
  if (
    value.version !== 2 ||
    !target ||
    (value.buildId !== `build/${target.id}` &&
      !new RegExp(`^build-${target.id}-[A-Za-z0-9_-]+$`).test(value.buildId)) ||
    value.runtime !== `${base}/distribution` ||
    value.executable !== `${base}/distribution/${binary}` ||
    !value.installer.startsWith(base + '/installer/') ||
    value.installer.slice((base + '/installer/').length).includes('/') ||
    value.publishedInstaller !== `${directory}/${target.id}/${basename(value.installer)}` ||
    ![value.executableSha256, value.installerSha256, value.manifestSha256].every(
      (hash) => typeof hash === 'string' && /^[a-f0-9]{64}$/.test(hash),
    )
  )
    throw new Error('Invalid product build path or hash')
}
export async function readProductBuild(root, target) {
  if (target && !appTargets[target]) throw new Error('Invalid product build target')
  const record = target ? `${target}/product-build.json` : 'product-build.json'
  let directory = releaseDirectory
  let value
  try {
    const file = await safePath(root, `${directory}/${record}`).catch((error) => {
      if (error.code !== 'ENOENT') throw error
      directory = 'release/mcp-proxy'
      return safePath(root, `${directory}/${record}`)
    })
    value = JSON.parse(await readFile(file, 'utf8'))
  } catch (error) {
    throw new Error('Cannot read product build record; run the platform build.', { cause: error })
  }
  // Older v2 receipts store the runtime paths relative to the workspace.
  for (const field of ['runtime', 'installer', 'executable']) {
    if (typeof value[field] === 'string' && value[field].startsWith('packages/mcp-proxy/.local/'))
      value[field] = value[field].slice('packages/mcp-proxy/'.length)
  }
  validate(value, directory)
  if (target && value.target !== target) throw new Error('Product build target mismatch')
  const executable = await safePath(root, value.executable),
    runtime = await safePath(root, value.runtime)
  const installer = await safePath(root, value.installer),
    published = await safePath(root, value.publishedInstaller)
  if (
    digest(await readFile(executable)) !== value.executableSha256 ||
    digest(await readFile(installer)) !== value.installerSha256 ||
    digest(await readFile(published)) !== value.installerSha256 ||
    digest(await readFile(await safePath(root, value.runtime + '/resources/mcp-runtime.json'))) !==
      value.manifestSha256
  )
    throw new Error('Product build hash mismatch')
  return { ...value, executable, runtime, installer, publishedInstaller: published }
}
