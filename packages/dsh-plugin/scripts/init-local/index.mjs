/** Prepare named local DSH environments without replacing user configuration. */
import { mkdir, lstat, readFile, readdir, realpath, writeFile } from 'node:fs/promises'
import { dirname, join, resolve, relative, isAbsolute } from 'node:path'
import { pathToFileURL } from 'node:url'
import { execa } from 'execa'
import { initializeDshDevelopment, developmentTls } from '../dev-dsh/profile.mjs'
import development from '../dev-dsh/config.json' with { type: 'json' }

const project = resolve(import.meta.dirname, '../..')
const templates = join(import.meta.dirname, 'templates')

export function environmentNames(args) {
  const names = ['dev', 'build']
  if (args.length === 0) return names
  if (args.length !== 1 || !names.includes(args[0]))
    throw new Error('Usage: pnpm init:local [dev|build]')
  return args
}

async function seed(filename, contents) {
  try {
    await writeFile(filename, contents, { flag: 'wx', mode: 0o600 })
  } catch (error) {
    if (error.code !== 'EEXIST') throw error
  }
  const info = await lstat(filename)
  if (!info.isFile() || info.isSymbolicLink()) throw new Error('Expected a regular local file')
}

/** Update required dependency versions, preserving all other manifest fields. */
export async function updateDependencies(filename, required) {
  const previous = await readFile(filename, 'utf8')
  const manifest = JSON.parse(previous)
  const dependencies = { ...manifest.dependencies, ...required }
  if (JSON.stringify(dependencies) !== JSON.stringify(manifest.dependencies))
    await writeFile(filename, JSON.stringify({ ...manifest, dependencies }, null, 2) + '\n')
}

async function directory(path) {
  await mkdir(path, { recursive: true, mode: 0o700 })
  const info = await lstat(path)
  if (!info.isDirectory() || info.isSymbolicLink())
    throw new Error('Refusing linked local directory')
}

async function initializeEnvironment(name, developmentSettings) {
  if (name === 'dev') {
    await directory(dirname(resolve(project, developmentSettings.home)))
    await execa('pnpm', ['install', '--prefer-offline'], { cwd: project, stdio: 'inherit' })
    const home = resolve(project, developmentSettings.home)
    await initializeDshDevelopment(home, true)
    await developmentTls(home)
    console.log(`Development environment ready: ${relative(project, home)}`)
    return
  }

  const root = join(project, '.local', name)
  await directory(root)
  const marker = join(root, 'owner.json')
  const owner = JSON.stringify({ package: await realpath(project), environment: name })
  const entries = await readdir(root)
  if (!entries.includes('owner.json') && entries.length)
    throw new Error('Local build environment is not owned by this checkout')
  await seed(marker, owner)
  if ((await readFile(marker, 'utf8')) !== owner)
    throw new Error('Local environment owner mismatch')

  const dsh = join(root, 'dsh')
  const home = join(root, 'home')
  for (const path of [dsh, home, join(dsh, 'patches'), join(root, 'temp')]) await directory(path)
  for (const filename of ['package.json', 'pnpm-workspace.yaml'])
    await seed(join(dsh, filename), await readFile(join(templates, filename)))
  await seed(
    join(dsh, 'patches/dsh-win32-process.patch'),
    await readFile(join(project, 'compat/dsh-win32-process-0.1.6-alpha.2.patch')),
  )
  const required = JSON.parse(await readFile(join(templates, 'package.json'), 'utf8'))
  await updateDependencies(join(dsh, 'package.json'), required.dependencies)
  const env = Object.fromEntries(
    Object.entries(process.env).filter(
      ([key]) =>
        !/^(DSH_|MCP_PROXY_|NODE_OPTIONS|NODE_PATH|npm_config_|NPM_CONFIG_)|TOKEN|PASSWORD|SECRET|API_KEY|CREDENTIAL/i.test(
          key,
        ),
    ),
  )
  Object.assign(env, {
    DSH_HOME: home,
    HOME: home,
    USERPROFILE: home,
    APPDATA: join(root, 'appdata'),
    LOCALAPPDATA: join(root, 'localdata'),
    TEMP: join(root, 'temp'),
    TMP: join(root, 'temp'),
    XDG_CONFIG_HOME: join(root, 'config'),
    XDG_CACHE_HOME: join(root, 'cache'),
    npm_config_userconfig: join(root, 'public.npmrc'),
  })
  await seed(env.npm_config_userconfig, 'registry=https://registry.npmjs.org/\n')
  const run = async (command, commandArgs, label) => {
    const result = await execa(command, commandArgs, {
      cwd: dsh,
      env,
      extendEnv: false,
      reject: false,
      timeout: 450000,
      windowsHide: true,
    })
    await writeFile(join(root, label + '.log'), result.stdout + '\n' + result.stderr)
    if (result.exitCode !== 0)
      throw new Error(`Local initialization failed; inspect .local/build/${label}.log`)
  }
  await run('pnpm', ['install', '--prefer-offline'], 'install')
  const resolver = `const{createRequire}=require('node:module');const{dirname,join}=require('node:path');const r=createRequire(process.argv[1]);const p=r.resolve('@deepseek-ai/dsh/package.json');console.log(join(dirname(p),r(p).bin.dsh))`
  const cli = (
    await execa(process.execPath, ['--eval', resolver, join(dsh, 'package.json')], {
      cwd: dsh,
      env,
      extendEnv: false,
    })
  ).stdout.trim()
  const cliPath = relative(dsh, await realpath(cli))
  if (cliPath.startsWith('..') || isAbsolute(cliPath))
    throw new Error('DSH resolved outside the local environment')
  await run(process.execPath, [cli, '--profile', 'web', '--dump-config'], 'profile')
  await seed(join(home, '.env'), '')
  await developmentTls(home)
  console.log('Build environment ready: .local/build/dsh (DSH_HOME=.local/build/home)')
}

export async function main(args = process.argv.slice(2), developmentSettings = development) {
  const names = environmentNames(args)
  await directory(join(project, '.local'))
  for (const name of names) await initializeEnvironment(name, developmentSettings)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main()
