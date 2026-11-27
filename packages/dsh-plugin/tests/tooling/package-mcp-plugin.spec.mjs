import { expect, it } from 'vitest'
import { validateMcpPluginMembers } from '../../scripts/package/index.mjs'
const members = [
  'dist/index.mjs',
  'dist/index.cjs',
  'dist/index.d.mts',
  'dist/index.d.cts',
  'dist/client.mjs',
  'dist/client.cjs',
  'dist/client.browser.js',
  'cordis.patch.yml',
  'LICENSE',
].map((file) => 'package/' + file)
it('accepts a self-contained plugin with all component entries and license', () => {
  expect(() => validateMcpPluginMembers(members)).not.toThrow()
})
it('rejects traversal outside the package', () => {
  expect(() => validateMcpPluginMembers([...members, 'package/../../../other'])).toThrow(
    'path outside',
  )
})
it('requires every component, browser artifact, configuration and license', () => {
  for (const entry of members)
    expect(() => validateMcpPluginMembers(members.filter((file) => file !== entry))).toThrow(
      'missing',
    )
})
it('rejects separately packed internal workspaces', () => {
  expect(() =>
    validateMcpPluginMembers([...members, 'package/vendor/jshow-mcp-proxy/package.json']),
  ).toThrow('Internal package')
})
