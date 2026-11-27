import { withToolProcesses } from '../process/index.mjs'
/** Build the frontend once before packaging the selected native targets. */
import {
  access,
  copyFile,
  mkdir,
  readFile,
  readdir,
  realpath,
  writeFile,
  rm,
} from 'node:fs/promises'
import { withTargetStage } from './stage.mjs'
import { createRequire } from 'node:module'
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { pathToFileURL } from 'node:url'
import { parseArgs } from 'node:util'
import { appBuildPlan, bundleKinds, frontendDirectory } from './targets.mjs'
import { relaunchBuildRuntime } from '../runtime/build-runtime.mjs'
import { pnpmInvocation, runMcpBuildCommand } from '../command/index.mjs'
import { writeRuntimeInventory } from '../runtime/inventory.mjs'
import { writeProductBuild } from '../acceptance/receipt.mjs'
import { writeRustLicenses } from '../package/rust-licenses.mjs'
import { writeFrontendLicenses } from '../package/frontend-licenses.mjs'
import { installerPayloadBinary } from '../package/payload.mjs'
import { nativeSourceDigest } from './native-source.mjs'
import { parseBundledConnections } from './connections.mjs'
export async function prepareResources(platform, packageRoot, target, development, presets, stage) {
  const resources = join(stage, 'distribution/resources')
  await mkdir(resources, { recursive: true })
  const codeDigest = await nativeSourceDigest(packageRoot)
  await platform.prepareResources?.(resources, target, development)
  await writeFile(
    join(resources, 'connection-presets.json'),
    JSON.stringify(parseBundledConnections(presets)) + '\n',
  )
  for (const name of ['LICENSE', 'THIRD_PARTY_NOTICES.md'])
    await copyFile(join(packageRoot, name), join(resources, name))
  await writeRustLicenses(packageRoot, join(resources, 'rust-licenses'), target.triple)
  await writeFrontendLicenses(join(resources, 'frontend-licenses'))
  const runtimeDigest = await writeRuntimeInventory(
    resources,
    target.platform,
    target.arch,
    target.triple,
  )
  if ((await nativeSourceDigest(packageRoot)) !== codeDigest)
    throw new Error('Native sources changed during resource preparation')
  return { stage, resources, runtimeDigest, codeDigest }
}
async function packageTarget(platform, packageRoot, target, development, noBundle, presets) {
  return withTargetStage(
    packageRoot,
    target,
    development,
    async (stage, finalStage) => {
      const { resources, runtimeDigest, codeDigest } = await prepareResources(
        platform,
        packageRoot,
        target,
        development,
        presets,
        stage,
      )
      const config = join(stage, 'tauri.json')
      await writeFile(
        config,
        JSON.stringify({
          build: {
            beforeBuildCommand: '',
            beforeDevCommand: '',
            devUrl: null,
            frontendDist: frontendDirectory(
              join(packageRoot, 'src-tauri'),
              join(packageRoot, 'dist'),
            ),
          },
          plugins: {
            mcpProxyBuild: { sha256: runtimeDigest, target: target.triple, codeSha256: codeDigest },
          },
          bundle: { targets: bundleKinds(target), resources: { [resources + '/']: 'resources/' } },
        }),
      )
      const require = createRequire(join(packageRoot, 'package.json'))
      await runMcpBuildCommand('rustup', ['target', 'add', target.triple], packageRoot)
      const cli = join(dirname(require.resolve('@tauri-apps/cli/package.json')), 'tauri.js')
      const cargoTarget = join(packageRoot, 'src-tauri/target')
      await runMcpBuildCommand(
        process.execPath,
        [
          cli,
          'build',
          '--target',
          target.triple,
          '--config',
          config,
          ...(development ? ['--debug'] : []),
          ...(noBundle ? ['--no-bundle'] : ['--bundles', bundleKinds(target).join(',')]),
        ],
        packageRoot,
        {
          ...process.env,
          MCP_PROXY_RUNTIME_SHA256: runtimeDigest,
          MCP_PROXY_NATIVE_CODE_SHA256: codeDigest,
        },
      )
      if ((await nativeSourceDigest(packageRoot)) !== codeDigest)
        throw new Error('Native sources changed during application build')
      await rm(config)
      const output = join(cargoTarget, target.triple, development ? 'debug' : 'release')
      const binary = join(output, platform.executable)
      const applicationBinary =
        !noBundle && platform.bundledBinary ? platform.bundledBinary(output) : binary
      await writeFile(
        join(stage, 'distribution', platform.executable),
        noBundle
          ? await readFile(applicationBinary)
          : installerPayloadBinary(await readFile(applicationBinary), target.bundle),
        { mode: 0o755 },
      )
      const published = join(packageRoot, 'release', target.id)
      let publish
      if (!noBundle) {
        await mkdir(published, { recursive: true })
        const bundles = join(output, 'bundle', target.bundle)
        const application = JSON.parse(await readFile(join(packageRoot, 'package.json'), 'utf8'))
        const ending = platform.installerEnding(target)
        await platform.createInstaller?.(
          applicationBinary,
          bundles,
          application.version,
          ending,
          stage,
        )
        const candidates = (await readdir(bundles)).filter(
          (file) => file.startsWith(`mcp-proxy_${application.version}_`) && file.endsWith(ending),
        )
        if (candidates.length !== 1) throw new Error('Expected one target installer')
        const installer = join(published, candidates[0])
        await mkdir(join(stage, 'installer'))
        const original = join(stage, 'installer', candidates[0])
        await copyFile(join(bundles, candidates[0]), original)
        publish = async () => {
          const finalInstaller = join(finalStage, 'installer', candidates[0])
          await writeProductBuild(
            packageRoot,
            installer,
            join(finalStage, 'distribution'),
            join(finalStage, 'distribution', platform.executable),
            target.id,
            finalInstaller,
          )
        }
      }
      await writeFile(
        join(stage, 'result.json'),
        JSON.stringify({
          target: target.id,
          distribution: join(finalStage, 'distribution'),
          runtimeDigest,
          packaged: !noBundle,
        }) + '\n',
      )
      process.stdout.write(
        `Tauri ${target.id}: ${noBundle ? join(finalStage, 'distribution') : published}\n`,
      )
      return { publish }
    },
    noBundle && !development ? 'unbundled' : 'product',
  )
}
async function buildPlatform(
  platform,
  packageRoot,
  group,
  development = false,
  noBundle = false,
  presetsFile,
) {
  return withToolProcesses(packageRoot, async () => {
    if (development) noBundle = true
    if (platform.os !== process.platform)
      throw new Error(`${group} requires a ${platform.os} build host`)
    const targets = appBuildPlan(group, platform.os)
    try {
      await access(new URL(import.meta.resolve('@jshow/mcp-proxy-protocol')))
    } catch (cause) {
      throw new Error('Missing protocol output. Run pnpm build:protocol first.', { cause })
    }
    let presets = []
    if (presetsFile) {
      const directory = await realpath(packageRoot)
      const candidate = resolve(directory, presetsFile)
      const check = (file) => {
        const path = relative(directory, file)
        if (path === '..' || path.startsWith('..' + sep) || isAbsolute(path))
          throw new Error('Connection presets must be inside the application package')
      }
      check(candidate)
      const file = await realpath(candidate)
      check(file)
      presets = parseBundledConnections(JSON.parse(await readFile(file, 'utf8')))
    }
    const ui = pnpmInvocation([
      'run',
      'build:ui',
      ...(development ? ['--mode', 'development'] : []),
    ])
    await runMcpBuildCommand(ui.command, ui.args, packageRoot)
    for (const target of targets) {
      await packageTarget(platform, packageRoot, target, development, noBundle, presets)
    }
  })
}
export function isEntry(url) {
  return Boolean(process.argv[1]) && url === pathToFileURL(resolve(process.argv[1])).href
}
export async function runPlatform(platform) {
  const packageRoot = resolve(import.meta.dirname, '../..')
  const { positionals, values } = parseArgs({
    allowPositionals: true,
    options: {
      development: { type: 'boolean' },
      'no-bundle': { type: 'boolean' },
      'connection-presets': { type: 'string' },
    },
  })
  if (positionals.length !== 1) throw new Error('Choose an explicit platform build target')
  if (!(await relaunchBuildRuntime(packageRoot)))
    await buildPlatform(
      platform,
      packageRoot,
      positionals[0],
      !!values.development,
      !!values['no-bundle'],
      values['connection-presets'],
    )
}
