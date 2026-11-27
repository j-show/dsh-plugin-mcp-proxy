/** Prepare the Tauri development environment while preserving private state. */
import { resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { execa } from 'execa'
import { initializeDevelopment, initializeDevelopmentProfiles } from './profile.mjs'
import { withToolProcesses } from '../process/index.mjs'
import { generateLocalResources } from './resources.mjs'

export async function main(args = process.argv.slice(2)) {
  if (args.length > 1 || (args.length === 1 && args[0] !== 'dev'))
    throw new Error('Usage: pnpm init:local [dev]. For host packaging, run pnpm build.')
  const supported = /^v22\.(\d+)\./.exec(process.version)
  if (!supported || Number(supported[1]) < 19) throw new Error('MCP builds require Node 22.19+')
  const project = resolve(import.meta.dirname, '../..')

  await execa('pnpm', ['install', '--prefer-offline'], { cwd: project, stdio: 'inherit' })
  const paths = await initializeDevelopment(project)
  await initializeDevelopmentProfiles(project, paths)
  await withToolProcesses(project, () => generateLocalResources(project))
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main()
