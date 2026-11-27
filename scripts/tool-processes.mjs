/** Register root verification children under inherited package scopes. */
import { mkdir, writeFile, rename, lstat, rm } from 'node:fs/promises'
import { resolve, join, dirname, basename } from 'node:path'
import { randomUUID } from 'node:crypto'
import { processIdentity } from './tool-process-identity.mjs'
function normalizeScope(directory) {
  const value = resolve(directory)
  return process.platform === 'win32' ? value.toLowerCase() : value
}
function scopeRoot(directory) {
  const value = normalizeScope(directory)
  if (basename(dirname(value)).toLowerCase() !== 'packages')
    throw new Error('Tool scope must be a workspace package')
  return resolve(value, '../..')
}
async function save(pid, packages, stillOwned) {
  if (!packages.length || !stillOwned()) return []
  const root = scopeRoot(packages[0])
  if (packages.some((p) => scopeRoot(p) !== root)) throw new Error('Mixed repository tool scopes')
  const identity = await processIdentity(pid)
  if (!identity || !stillOwned()) return []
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
/** Track a native child (Cargo/tar/etc.) too, without injecting code into that executable. */
export async function registerToolChild(child) {
  const packages = JSON.parse(process.env.MCP_PROXY_TOOL_PACKAGES ?? '[]')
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
