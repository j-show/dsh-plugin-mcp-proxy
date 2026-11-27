/** Build a plain read-only DMG without Finder layout or an externally mounted staging volume. */
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { cp, mkdir, rm, symlink } from 'node:fs/promises'
import { join, dirname } from 'node:path'
export async function createMacDiskImage(application, destination, stage) {
  const input = join(stage, 'disk-image')
  await mkdir(input, { mode: 0o700 })
  try {
    await cp(application, join(input, 'mcp-proxy.app'), { recursive: true, verbatimSymlinks: true })
    await symlink('/Applications', join(input, 'Applications'))
    await mkdir(dirname(destination), { recursive: true })
    const args = [
      'create',
      '-verbose',
      '-ov',
      '-volname',
      'mcp-proxy',
      '-fs',
      'HFS+',
      '-format',
      'UDZO',
      '-srcfolder',
      input,
      destination,
    ]
    await promisify(execFile)('hdiutil', args, { timeout: 300000, maxBuffer: 1048576 })
  } finally {
    await rm(input, { recursive: true, force: true })
  }
}
