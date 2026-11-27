import { matchesPackageOwner } from '../init/owner.mjs'
/** Publish a bounded native build directory per target. */
import {
  mkdir,
  lstat,
  writeFile,
  readFile,
  realpath,
  readdir,
  rename,
  rm,
  link,
} from 'node:fs/promises'
import { join, relative, dirname } from 'node:path'
import { withFileLock } from '@deepseek-ai/dsh-atomic-write'
import { prepareBuildDirectory } from '../init/directory.mjs'
import { developmentPaths } from '../init/profile.mjs'
import { appTargets } from './targets.mjs'

function validTargetOwner(marker, target, packageRoot) {
  return marker?.target === target && matchesPackageOwner(marker.root, packageRoot)
}

/** Reuse identical immutable files between manual resources and packaged products. */
async function reuseResourceFiles(current, other) {
  for (const directory of [current, other]) {
    try {
      if ((await realpath(directory)) !== directory) return
    } catch (error) {
      if (error.code === 'ENOENT') return
      throw error
    }
  }
  for (const item of await readdir(current, { withFileTypes: true })) {
    const path = join(current, item.name),
      previous = join(other, item.name)
    if (item.isDirectory()) {
      await reuseResourceFiles(path, previous)
      continue
    }
    if (!item.isFile()) continue
    try {
      if (
        !(await lstat(previous)).isFile() ||
        !(await readFile(path)).equals(await readFile(previous))
      )
        continue
      await link(previous, path + '.link')
    } catch (error) {
      if (['ENOENT', 'ENOTSUP', 'EPERM', 'EXDEV', 'EMLINK', 'EACCES'].includes(error.code)) continue
      throw error
    }
    await rename(path + '.link', path)
  }
}
/** Build privately, then replace only the generated slot for this environment and target. */
export async function withTargetStage(root, target, development, prepare, kind = 'product') {
  if (!Object.hasOwn(appTargets, target.id)) throw new Error('Unknown native target')
  const parent = development ? developmentPaths(root).root : await prepareBuildDirectory(root)
  const published = join(parent, target.id)
  const prepared = join(parent, 'prepared', target.id)
  const resourcesOnly = kind === 'prepared'
  const stage = resourcesOnly
    ? prepared
    : kind === 'unbundled'
      ? join(parent, 'unbundled', target.id)
      : published

  if ((await realpath(parent)) !== join(await realpath(root), relative(root, parent)))
    throw new Error('Linked native environment')
  await mkdir(dirname(stage), { recursive: true })
  if (
    (await realpath(dirname(stage))) !== join(await realpath(root), relative(root, dirname(stage)))
  )
    throw new Error('Linked native target parent')
  const temporary = join(dirname(stage), '.pending-' + target.id)
  return withFileLock(temporary, async () => {
    await mkdir(temporary, { mode: 0o700 })
    try {
      const result = await prepare(temporary, stage)
      await withFileLock(published, async () => {
        const destination = resourcesOnly ? join(stage, 'distribution/resources') : stage
        const source = resourcesOnly ? join(temporary, 'distribution/resources') : temporary
        const previous = destination + '.previous'
        const signature = JSON.stringify({ target: target.id, root: await realpath(root) })
        // The marker lives beside the target so a directory swap cannot replace its owner.
        const marker = stage + '.owner.json'
        try {
          const stat = await lstat(marker)
          if (
            !stat.isFile() ||
            stat.isSymbolicLink() ||
            !validTargetOwner(
              JSON.parse(await readFile(marker, 'utf8')),
              target.id,
              await realpath(root),
            )
          )
            throw new Error('Foreign target directory')
        } catch (error) {
          if (error.code !== 'ENOENT') throw error
          for (const existing of [stage, stage + '.previous']) {
            try {
              await lstat(existing)
            } catch (cause) {
              if (cause.code === 'ENOENT') continue
              throw cause
            }
            throw new Error('Unowned target directory')
          }
          await writeFile(marker, signature, { flag: 'wx' })
        }
        await mkdir(dirname(destination), { recursive: true })
        if (
          (await realpath(dirname(destination))) !==
          join(await realpath(root), relative(root, dirname(destination)))
        )
          throw new Error('Linked target directory')
        const exists = async (path) =>
          lstat(path).then(
            (stat) => {
              if (!stat.isDirectory() || stat.isSymbolicLink())
                throw new Error('Invalid generated target directory')
              return true
            },
            (error) => {
              if (error.code === 'ENOENT') return false
              throw error
            },
          )
        if (await exists(previous)) {
          if (await exists(destination)) await rm(previous, { recursive: true })
          else await rename(previous, destination)
        }
        if (development)
          await reuseResourceFiles(
            join(temporary, 'distribution/resources'),
            join(resourcesOnly ? published : prepared, 'distribution/resources'),
          )
        const hadPrevious = await exists(destination)
        if (hadPrevious) await rename(destination, previous)
        try {
          await rename(source, destination)
          try {
            if (result.publish) await result.publish()
          } catch (error) {
            await rename(destination, source)
            throw error
          }
        } catch (error) {
          if (hadPrevious) await rename(previous, destination)
          throw error
        }
        if (hadPrevious) await rm(previous, { recursive: true })
      })
      return result
    } finally {
      await rm(temporary, { recursive: true, force: true })
    }
  })
}
