/** Launch the fixed repository-local DSH profile; compilation remains a separate task. */
import { createRequire } from 'node:module'
import { dirname, join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { once } from 'node:events'
import defaultConfig from './config.json' with { type: 'json' }
import { directory, missing, readDevelopmentEnvironment } from './profile.mjs'
import { createDevelopmentProxy } from './proxy.mjs'

export async function main(config = defaultConfig) {
  if (process.argv.length > 2)
    throw new Error(
      'dev:dsh accepts no arguments; edit scripts/dev-dsh/config.json or the private profile instead',
    )
  const home = resolve(directory, config.home)
  const pfx = await readDevelopmentEnvironment(home)
  for (const file of config.outputs) {
    if (await missing(join(directory, 'dist', file)))
      throw new Error('Plugin outputs are missing. Run pnpm build or pnpm dev first.')
  }
  const origin = new URL(config.origin)
  const proxy = createDevelopmentProxy(pfx, config.upstreamPort)
  proxy.server.listen(Number(origin.port), config.listenHost)
  await once(proxy.server, 'listening')
  for (const name of Object.keys(process.env)) {
    if (name.startsWith('DSH_') || name.startsWith('MCP_PROXY_')) delete process.env[name]
  }
  process.env.DSH_HOME = home
  process.env.MCP_PROXY_ORIGIN = config.origin
  const require = createRequire(import.meta.url)
  const cli = join(dirname(require.resolve('@deepseek-ai/dsh/package.json')), 'lib/bin.js')
  process.argv = [
    process.execPath,
    cli,
    '--profile',
    config.profile,
    '--host',
    config.listenHost,
    '--port',
    String(config.upstreamPort),
    '--no-open',
    '--trusted-host',
    origin.host,
  ]
  process.stdout.write(`DSH development: ${config.origin}\nHome: ${home}\n`)
  process.on('message', (message) => {
    if (message === 'mcp-development-stop') process.emit('SIGINT')
  })
  process.channel?.unref()
  try {
    const { runCli } = await import(pathToFileURL(cli).href)
    await runCli()
  } catch (error) {
    await proxy.close()
    throw error
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main()
