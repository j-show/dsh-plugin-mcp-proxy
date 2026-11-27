import { expect, it } from 'vitest'
import { readFile, readdir } from 'node:fs/promises'
it('keeps this package identity, source structure and protocol boundary', async () => {
  const project = new URL('../../', import.meta.url)
  const pkg = JSON.parse(await readFile(new URL('package.json', project), 'utf8'))
  expect(pkg.name).toBe('jshow-mcp-proxy')

  expect(pkg.devDependencies['@jshow/mcp-proxy-protocol']).toBe('workspace:*')
  expect(pkg.exports?.['./protocol']).toBeUndefined()
  expect(pkg.exports?.['./protocol/activation']).toBeUndefined()
  expect(Object.values(pkg.dependencies ?? {})).not.toContain('workspace:*')
  await expect(readdir(new URL('modules/', project))).rejects.toMatchObject({ code: 'ENOENT' })

  expect(pkg.private).toBe(true)
  for (const field of ['exports', 'files', 'publishConfig', 'main', 'types', 'module'])
    expect(pkg[field]).toBeUndefined()
  expect(await readdir(new URL('src/', project))).toEqual(
    expect.arrayContaining(['client', 'management.ts']),
  )
  expect(pkg.dsh).toBeUndefined()
  expect(pkg.dependencies).toBeUndefined()
  expect(await readdir(new URL('src-tauri/src/runtime/', project))).toContain('service')
  expect(await readdir(new URL('tests/reference/', project))).toContain('startup.ts')
})
