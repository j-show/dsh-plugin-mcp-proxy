/** Install the release through DSH, applying its explicitly versioned compatibility patch at the installation root. */
import { access, readFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { dirname, join, resolve } from 'node:path'
import { parseArgs } from 'node:util'
import { execa } from 'execa'
import { stageSessionPatch } from './compatibility.mjs'
import config from './config.json' with { type: 'json' }
const { values } = parseArgs({
  options: {
    'dsh-root': { type: 'string' },
    'dsh-cli': { type: 'string' },
    archive: { type: 'string' },
    profile: { type: 'string', default: 'web' },
  },
})
const root = resolve(values['dsh-root'] ?? process.cwd())
const manifestFile = join(root, 'package.json')
await access(manifestFile)
const require = createRequire(manifestFile)
const profile = values.profile
if (!profile || !/^[A-Za-z0-9_-]+$/.test(profile)) throw new Error('Invalid DSH profile name')
const ownDirectory = import.meta.dirname
const release = JSON.parse(await readFile(join(ownDirectory, 'release.json'), 'utf8'))
if (typeof release.archive !== 'string' || !/^[A-Za-z0-9_.-]+\.tgz$/.test(release.archive))
  throw new Error('Invalid plugin release metadata')
const archive = resolve(values.archive ?? join(ownDirectory, release.archive))
await access(archive)
const explicitCli = values['dsh-cli'] && resolve(root, values['dsh-cli'])
const anchor = explicitCli
  ? join(dirname(dirname(explicitCli)), 'package.json')
  : require.resolve('@deepseek-ai/dsh/package.json')
const dsh = JSON.parse(await readFile(anchor, 'utf8'))
if (dsh.name !== '@deepseek-ai/dsh' || dsh.version !== config.version)
  throw new Error(`This release supports DSH ${config.version} only`)
const cli = explicitCli || join(dirname(anchor), dsh.bin.dsh)
async function compatible() {
  const code = `import{createRequire}from'node:module';import{readFileSync}from'node:fs';import{pathToFileURL}from'node:url';const r=createRequire(${JSON.stringify(anchor)});const p=JSON.parse(readFileSync(r.resolve('@deepseek-ai/dsh-session/package.json'),'utf8'));if(p.version!==${JSON.stringify(config.version)})throw new Error('Unsupported installed session version');const m=await import(pathToFileURL(r.resolve('@deepseek-ai/dsh-session')).href);if(${JSON.stringify(config.sessionEvents)}.every(x=>m.KNOWN_SESSION_EVENT_TYPES.has(x))){process.stdout.write('compatible')}else{process.stdout.write('needs-patch');process.exitCode=2}`
  const child = await execa(process.execPath, ['--input-type=module', '--eval', code], {
    cwd: root,
    reject: false,
  })
  if (child.exitCode === 0 && child.stdout === 'compatible') return true
  if (child.exitCode === 2 && child.stdout === 'needs-patch') return false
  throw new Error('Unable to verify the installed DSH session runtime')
}
if (!(await compatible())) {
  await stageSessionPatch(root, ownDirectory)
  await execa('pnpm', ['install', '--config.verify-deps-before-run=false'], {
    cwd: root,
    stdio: 'inherit',
    preferLocal: true,
  })
  if (!(await compatible()))
    throw new Error('DSH session compatibility verification failed after installation')
}
await execa(
  process.execPath,
  [cli, 'plugin', '--profile', profile, 'add', archive, '--config.verify-deps-before-run=false'],
  { cwd: root, stdio: 'inherit' },
)
process.stdout.write(`Installed mcp-proxy into DSH profile ${profile}\n`)
