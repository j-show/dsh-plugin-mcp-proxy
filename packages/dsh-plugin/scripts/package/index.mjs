import { withToolProcesses } from '../process/index.mjs'
/** Pack a delivery workspace with all internal source already bundled. */
import { mkdir, readFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { parseArgs } from 'node:util'
import { packageInstaller } from './installer.mjs'
import { runMcpBuildCommand } from '../command/index.mjs'
import { pnpmInvocation } from '../command/pnpm.mjs'
import { tarballFiles } from './archive-members.mjs'
import config from './config.json' with { type: 'json' }
export async function packageMcpPlugin(root, output) {
  return withToolProcesses(root, async () => {
    const manifest = JSON.parse(await readFile(join(root, 'package.json'), 'utf8'))
    await mkdir(output, { recursive: true })
    const invocation = pnpmInvocation([
      '--config.verify-deps-before-run=false',
      '--dir',
      root,
      'pack',
      '--pack-destination',
      output,
    ])
    await runMcpBuildCommand(invocation.command, invocation.args, root)
    const archive = join(
        output,
        manifest.name.replace('@', '').replace('/', '-') + '-' + manifest.version + '.tgz',
      ),
      members = tarballFiles(archive)
    validateMcpPluginMembers(members)
    return archive
  })
}
if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const root = resolve(import.meta.dirname, '../..'),
    { positionals } = parseArgs({ allowPositionals: true, options: {} })
  if (positionals.length !== 0)
    throw new Error('Use pnpm build:package without positional arguments')
  const build = pnpmInvocation(['--dir', root, 'run', 'build'])
  await runMcpBuildCommand(build.command, build.args, root)
  const output = join(root, config.output),
    archive = await packageMcpPlugin(root, output)
  await packageInstaller(root, output)
  process.stdout.write(`DSH plugin: ${archive}\n`)
}
export function validateMcpPluginMembers(members) {
  if (members.some((member) => !member.startsWith('package/') || member.split('/').includes('..')))
    throw new Error('MCP archive contains a path outside its package')
  for (const file of config.requiredFiles)
    if (!members.includes('package/' + file))
      throw new Error('Bundled entry or license missing: ' + file)
  // Reject nested current delivery packages.
  if (
    members.some((member) =>
      member.split('/').some((part) => part === '@jshow' || part === 'jshow-mcp-proxy'),
    )
  )
    throw new Error('Internal package leaked into archive')
}
