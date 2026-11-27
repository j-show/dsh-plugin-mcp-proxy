/** Select a private build runtime without changing the developer's global Node installation. */
import { access, lstat, mkdir, rm } from 'node:fs/promises'
import { withFileLock } from '@deepseek-ai/dsh-atomic-write'
import { delimiter, dirname, join } from 'node:path'
import lock from './build-runtime-lock.json' with { type: 'json' }
import { downloadPrimaryRuntimeAsset } from './download-runtime.mjs'
import { runMcpBuildCommand } from './run-mcp-build-command.mjs'
export function targetRuntimeDownload(platform, arch) {
  const key = `${platform === 'win32' ? 'win' : platform}-${arch}`
  const target = lock.targets[key]
  if (!target) throw new Error(`Unsupported Node runtime target: ${platform}/${arch}`)
  return {
    version: lock.nodeVersion,
    archive: target.nodeArchive,
    sha256: target.nodeSha256,
    url: `https://nodejs.org/dist/v${lock.nodeVersion}/node-v${lock.nodeVersion}-${target.nodeArchive}`,
  }
}
/**
 * Select the locked Node 22 runtime when the host is outside the supported Node 22 range.
 * @param platform - Build host platform.
 * @param version - Build host version including its v prefix.
 * @returns A locked download, or undefined when the current runtime is supported.
 */
export function mcpBuildRuntimeDownload(platform, version, arch = process.arch) {
  const match = /^v22\.(\d+)\./.exec(version)
  if (match && Number(match[1]) >= 19) return undefined
  return targetRuntimeDownload(platform, arch)
}
/**
 * Propagate the private executable to pnpm and nested Node commands.
 * @param executable - Selected Node filename.
 * @param environment - Inherited environment, retained unchanged.
 * @returns A child environment with one PATH entry and matching Node metadata.
 */
export function mcpBuildEnvironment(executable, environment) {
  const pathKey = Object.keys(environment).find((key) => key.toLowerCase() === 'path')
  const entries = Object.entries(environment).filter(([key]) => key.toLowerCase() !== 'path')
  return {
    ...Object.fromEntries(entries),
    PATH: dirname(executable) + delimiter + (pathKey ? (environment[pathKey] ?? '') : ''),
    NODE: executable,
    npm_node_execpath: executable,
  }
}
/** Extract the verified build runtime into an exclusive slot for the lifetime of this CLI. */
export async function relaunchBuildRuntime(repository) {
  const download = mcpBuildRuntimeDownload(process.platform, process.version)
  if (!download) return false
  const cache = join(repository, 'packages/mcp-proxy/.local/mcp-build-node')
  for (const parent of [dirname(cache), cache]) {
    await mkdir(parent, { recursive: true, mode: 0o700 })
    if (!(await lstat(parent)).isDirectory()) throw new Error('Linked build runtime cache')
  }
  process.stdout.write(
    `Preparing isolated build Node ${download.version} (host ${process.version})\n`,
  )
  const archive = await downloadPrimaryRuntimeAsset(download.url, download.sha256, cache)
  const directory = join(cache, 'runtime-root-' + download.sha256)
  return withFileLock(directory, async () => {
    await mkdir(directory, { mode: 0o700 })
    try {
      await runMcpBuildCommand('tar', ['-xf', archive, '-C', directory], repository)
      const runtime = join(
        directory,
        `node-v${download.version}-${download.archive.replace(/\.(zip|tar\.gz|tar\.xz)$/, '')}`,
      )
      await access(join(runtime, 'LICENSE'))
      const executable = join(runtime, process.platform === 'win32' ? 'node.exe' : 'bin/node')
      await runMcpBuildCommand(
        executable,
        ['-e', `if(process.versions.node !== ${JSON.stringify(download.version)}) process.exit(1)`],
        repository,
      )
      await runMcpBuildCommand(
        executable,
        process.argv.slice(1),
        repository,
        mcpBuildEnvironment(executable, process.env),
      )
      return true
    } finally {
      await rm(directory, { recursive: true, force: true, maxRetries: 3 })
    }
  })
}
