import { expect, it } from 'vitest'
import { readFile, readdir } from 'node:fs/promises'
it('keeps this package identity, source structure and protocol boundary', async () => {
  const project = new URL('../../', import.meta.url)
  const pkg = JSON.parse(await readFile(new URL('package.json', project), 'utf8'))

  expect(pkg.devDependencies['@jshow/mcp-proxy-protocol']).toBe('workspace:*')
  expect(pkg.exports?.['./protocol']).toBeUndefined()
  expect(pkg.exports?.['./protocol/activation']).toBeUndefined()
  expect(Object.values(pkg.dependencies ?? {})).not.toContain('workspace:*')
  await expect(readdir(new URL('modules/', project))).rejects.toMatchObject({ code: 'ENOENT' })

  expect(Object.keys(pkg.exports).sort()).toEqual(['.', './client'].sort())
  expect(await readdir(new URL('src/', project))).toEqual(
    expect.arrayContaining(['host', 'agent', 'browser', 'ui', 'client']),
  )
})
