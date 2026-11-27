/** Remove this package's generated outputs; preserve source, native caches and development state. */
import { lstat, rm } from 'node:fs/promises'
import { resolve } from 'node:path'
import { cleanToolProcesses } from './process/index.mjs'
const directory = resolve(import.meta.dirname, '..')
await cleanToolProcesses(directory)
for (const name of ['lib', 'dist']) {
  const target = resolve(directory, name)
  const info = await lstat(target).catch((error) => {
    if (error.code === 'ENOENT') return
    throw error
  })
  if (info?.isSymbolicLink()) throw new Error(`Refusing linked output directory: ${name}`)
  await rm(target, { recursive: true, force: true })
}
