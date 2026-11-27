/** Preserve installed session patches under the fixed release compatibility policy. */
import { copyFile, mkdir, readFile, rename, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { randomUUID } from 'node:crypto'
import { load } from 'js-yaml'
import { isMap, parseDocument } from 'yaml'
import config from './config.json' with { type: 'json' }
/** @param patches - Existing pnpm patch configuration. @throws When any session patch would be superseded. */
export function assertNoSessionPatchOverlap(patches) {
  if (
    Object.keys(patches).some(
      (key) => key === config.sessionPackage || key.startsWith(config.sessionPackage + '@'),
    )
  ) {
    throw new Error('An existing DSH session patch must be merged explicitly before installation')
  }
}

/** Insert one mapping entry without serializing any existing YAML nodes. */
function insertPatch(previous, name, path) {
  const source = previous ?? ''
  const document = parseDocument(source)
  if (document.errors.length) throw document.errors[0]
  const root = document.contents
  const existing = isMap(root) ? root.get('patchedDependencies', true) : undefined
  const mapping = existing ?? root
  if (mapping && !isMap(mapping)) throw new Error('Patch settings must use a YAML mapping')
  const newline = source.includes('\r\n') ? '\r\n' : '\n'
  const entry = `${JSON.stringify(name)}: ${JSON.stringify(path)}`
  const addition = existing ? entry : `patchedDependencies: {${entry}}`
  if (!mapping)
    return source + (source && !source.endsWith('\n') ? newline : '') + addition + newline
  if (mapping.flow) {
    const offset = mapping.range[0] + 1
    return (
      source.slice(0, offset) + addition + (mapping.items.length ? ',' : '') + source.slice(offset)
    )
  }
  const offset = mapping.items[0].key.range[0]
  const indent = ' '.repeat(offset - source.lastIndexOf('\n', offset - 1) - 1)
  return source.slice(0, offset) + addition + newline + indent + source.slice(offset)
}

/** Stage the pinned release patch while preserving the target workspace settings. */
export async function stageSessionPatch(root, assets) {
  const workspace = join(root, 'pnpm-workspace.yaml')
  let previous
  try {
    previous = await readFile(workspace, 'utf8')
  } catch (error) {
    if (!(error instanceof Error) || !('code' in error) || error.code !== 'ENOENT') throw error
  }
  const settings = previous === undefined ? {} : load(previous)
  if (settings === null || typeof settings !== 'object' || Array.isArray(settings))
    throw new Error('Invalid pnpm workspace settings')
  const existing = settings.patchedDependencies
  if (
    existing !== undefined &&
    (existing === null || typeof existing !== 'object' || Array.isArray(existing))
  ) {
    throw new Error('Invalid existing patchedDependencies')
  }
  const patches = { ...existing }
  const name = `${config.sessionPackage}@${config.version}`
  assertNoSessionPatchOverlap(patches)
  const updated = insertPatch(previous, name, '.dsh-mcp-proxy/' + config.patchFile)
  const directory = join(root, '.dsh-mcp-proxy')
  await mkdir(directory, { recursive: true })
  const patch = join(directory, config.patchFile)
  await copyFile(join(assets, config.patchFile), patch)
  if (previous !== undefined)
    await writeFile(join(directory, `pnpm-workspace-${randomUUID()}.bak`), previous, { flag: 'wx' })
  const pending = join(root, `pnpm-workspace-${randomUUID()}.pending`)
  await writeFile(pending, updated, { flag: 'wx' })
  await rename(pending, workspace)
}
