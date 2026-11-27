/** Copy the real process tools into a test-owned package without starting them. */
import { copyFile, mkdir } from 'node:fs/promises'
import { join } from 'node:path'

export async function copyProcessTools(directory) {
  await mkdir(join(directory, 'scripts/process'), { recursive: true })
  for (const name of ['index.mjs', 'identity.mjs', 'register.mjs'])
    await copyFile(
      new URL('../../../scripts/process/' + name, import.meta.url),
      join(directory, 'scripts/process', name),
    )
  await copyFile(
    new URL('../../../scripts/clean.mjs', import.meta.url),
    join(directory, 'scripts/clean.mjs'),
  )
}
