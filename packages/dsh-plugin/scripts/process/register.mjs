/** Plain Node metadata preload for native tool CLIs; no cancellation handling. */
import { realpath } from 'node:fs/promises'
import { resolve } from 'node:path'
const same = (a, b) =>
  process.platform === 'win32' ? a.toLowerCase() === b.toLowerCase() : a === b
const entry = process.argv[1]
  ? (await realpath(process.argv[1]).catch(() => process.argv[1])).replaceAll('\\', '/')
  : ''
const eligible =
  /\/(?:vite\/bin\/vite\.js|typescript\/bin\/tsc|pnpm\/bin\/pnpm\.[cm]?js|@tauri-apps\/cli\/tauri\.js)$/.test(
    entry,
  )
if (!eligible) {
  if (process.env.MCP_PROXY_TOOL_PACKAGES) {
    if (process.env.MCP_PROXY_TOOL_BASE_OPTIONS)
      process.env.NODE_OPTIONS = process.env.MCP_PROXY_TOOL_BASE_OPTIONS
    else delete process.env.NODE_OPTIONS
    delete process.env.MCP_PROXY_TOOL_PACKAGES
    delete process.env.MCP_PROXY_TOOL_BASE_OPTIONS
  }
} else {
  if (!process.env.MCP_PROXY_TOOL_PACKAGES) {
    const owner = resolve(import.meta.dirname, '../..')
    if (same(process.cwd(), owner)) process.env.MCP_PROXY_TOOL_PACKAGES = JSON.stringify([owner])
  }
  if (process.env.MCP_PROXY_TOOL_PACKAGES) {
    const { registerInheritedTool, toolEnvironment } = await import('./index.mjs')
    Object.assign(process.env, toolEnvironment(process.env, process.env.MCP_PROXY_TOOL_PACKAGES))
    await registerInheritedTool()
  }
}
