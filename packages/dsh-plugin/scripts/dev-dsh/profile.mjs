/** Seed fixed profile templates without overwriting private settings or foreign installations. */
import {
  mkdir,
  lstat,
  readdir,
  readFile,
  readlink,
  realpath,
  symlink,
  unlink,
  writeFile,
} from 'node:fs/promises'
import { createRequire, findPackageJSON } from 'node:module'
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import config from './config.json' with { type: 'json' }
import { generateDevelopmentTls } from './tls.mjs'

export const directory = resolve(import.meta.dirname, '../..')
const require = createRequire(import.meta.url)
const templates = join(import.meta.dirname, 'templates')

export async function missing(path) {
  return lstat(path).then(
    () => false,
    (error) => {
      if (error.code === 'ENOENT') return true
      throw error
    },
  )
}
async function regularDirectory(path) {
  await mkdir(path, { recursive: true, mode: 0o700 })
  const info = await lstat(path)
  if (!info.isDirectory() || info.isSymbolicLink())
    throw new Error('Refusing linked development directory')
}
async function createFile(path, contents) {
  if (await missing(path)) await writeFile(path, contents, { flag: 'wx', mode: 0o600 })
  const info = await lstat(path)
  if (!info.isFile() || info.isSymbolicLink())
    throw new Error('Development files must be regular files')
}

// The first lookup directory belongs to the profile, even before its dependencies exist.
function profileDependencies(profile) {
  return createRequire(join(profile, 'package.json')).resolve.paths('@deepseek-ai/dsh-base')[0]
}
function bundleDirectory(name) {
  if (name === '@jshow/dsh-plugin-mcp-proxy') return directory
  const metadata = findPackageJSON(name, import.meta.url)
  if (!metadata) throw new Error('Missing development bundle: ' + name)
  return dirname(metadata)
}
function inside(parent, file) {
  const path = relative(parent, file)
  return path !== '..' && !path.startsWith('..' + sep) && !isAbsolute(path)
}

export async function initializeDshDevelopment(home, refresh = false) {
  await regularDirectory(home)
  const marker = join(home, 'owner.json')
  const owner = JSON.stringify({ package: await realpath(directory) })
  if ((await missing(marker)) && (await readdir(home)).length)
    throw new Error('Development home is not owned by this checkout')
  await createFile(marker, owner)
  if ((await readFile(marker, 'utf8')) !== owner)
    throw new Error('Development home belongs to another checkout')
  await regularDirectory(join(home, 'profiles'))
  await regularDirectory(join(home, 'profiles', config.profile))
  for (const name of config.templates) {
    const target = join(home, name.replace(/\.example$/, ''))
    await regularDirectory(dirname(target))
    await createFile(target, await readFile(join(templates, name)))
  }
  const profile = join(home, 'profiles', config.profile)
  const expected = JSON.parse(
    await readFile(join(templates, 'profiles', config.profile, 'package.json'), 'utf8'),
  )
  const bundles = expected.dsh.profile.bundles
  const manifest = JSON.parse(await readFile(join(profile, 'package.json'), 'utf8'))
  if (!bundles.every((name) => manifest.dsh?.profile?.bundles?.includes(name)))
    throw new Error(
      'Development profile bundles are missing; inspect the profile before changing it',
    )
  const dependencies = profileDependencies(profile)
  await regularDirectory(dependencies)
  for (const name of bundles) {
    const target = bundleDirectory(name)
    const link = join(dependencies, name)
    await regularDirectory(dirname(link))
    if (await missing(link))
      await symlink(target, link, process.platform === 'win32' ? 'junction' : 'dir')
    else {
      const info = await lstat(link)
      const previous = info.isSymbolicLink() ? resolve(dirname(link), await readlink(link)) : link
      if (previous === target) continue
      const current = await realpath(target)
      if (previous === current) continue
      // Older profiles point to the physical installation. Only refresh links owned by this checkout.
      const installRoot = require.resolve.paths(name).find((root) => inside(root, current))
      const legacy =
        installRoot &&
        inside(installRoot, previous) &&
        previous.endsWith(sep + name.split('/').join(sep))
      if (!refresh || !info.isSymbolicLink() || !legacy)
        throw new Error('Development bundle points to another installation')
      await unlink(link)
      await symlink(target, link, process.platform === 'win32' ? 'junction' : 'dir')
    }
  }
  return profile
}

export async function developmentTls(home) {
  const tls = join(home, 'tls')
  await regularDirectory(tls)
  const caMissing = await missing(join(tls, 'ca.pem'))
  if (caMissing !== (await missing(join(tls, 'server.pfx'))))
    throw new Error('Incomplete development TLS; inspect the tls directory')
  if (caMissing) await generateDevelopmentTls(tls)
  for (const name of ['ca.pem', 'server.pfx']) await createFile(join(tls, name), '')
  return readFile(join(tls, 'server.pfx'))
}

/** Validate the prepared environment and read TLS without creating or repairing files. */
export async function readDevelopmentEnvironment(home) {
  try {
    const profile = join(home, 'profiles', config.profile)
    for (const path of [home, join(home, 'profiles'), profile, join(home, 'tls')]) {
      const info = await lstat(path)
      if (!info.isDirectory() || info.isSymbolicLink()) throw new Error('Invalid directory')
    }
    const files = [
      'owner.json',
      ...config.templates.map((name) => name.replace(/\.example$/, '')),
      'tls/ca.pem',
      'tls/server.pfx',
    ]
    for (const name of files) {
      const info = await lstat(join(home, name))
      if (!info.isFile() || info.isSymbolicLink()) throw new Error('Invalid file')
    }
    const owner = JSON.stringify({ package: await realpath(directory) })
    if ((await readFile(join(home, 'owner.json'), 'utf8')) !== owner)
      throw new Error('Invalid owner')
    const expected = JSON.parse(
      await readFile(join(templates, 'profiles', config.profile, 'package.json'), 'utf8'),
    )
    const manifest = JSON.parse(await readFile(join(profile, 'package.json'), 'utf8'))
    for (const name of expected.dsh.profile.bundles) {
      if (!manifest.dsh?.profile?.bundles?.includes(name)) throw new Error('Missing bundle')
      const link = join(profileDependencies(profile), name)
      if ((await realpath(link)) !== (await realpath(bundleDirectory(name))))
        throw new Error('Outdated bundle')
    }
    return await readFile(join(home, 'tls/server.pfx'))
  } catch {
    throw new Error(
      'Development environment is missing, incomplete or outdated. Run pnpm init:local dev manually before dev:dsh.',
    )
  }
}
