import { expect, it, onTestFinished } from 'vitest'
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { load } from 'js-yaml'
import {
  assertNoSessionPatchOverlap,
  stageSessionPatch,
} from '../../scripts/install/compatibility.mjs'
import release from '../../scripts/install/config.json' with { type: 'json' }

it.each([
  '# heading\npackages: [app] # inline\npatchedDependencies:\n    # other patch\n    other: "other.patch" # retained\n# footer\n',
  '# heading\r\npackages: [app]\r\npatchedDependencies: {other: other.patch}\r\n',
  'packages: [app]\n',
  '{packages: [app], patchedDependencies: {}}',
  '{packages: [app]}',
])('preserves original formatting when inserting a patch into %s', async (original) => {
  const project = resolve(import.meta.dirname, '../..')
  await mkdir(join(project, '.local'), { recursive: true })
  const root = await mkdtemp(join(project, '.local/installer-'))
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  const workspace = join(root, 'pnpm-workspace.yaml')
  await writeFile(workspace, original)
  await stageSessionPatch(root, join(project, 'compat'))
  const updated = await readFile(workspace, 'utf8')
  const before = load(original)
  expect(load(updated)).toEqual({
    ...before,
    patchedDependencies: {
      ...before.patchedDependencies,
      [`${release.sessionPackage}@${release.version}`]: '.dsh-mcp-proxy/' + release.patchFile,
    },
  })
  // Removing only the inserted span must recover every original byte.
  let prefix = 0
  while (prefix < original.length && original[prefix] === updated[prefix]) prefix++
  expect(updated.slice(0, prefix) + updated.slice(prefix + updated.length - original.length)).toBe(
    original,
  )
})

it('copies the release patch and preserves the exact prior workspace file', async () => {
  const project = resolve(import.meta.dirname, '../..')
  const local = join(project, '.local')
  await mkdir(local, { recursive: true })
  const root = await mkdtemp(join(local, 'installer-'))
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  const workspace = join(root, 'pnpm-workspace.yaml')
  const original =
    '# keep the original bytes in the backup\npackages: [app]\npatchedDependencies: {other: other.patch}\n'
  await writeFile(workspace, original)
  const assets = join(project, 'compat')
  await stageSessionPatch(root, assets)
  const directory = join(root, '.dsh-mcp-proxy')
  const [backup] = (await readdir(directory)).filter((name) => name.endsWith('.bak'))
  expect(await readFile(join(directory, backup), 'utf8')).toBe(original)
  expect(await readFile(join(directory, release.patchFile))).toEqual(
    await readFile(join(assets, release.patchFile)),
  )
  const updated = await readFile(workspace, 'utf8')
  expect(updated).toContain('# keep the original bytes in the backup\npackages: [app]\n')
  expect(updated).toContain('other: other.patch}\n')
  expect(load(updated)).toEqual({
    packages: ['app'],
    patchedDependencies: {
      other: 'other.patch',
      [`${release.sessionPackage}@${release.version}`]: '.dsh-mcp-proxy/' + release.patchFile,
    },
  })
  await expect(stageSessionPatch(root, assets)).rejects.toThrow('merged explicitly')
  expect(await readFile(workspace, 'utf8')).toBe(updated)
})
it.each([
  '@deepseek-ai/dsh-session',
  '@deepseek-ai/dsh-session@0.1.6-alpha.2',
  '@deepseek-ai/dsh-session@*',
  '@deepseek-ai/dsh-session@>=0.1.0',
])('preserves an existing session patch keyed as %s', (name) => {
  expect(() => {
    assertNoSessionPatchOverlap({ [name]: 'existing.patch' })
  }).toThrow('merged explicitly')
})
it('allows unrelated patches without altering them', () => {
  const patches = { '@deepseek-ai/dsh-session-query': 'query.patch' }
  expect(() => {
    assertNoSessionPatchOverlap(patches)
  }).not.toThrow()
  expect(patches).toEqual({ '@deepseek-ai/dsh-session-query': 'query.patch' })
})
