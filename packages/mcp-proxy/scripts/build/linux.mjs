/** Linux x86-64 Debian packaging. */
import { isEntry, runPlatform } from './package.mjs'

export const linux = {
  os: 'linux',
  executable: 'mcp-proxy',
  installerEnding: () => '_amd64.deb',
}
if (isEntry(import.meta.url)) await runPlatform(linux)
