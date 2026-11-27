import { withFileLock } from '@deepseek-ai/dsh-atomic-write'
import { lstat, mkdir, readdir, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import { join } from 'node:path'

async function ensureDirectory(path) {
  await mkdir(path, { recursive: true, mode: 0o700 })
  if (!(await lstat(path)).isDirectory())
    throw new Error('Refusing linked acceptance path: ' + path)
}

/** Keep one fresh, exclusively owned workspace per acceptance suite. */
export function acceptanceWorkspace(project, suite) {
  if (!['installer', 'startup'].includes(suite)) throw new Error('Unknown acceptance suite')
  const local = join(project, '.local')
  const root = join(local, 'acceptance')
  const dir = join(root, suite)
  async function run(test) {
    await ensureDirectory(local)
    await ensureDirectory(root)
    return withFileLock(
      dir,
      async () => {
        await ensureDirectory(dir)
        const marker = join(dir, 'owner.json')
        const owner = JSON.stringify({ package: await realpath(project), suite })
        const entries = await readdir(dir)
        if (!entries.length) {
          await writeFile(marker, owner, { flag: 'wx', mode: 0o600 })
        } else {
          if (
            !entries.includes('owner.json') ||
            !(await lstat(marker)).isFile() ||
            (await readFile(marker, 'utf8')) !== owner
          )
            throw new Error('Acceptance workspace owner mismatch: ' + dir)
          await rm(join(dir, 'result.json'), { force: true })
          for (const entry of entries) {
            if (entry !== 'owner.json' && entry !== 'result.json')
              await rm(join(dir, entry), { recursive: true, force: true, maxRetries: 3 })
          }
        }
        return test()
      },
      { waitMs: 0 },
    )
  }
  return { dir, run }
}
