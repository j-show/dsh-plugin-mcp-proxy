/** macOS application bundle and read-only DMG packaging. */
import { dirname, join } from 'node:path'
import { createMacDiskImage } from '../package/mac-disk-image.mjs'
import { isEntry, runPlatform } from './package.mjs'

export const mac = {
  os: 'darwin',
  executable: 'mcp-proxy',
  bundledBinary: (output) => join(output, 'bundle/macos/mcp-proxy.app/Contents/MacOS/mcp-proxy'),
  installerEnding: (target) => (target.arch === 'arm64' ? '_aarch64.dmg' : '_x64.dmg'),
  async createInstaller(binary, bundles, version, ending, stage) {
    await createMacDiskImage(
      dirname(dirname(dirname(binary))),
      join(bundles, `mcp-proxy_${version}${ending}`),
      stage,
    )
  },
}
if (isEntry(import.meta.url)) await runPlatform(mac)
