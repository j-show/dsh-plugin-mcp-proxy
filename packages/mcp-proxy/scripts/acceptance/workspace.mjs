import { withFileLock } from '@deepseek-ai/dsh-atomic-write'
import { lstat, mkdir, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import { join } from 'node:path'

async function localDirectory(project, name) {
  const local = join(project, '.local')
  const root = join(local, name)
  for (const path of [local, root]) {
    await mkdir(path, { recursive: true, mode: 0o700 })
    if (!(await lstat(path)).isDirectory()) throw new Error('Linked acceptance parent: ' + path)
  }
  return root
}

export function prepareReports(project) {
  return localDirectory(project, 'reports')
}

/** Unit-test callers exclusively create their slot and remove it in their existing finally block. */
export async function createTestDirectory(project, name) {
  if (!/^test-[a-z0-9-]+$/.test(name)) throw new Error('Invalid test directory name')
  const directory = join(await localDirectory(project, 'acceptance'), name)
  await mkdir(directory, { mode: 0o700 })
  return directory
}

/** Hold the suite lock through setup, execution and cleanup. Only reset a verified prior run. */
export async function withAcceptanceWorkspace(project, suite, run, { keepOnError = false } = {}) {
  if (
    ![
      'browser',
      'installer',
      'product',
      'native-host',
      'rust-storage',
      'rust-proof',
      'rust-credentials',
    ].includes(suite)
  )
    throw new Error('Unknown acceptance suite')
  const parent = await localDirectory(project, 'acceptance')
  const directory = join(parent, suite)
  const packageRoot = await realpath(project)
  const canonical = join(packageRoot, '.local/acceptance', suite)
  const marker = join(directory, 'owner.json')
  const owner = JSON.stringify({ project: packageRoot, suite })
  async function removeOwned() {
    if (
      (await realpath(directory)) !== canonical ||
      !(await lstat(directory)).isDirectory() ||
      !(await lstat(marker)).isFile() ||
      (await readFile(marker, 'utf8')) !== owner
    )
      throw new Error('Acceptance workspace owner mismatch: ' + directory)
    await rm(directory, { recursive: true, maxRetries: 3 })
  }
  return withFileLock(
    directory,
    async () => {
      try {
        await mkdir(directory, { mode: 0o700 })
      } catch (error) {
        if (error.code !== 'EEXIST') throw error
        // External integration can still depend on files in a failed run.
        const protectedEntries =
          suite === 'installer'
            ? ['installed', 'mount']
            : suite === 'browser'
              ? ['cleanup-required']
              : []
        for (const name of protectedEntries) {
          const stat = await lstat(join(directory, name)).catch((error) => {
            if (error.code !== 'ENOENT') throw error
          })
          if (stat)
            throw new Error('Resolve the previous ' + suite + ' state before retrying: ' + name)
        }
        await removeOwned()
        await mkdir(directory, { mode: 0o700 })
      }
      await writeFile(marker, owner, { flag: 'wx', mode: 0o600 })
      let passed = false
      try {
        const result = await run(directory)
        passed = true
        return result
      } finally {
        if (passed || !keepOnError) await removeOwned()
      }
    },
    { waitMs: 0 },
  )
}
