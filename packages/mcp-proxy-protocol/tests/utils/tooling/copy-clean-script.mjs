/** Copy only the package clean entry into a test-owned package. */
import { copyFile, mkdir } from 'node:fs/promises'
import { join } from 'node:path'
export async function copyCleanScript(directory) {
  await mkdir(join(directory, 'scripts'), { recursive: true })
  await copyFile(
    new URL('../../../scripts/clean.mjs', import.meta.url),
    join(directory, 'scripts/clean.mjs'),
  )
}
