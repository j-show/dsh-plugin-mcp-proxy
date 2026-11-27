/** Build-tool ownership records. Only explicit clean terminates these processes. */
import { mkdir, writeFile, rename, readFile, readdir, lstat, rm } from 'node:fs/promises'
import { unlinkSync } from 'node:fs'
import { resolve, join, isAbsolute, relative, sep } from 'node:path'
import { randomUUID } from 'node:crypto'
import { setTimeout as delay } from 'node:timers/promises'
import { processLease } from './identity.mjs'
import { AsyncLocalStorage } from 'node:async_hooks'
const contexts = new AsyncLocalStorage()
const ownRecords = new Set()
process.once('exit', () => {
  for (const file of ownRecords) {
    try {
      unlinkSync(file)
    } catch {
      /* clean removes stale records after abnormal termination */
    }
  }
})
function normalizeScope(directory) {
  const value = resolve(directory)
  return process.platform === 'win32' ? value.toLowerCase() : value
}
const packageRoot = normalizeScope(resolve(import.meta.dirname, '../..'))
function isPackageScope(directory) {
  const path = relative(packageRoot, directory)
  return path !== '..' && !path.startsWith('..' + sep) && !isAbsolute(path)
}
function inherited() {
  try {
    const values = JSON.parse(process.env.MCP_PROXY_TOOL_PACKAGES ?? '[]')
    if (!Array.isArray(values) || values.some((p) => typeof p !== 'string')) throw new Error()
    return values
  } catch {
    throw new Error('Invalid build-tool scope environment')
  }
}
async function save(pid, packages, stillOwned = () => true) {
  if (!packages.length || !stillOwned()) return []
  if (packages.some((p) => !isPackageScope(p))) throw new Error('Tool scope outside package')
  const lease = await processLease(pid)
  if (!lease) return []
  const identity = lease.identity
  lease.close()
  if (!stillOwned()) return []
  const files = [],
    name = randomUUID() + '.json'
  try {
    for (const owner of packages) {
      const local = join(owner, '.local')
      await mkdir(local, { recursive: true, mode: 0o700 })
      if ((await lstat(local)).isSymbolicLink()) throw new Error('Refusing linked tool state')
      const directory = join(local, 'tool-processes')
      await mkdir(directory, { recursive: true, mode: 0o700 })
      if ((await lstat(directory)).isSymbolicLink())
        throw new Error('Refusing linked tool registry')
      const file = join(directory, name),
        temporary = file + '.tmp'
      try {
        await writeFile(temporary, JSON.stringify({ version: 2, pid, identity, packages }), {
          flag: 'wx',
          mode: 0o600,
        })
        await rename(temporary, file)
        files.push(file)
      } finally {
        await rm(temporary, { force: true })
      }
    }
    return files
  } catch (error) {
    await Promise.all(files.map((file) => rm(file, { force: true })))
    throw error
  }
}
/** Process metadata follows only active tooling scopes; it never changes the caller's environment. */
export function toolEnvironment(
  base = process.env,
  packages = contexts.getStore()?.MCP_PROXY_TOOL_PACKAGES,
) {
  if (packages === undefined) return base
  const preload = new URL('./register.mjs', import.meta.url).href
  const options = (base.NODE_OPTIONS ?? '').includes(preload)
    ? base.NODE_OPTIONS
    : [base.NODE_OPTIONS, `--import=${preload}`].filter(Boolean).join(' ')
  return {
    ...base,
    MCP_PROXY_TOOL_PACKAGES: packages,
    MCP_PROXY_TOOL_BASE_OPTIONS: base.MCP_PROXY_TOOL_BASE_OPTIONS ?? base.NODE_OPTIONS ?? '',
    NODE_OPTIONS: options,
  }
}
export async function withToolProcesses(directories, action, parentEnvironment) {
  const [major, minor] = process.versions.node.split('.').map(Number)
  if (major !== 22 || minor < 19) throw new Error('Use Node 22.x >=22.19 for package tooling')
  const local = (Array.isArray(directories) ? directories : [directories]).map(normalizeScope)
  const base = parentEnvironment ?? contexts.getStore() ?? process.env
  let parent = []
  try {
    parent = JSON.parse(base.MCP_PROXY_TOOL_PACKAGES ?? '[]')
  } catch {
    throw new Error('Invalid tool scopes')
  }
  const packages = [...new Set([...parent.filter(isPackageScope), ...local])]
  const files = await save(process.pid, packages)
  for (const file of files) ownRecords.add(file)
  try {
    return await contexts.run(
      { ...base, MCP_PROXY_TOOL_PACKAGES: JSON.stringify(packages) },
      action,
    )
  } finally {
    for (const file of files) {
      ownRecords.delete(file)
      await rm(file, { force: true })
    }
  }
}
export async function registerInheritedTool() {
  const packages = inherited().filter(isPackageScope)
  if (!packages.length) return
  const files = await save(process.pid, packages)
  for (const file of files) ownRecords.add(file)
}
/** Track a native child (Cargo/tar/etc.) too, without injecting code into that executable. */
export async function registerToolChild(child) {
  const packages = JSON.parse(toolEnvironment().MCP_PROXY_TOOL_PACKAGES ?? '[]')
  if (!packages.length || !child.pid) return () => {}
  const files = await save(
    child.pid,
    packages,
    () => child.exitCode === null && child.signalCode === null,
  )
  return async () => {
    await Promise.all(files.map((file) => rm(file, { force: true })))
  }
}
export async function cleanToolProcesses(directory) {
  if (contexts.getStore() || inherited().length)
    throw new Error('Run clean as a separate command outside the active build task')
  const packageDirectory = normalizeScope(directory)
  if (!isPackageScope(packageDirectory)) throw new Error('Tool scope outside package')
  const local = await lstat(join(packageDirectory, '.local')).catch((error) => {
    if (error.code === 'ENOENT') return
    throw error
  })
  if (!local) return { stopped: 0 }
  if (!local.isDirectory() || local.isSymbolicLink()) throw new Error('Refusing linked tool state')
  const registry = join(packageDirectory, '.local/tool-processes')
  const registryInfo = await lstat(registry).catch((error) => {
    if (error.code === 'ENOENT') return
    throw error
  })
  if (!registryInfo) return { stopped: 0 }
  if (!registryInfo.isDirectory() || registryInfo.isSymbolicLink())
    throw new Error('Refusing linked tool registry')
  let stopped = 0,
    empty = 0
  for (let pass = 0; pass < 40; pass++) {
    const entries = await readdir(registry).catch((error) => {
      if (error.code === 'ENOENT') return []
      throw error
    })
    let matched = 0
    for (const name of entries.filter((n) => /^[\da-f-]+\.json$/.test(n))) {
      const file = join(registry, name)
      let record
      try {
        if ((await lstat(file)).isSymbolicLink()) throw new Error('Refusing linked tool record')
        record = JSON.parse(await readFile(file, 'utf8'))
      } catch (error) {
        if (error.code === 'ENOENT') continue
        throw error
      }
      if (
        record.version !== 2 ||
        !Array.isArray(record.packages) ||
        !Number.isSafeInteger(record.pid) ||
        !record.identity ||
        typeof record.identity.started !== 'string' ||
        typeof record.identity.image !== 'string' ||
        record.packages.some((p) => typeof p !== 'string')
      )
        throw new Error('Invalid tool ownership record')
      if (
        !record.packages.some((p) => normalizeScope(p) === packageDirectory) ||
        record.pid === process.pid
      )
        continue
      matched++
      const lease = await processLease(record.pid)
      try {
        if (lease && JSON.stringify(lease.identity) === JSON.stringify(record.identity)) {
          await lease.stop()
          stopped++
        }
      } finally {
        lease?.close()
      }
      await rm(file, { force: true })
    }
    empty = matched ? 0 : empty + 1
    if (empty === 10) return { stopped }
    await delay(100)
  }
  throw new Error('Build tools are still starting; outputs were not removed')
}
