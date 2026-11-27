import { isEnvironmentOwner } from './owner.mjs'
import { lstat, mkdir, readdir, readFile, realpath, writeFile } from 'node:fs/promises'
import { join } from 'node:path'

export async function prepareBuildDirectory(root) {
  const local = join(root, '.local')
  const directory = join(local, 'build')
  for (const path of [local, directory]) {
    await mkdir(path, { recursive: true, mode: 0o700 })
    const stat = await lstat(path)
    if (!stat.isDirectory() || stat.isSymbolicLink()) throw new Error('Linked local environment')
  }
  const marker = join(directory, 'owner.json')
  const packageRoot = await realpath(root)
  const entries = await readdir(directory)
  if (!entries.includes('owner.json')) {
    if (entries.length) throw new Error('Build environment is not owned by this checkout')
    await writeFile(marker, JSON.stringify({ version: 1, repository: packageRoot }), {
      flag: 'wx',
      mode: 0o600,
    })
  }
  const stat = await lstat(marker)
  if (
    !stat.isFile() ||
    stat.isSymbolicLink() ||
    !isEnvironmentOwner(JSON.parse(await readFile(marker, 'utf8')), packageRoot)
  )
    throw new Error('Build environment belongs to another checkout')
  return directory
}
