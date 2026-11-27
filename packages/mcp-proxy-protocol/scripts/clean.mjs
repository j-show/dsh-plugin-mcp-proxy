/** Remove this package's generated outputs; preserve source, native caches and development state. */
import { lstat, rm } from 'node:fs/promises'
import { resolve } from 'node:path'
const directory = resolve(import.meta.dirname, '..')
for (const name of ['dist']) {
  const target = resolve(directory, name)
  const info = await lstat(target).catch((error) => {
    if (error.code === 'ENOENT') return
    throw error
  })
  if (info?.isSymbolicLink()) throw new Error(`Refusing linked output directory: ${name}`)
  await rm(target, { recursive: true, force: true })
}
