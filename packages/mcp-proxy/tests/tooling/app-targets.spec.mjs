import { expect, it } from 'vitest'
import { appBuildPlan, bundleKinds, frontendDirectory } from '../../scripts/build/targets.mjs'
import { join, resolve } from 'node:path'
import { targetRuntimeDownload } from '../../scripts/runtime/build-runtime.mjs'
import { windows } from '../../scripts/build/win.mjs'
import { mac } from '../../scripts/build/mac.mjs'
import { linux } from '../../scripts/build/linux.mjs'

it('selects the installer and executable for each supported packaging target', () => {
  expect(appBuildPlan('win', 'win32').map(windows.installerEnding)).toEqual([
    '_x86-setup.exe',
    '_x64-setup.exe',
  ])
  expect(appBuildPlan('mac', 'darwin').map(mac.installerEnding)).toEqual([
    '_x64.dmg',
    '_aarch64.dmg',
  ])
  expect(mac.bundledBinary('out')).toBe(
    join('out', 'bundle/macos/mcp-proxy.app/Contents/MacOS/mcp-proxy'),
  )
  expect(appBuildPlan('linux', 'linux').map(linux.installerEnding)).toEqual(['_amd64.deb'])
})
it('plans both Windows and Mac architectures while rejecting cross-system builds and unknown targets', () => {
  expect(appBuildPlan('win', 'win32').map((row) => row.arch)).toEqual(['ia32', 'x64'])
  expect(appBuildPlan('mac', 'darwin').map((row) => row.arch)).toEqual(['x64', 'arm64'])
  // DMGs are created directly from this retained bundle, avoiding Finder/mount layout scripts.
  for (const target of appBuildPlan('mac', 'darwin')) expect(bundleKinds(target)).toEqual(['app'])
  expect(appBuildPlan('linux', 'linux')[0]?.triple).toBe('x86_64-unknown-linux-gnu')
  expect(() => appBuildPlan('mac', 'win32')).toThrow('darwin build host')
  expect(() => appBuildPlan('all', 'win32')).toThrow('Unknown')
  for (const [host, group] of [
    ['win32', 'win'],
    ['darwin', 'mac'],
    ['linux', 'linux'],
  ]) {
    for (const target of appBuildPlan(group, host))
      expect(targetRuntimeDownload(target.platform, target.arch).version).toBe('22.23.5')
  }
})
it('embeds frontend assets through a relative directory rather than an absolute drive-letter URL', () => {
  const root = resolve('fixture')
  const directory = frontendDirectory(join(root, 'src-tauri'), join(root, 'dist'))
  expect(directory).toBe('../dist')
  expect(() => new URL(directory)).toThrow()
})
