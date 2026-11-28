/** Build-only Rust Windows URI entry; never registers or launches it. */
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { copyFile, mkdir } from 'node:fs/promises'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { nativeSourceDigest } from './native-source.mjs'
const builds = new Map()
export const WINDOWS_URI_BUILD_TIMEOUT_MS = 10 * 60_000
/** Compile and copy the GUI-subsystem helper for the explicitly selected Windows target. */
export async function compileWindowsUriHelper(
  destination,
  timeoutMs,
  target = process.arch === 'ia32' ? 'i686-pc-windows-msvc' : 'x86_64-pc-windows-msvc',
  development = true,
) {
  if (
    process.platform !== 'win32' ||
    !['i686-pc-windows-msvc', 'x86_64-pc-windows-msvc'].includes(target) ||
    !Number.isSafeInteger(timeoutMs) ||
    timeoutMs < 1 ||
    timeoutMs > 2147483647
  ) {
    throw new Error('Invalid Windows URI helper build request')
  }
  const codeDigest = await nativeSourceDigest(fileURLToPath(new URL('../../', import.meta.url)))
  const key = `${target}:${development ? 'debug' : 'release'}:${codeDigest}`
  let build = builds.get(key)
  if (!build) {
    build = (async () => {
      const project = fileURLToPath(new URL('../../src-tauri/', import.meta.url))
      await promisify(execFile)('rustup', ['target', 'add', target], {
        timeout: timeoutMs,
        windowsHide: true,
      })
      await promisify(execFile)(
        'cargo',
        [
          'build',
          '--locked',
          '--no-default-features',
          '--manifest-path',
          join(project, 'Cargo.toml'),
          '--bin',
          'mcp-proxy-uri',
          '--target',
          target,
          ...(development ? [] : ['--release']),
        ],
        {
          timeout: timeoutMs,
          windowsHide: true,
          maxBuffer: 4194304,
          env: { ...process.env, MCP_PROXY_NATIVE_CODE_SHA256: codeDigest },
        },
      )
      return join(project, 'target', target, development ? 'debug' : 'release', 'mcp-proxy-uri.exe')
    })()
    builds.set(key, build)
    void build.catch(() => {
      builds.delete(key)
    })
  }
  const source = await build
  await mkdir(destination, { recursive: true })
  const filename = join(destination, 'mcp-proxy.exe')
  await copyFile(source, filename)
  return filename
}
