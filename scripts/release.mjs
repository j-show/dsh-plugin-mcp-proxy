/** Select and package deliverables from the verified artifacts for the release commit. */
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { createReadStream } from 'node:fs'
import { copyFile, mkdir, readFile, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import rootManifest from '../package.json' with { type: 'json' }
import pluginManifest from '../packages/dsh-plugin/package.json' with { type: 'json' }
import pluginCompatibility from '../packages/dsh-plugin/scripts/install/config.json' with { type: 'json' }
import appManifest from '../packages/mcp-proxy/package.json' with { type: 'json' }

const targets = [
  { target: 'win-64', artifact: 'win-64', ending: '_x64-setup.exe' },
  { target: 'win-32', artifact: 'win-64', ending: '_x86-setup.exe' },
  { target: 'mac-arm', artifact: 'mac-arm', ending: '_aarch64.dmg', releaseArch: 'arm' },
  { target: 'mac-intel', artifact: 'mac-intel', ending: '_x64.dmg', releaseArch: 'intel' },
  { target: 'linux', artifact: 'linux', ending: '_amd64.deb' },
]

function releaseVersion() {
  const { version } = rootManifest
  if (!/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(version))
    throw new Error('The root package version must be a stable major.minor.patch release')
  if (appManifest.version !== version || pluginManifest.version !== version)
    throw new Error('The desktop and plugin package versions must match the root version')
  return version
}

async function readJson(file) {
  return JSON.parse(await readFile(file, 'utf8'))
}

async function sha256(file) {
  const hash = createHash('sha256')
  for await (const chunk of createReadStream(file)) hash.update(chunk)
  return hash.digest('hex')
}

async function stageRelease(input, output, version, revision) {
  if (!/^[0-9a-f]{40}$/.test(revision)) throw new Error('Missing or invalid GITHUB_SHA')
  const artifactRoot = (name) => join(input, `native-${name}-${revision}`)
  for (const name of new Set(targets.map(({ artifact }) => artifact))) {
    const report = await readJson(join(artifactRoot(name), 'logs/verify/verification.json'))
    if (report.commit !== revision || report.mode !== 'native' || report.status !== 'passed')
      throw new Error(`Native verification did not pass for ${name} at ${revision}`)
  }

  await mkdir(output)
  const assets = []
  for (const { target, artifact, ending, releaseArch } of targets) {
    const buildName = `mcp-proxy_${version}${ending}`
    const folder = join(artifactRoot(artifact), 'packages/mcp-proxy/release', target)
    const receipt = await readJson(join(folder, 'product-build.json'))
    const source = join(folder, buildName)
    if (
      receipt.target !== target ||
      receipt.publishedInstaller !== `release/${target}/${buildName}` ||
      (await sha256(source)) !== receipt.installerSha256
    )
      throw new Error(`Installer does not match the build receipt for ${target}`)
    const assetName = releaseArch ? `mac-proxy_${version}_${releaseArch}.dmg` : buildName
    await copyFile(source, join(output, assetName))
    assets.push(assetName)
  }

  const plugin = join(artifactRoot('linux'), 'packages/dsh-plugin/release')
  const metadata = await readJson(join(plugin, 'release.json'))
  const archive = `${pluginManifest.name.slice(1).replace('/', '-')}-${version}.tgz`
  if (
    metadata.format !== 1 ||
    metadata.archive !== archive ||
    metadata.dsh !== pluginCompatibility.version
  )
    throw new Error('Invalid DSH plugin release metadata')
  const bundle = `dsh-plugin-mcp-proxy_${version}_installer.tar.gz`
  execFileSync(
    'tar',
    [
      '-czf',
      join(output, bundle),
      '-C',
      plugin,
      archive,
      'install.mjs',
      'release.json',
      'README.md',
      pluginCompatibility.patchFile,
      'LICENSE',
      'THIRD_PARTY_NOTICES.md',
      'licenses',
    ],
    { stdio: 'inherit' },
  )
  assets.push(bundle)
  const checksums = await Promise.all(
    assets.sort().map(async (name) => `${await sha256(join(output, name))}  ${name}`),
  )
  await writeFile(join(output, 'SHA256SUMS.txt'), checksums.join('\n') + '\n')
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const [command, input, output] = process.argv.slice(2)
  const version = releaseVersion()
  if (command === 'version' && !input) process.stdout.write(`v${version}\n`)
  else if (command === 'stage' && input && output)
    await stageRelease(resolve(input), resolve(output), version, process.env.GITHUB_SHA ?? '')
  else throw new Error('Use release.mjs version or release.mjs stage <artifact-root> <output>')
}
