/** Immutable runtime qualification shared by packaging and native acceptance. */
import { createHash } from 'node:crypto'
import { lstat, readFile, readdir, writeFile } from 'node:fs/promises'
import { join, relative, sep } from 'node:path'
import targets from '../build/targets.json' with { type: 'json' }
const digest = (value) => createHash('sha256').update(value).digest('hex')
function nativePath(path) {
  return (
    ['mcp-proxy-uri.exe', 'connection-presets.json', 'LICENSE', 'THIRD_PARTY_NOTICES.md'].includes(
      path,
    ) ||
    path.startsWith('rust-licenses/') ||
    path.startsWith('frontend-licenses/')
  )
}
function validTarget(value) {
  return Object.values(targets).some(
    (target) =>
      target.platform === value.platform &&
      target.arch === value.arch &&
      target.triple === value.target,
  )
}
async function files(root, directory = root) {
  const result = []
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const path = join(directory, entry.name),
      stat = await lstat(path)
    if (stat.isSymbolicLink()) throw new Error('Linked runtime content is not allowed')
    if (stat.isDirectory()) result.push(...(await files(root, path)))
    else if (stat.isFile()) result.push(relative(root, path).split(sep).join('/'))
    else throw new Error('Unsupported runtime content')
  }
  return result.filter((path) => path !== 'mcp-runtime.json').sort()
}
export async function writeRuntimeInventory(resources, platform, arch, target) {
  if (!validTarget({ platform, arch, target })) throw new Error('Invalid native runtime target')
  const rows = []
  for (const path of await files(resources)) {
    if (!nativePath(path)) throw new Error('Unexpected native resource')
    const bytes = await readFile(join(resources, path))
    rows.push({ path, size: bytes.length, sha256: digest(bytes) })
  }
  const bytes = Buffer.from(
    JSON.stringify({ version: 2, backend: 'rust', platform, arch, target, files: rows }) + '\n',
  )
  await writeFile(join(resources, 'mcp-runtime.json'), bytes, { flag: 'wx' })
  return digest(bytes)
}
export async function verifyDesktopRuntime(distribution) {
  const resources = join(distribution, 'resources')
  if ((await lstat(resources)).isSymbolicLink()) throw new Error('Linked runtime directory')
  const value = JSON.parse(await readFile(join(resources, 'mcp-runtime.json'), 'utf8'))
  if (
    value.version !== 2 ||
    value.backend !== 'rust' ||
    !Array.isArray(value.files) ||
    !validTarget(value) ||
    'nodeVersion' in value
  )
    throw new Error('Invalid runtime inventory')
  const actual = await files(resources)
  if (JSON.stringify(actual) !== JSON.stringify(value.files.map((row) => row.path)))
    throw new Error('Runtime inventory file set changed')
  for (const row of value.files) {
    if (!nativePath(row.path)) throw new Error('Unexpected native resource')
    if (
      row.path
        .split('/')
        // oxlint-disable-next-line no-control-regex -- Reject control characters in untrusted URI or installation paths.
        .some((part) => !part || part === '.' || part === '..' || /[\\:\x00-\x1f]/.test(part))
    )
      throw new Error('Invalid runtime inventory path')
    const bytes = await readFile(join(resources, row.path))
    if (bytes.length !== row.size || digest(bytes) !== row.sha256)
      throw new Error('Runtime inventory hash mismatch')
  }
}
