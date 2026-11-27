/** Copy a package script into a test-owned tree, preserving its grouped path. */
import { copyFile, mkdir } from 'node:fs/promises'
import { dirname } from 'node:path'

export async function copyScript(source, destination) {
  await mkdir(dirname(destination), { recursive: true })
  await copyFile(source, destination)
}
