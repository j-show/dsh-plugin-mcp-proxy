import { expect, it } from 'vitest'
import { nativePrerequisites, versionIssues } from '../../scripts/build/preflight.mjs'
it('reports missing native dependencies per host instead of declaring Cargo sufficient', async () => {
  const run = async () => ''
  for (const [platform, wanted] of [
    ['win32', 'MSVC'],
    ['linux', 'WebKitGTK'],
    ['darwin', 'Xcode'],
  ]) {
    const checks = await nativePrerequisites(platform, {}, run)
    expect(checks.some((check) => !check.ready && check.name.includes(wanted))).toBe(true)
    expect(checks.every((check) => typeof check.ready === 'boolean' && check.hint.length > 0)).toBe(
      true,
    )
  }
})
it('requires Linux display support only when no display is configured', async () => {
  const run = async (command, args) => {
    if (command === 'xvfb-run') throw new Error('missing')
    if (command === 'pkg-config') return '2.0'
    return args.includes('--version') ? 'version' : ''
  }
  expect(
    (await nativePrerequisites('linux', {}, run)).find((check) => check.name === 'Xvfb')?.ready,
  ).toBe(false)
  expect(
    (await nativePrerequisites('linux', { DISPLAY: ':0' }, run)).some(
      (check) => check.name === 'Xvfb',
    ),
  ).toBe(false)
})
it('checks Ubuntu xdo with the compiler rather than requiring a nonexistent libxdo.pc', async () => {
  const calls = []
  const run = async (command, args) => {
    calls.push({ command, args })
    if (command === 'pkg-config' && args.includes('libxdo'))
      throw new Error('No libxdo.pc on Ubuntu')
    return 'available'
  }
  const checks = await nativePrerequisites('linux', { DISPLAY: ':0' }, run)
  expect(checks.find((check) => check.name === 'X11 xdo')?.ready).toBe(true)
  expect(calls.some((call) => call.command === 'cc' && call.args.includes('-lxdo'))).toBe(true)
})
it('accepts a successful hdiutil help command without stdout but preserves execution failures', async () => {
  const success = async (command) => (command === 'hdiutil' ? '' : 'available')
  expect(
    (await nativePrerequisites('darwin', {}, success)).find((check) => check.name === 'DMG tools')
      ?.ready,
  ).toBe(true)
  const failure = async (command) => {
    if (command === 'hdiutil') throw new Error('failed')
    return 'available'
  }
  expect(
    (await nativePrerequisites('darwin', {}, failure)).find((check) => check.name === 'DMG tools')
      ?.ready,
  ).toBe(false)
})

it('checks the supported Node and pnpm versions', () => {
  expect(versionIssues('v20.0.0', '9.15.0')).toEqual(['Use Node 22.19+.', 'Use pnpm >=11.'])
  expect(versionIssues('v22.18.0', '11.0.0')).toEqual(['Use Node 22.19+.'])
  for (const pnpm of ['11.0.0', '11.7.0', '12.0.0']) {
    expect(versionIssues('v22.19.0', pnpm)).toEqual([])
  }
  for (const pnpm of ['', '10.26.0', '11', '11.0.0-beta.1', 'not-a-version']) {
    expect(versionIssues('v22.23.5', pnpm)).toEqual(['Use pnpm >=11.'])
  }
})
