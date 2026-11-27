/** One explicit command plan for local verification and CI. No acceptance is inferred from skips. */
import { appBuildPlan } from '../packages/mcp-proxy/scripts/build/targets.mjs'
export function verificationPlan(mode, platform, arch, target) {
  if (target && mode === 'core') throw new Error('--target requires --release or --native-only')
  const app = ['--filter', 'jshow-mcp-proxy']
  const plugin = ['--filter', '@jshow/dsh-plugin-mcp-proxy']
  const preflight = [...app, 'exec', 'node', 'scripts/build/preflight.mjs']
  const core = [
    { name: 'lint', args: ['check:lint'] },
    { name: 'format', args: ['check:fmt'] },
    { name: 'doctor', args: preflight },
    { name: 'development-init', args: [...app, 'init:local', 'dev'] },
    { name: 'plugin-dist', args: [...plugin, 'build'] },
    { name: 'app-ui', args: [...app, 'build:ui'] },
    { name: 'typecheck', args: ['check:types'] },
    { name: 'test', args: ['test'] },
    {
      name: 'plugin-development-check',
      args: [...plugin, 'test', 'tests/browser/association.spec.ts', 'tests/server.spec.ts'],
    },
  ]
  if (mode === 'core') return core
  if (!target && platform === 'darwin' && arch !== 'arm64')
    throw new Error('Intel DMG is deferred; retry with explicit --target mac-intel on another Mac')
  const group =
    target ?? (platform === 'win32' ? 'win' : platform === 'darwin' ? 'mac-arm' : 'linux')
  const targets = appBuildPlan(group, platform)
  if (group === 'mac') throw new Error('Select --target mac-arm or explicit --target mac-intel')
  const build = 'build:app:' + group.replace('-', ':')
  const native = [
    { name: 'doctor-native', args: [...preflight, '--packaging'] },
    ...(mode === 'native' ? [{ name: 'test-native-host', args: ['test'] }] : []),
    { name: 'runtime-interop', args: [...app, 'test:rust:interop'] },
    { name: 'runtime-host', args: [...app, 'test:rust:host'] },
    { name: 'application', args: [build] },
    { name: 'plugin', args: ['build:plugin'] },
    ...[...targets].reverse().flatMap((t) => [
      {
        name: 'installer-' + t.id,
        args: [...app, 'exec', 'node', 'scripts/acceptance/installer.mjs', '--target', t.id],
        display: true,
      },
      { name: 'product-' + t.id, args: [...app, 'test:product', '--target', t.id], display: true },
    ]),
    ...(platform === 'win32'
      ? [
          { name: 'browser-preflight', args: [...app, 'test:browser', '--preflight'] },
          ...[...targets].reverse().map((t) => ({
            name: 'browser-' + t.id,
            args: [
              ...app,
              'test:browser',
              '--target',
              t.id,
              '--plugin-release',
              '../dsh-plugin/release/release.json',
            ],
          })),
        ]
      : []),
  ]
  return [...(mode === 'release' ? core : []), ...native]
}
export function verificationInvocation(step, platform, env, pnpm) {
  const args = [...pnpm.args, ...step.args]
  return platform === 'linux' && step.display && !env.DISPLAY && !env.WAYLAND_DISPLAY
    ? { command: 'xvfb-run', args: ['-a', pnpm.command, ...args] }
    : { command: pnpm.command, args }
}
