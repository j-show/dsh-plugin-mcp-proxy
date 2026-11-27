import { expect, it } from 'vitest'
import { readFile } from 'node:fs/promises'
it('keeps this package identity, source structure and protocol boundary', async () => {
  const project = new URL('../../', import.meta.url)
  const pkg = JSON.parse(await readFile(new URL('package.json', project), 'utf8'))

  expect(pkg.name).toBe('@jshow/mcp-proxy-protocol')
  expect(Object.keys(pkg.dependencies)).not.toContain('jshow-mcp-proxy')
  expect(Object.keys(pkg.dependencies)).not.toContain('@jshow/dsh-plugin-mcp-proxy')
  expect(Object.keys(pkg.exports).sort()).toEqual(['.', './activation'].sort())
})
