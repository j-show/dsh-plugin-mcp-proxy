/** Windows NSIS packaging and target-specific URI helper. */
import { rename } from 'node:fs/promises'
import { join } from 'node:path'
import { compileWindowsUriHelper, WINDOWS_URI_BUILD_TIMEOUT_MS } from './native-builder.mjs'
import { isEntry, runPlatform } from './package.mjs'

export const windows = {
  os: 'win32',
  executable: 'mcp-proxy.exe',
  installerEnding: (target) => (target.arch === 'ia32' ? '_x86-setup.exe' : '_x64-setup.exe'),
  async prepareResources(resources, target, development) {
    const helper = await compileWindowsUriHelper(
      resources,
      WINDOWS_URI_BUILD_TIMEOUT_MS,
      target.triple,
      development,
    )
    await rename(helper, join(resources, 'mcp-proxy-uri.exe'))
  },
}
if (isEntry(import.meta.url)) await runPlatform(windows)
