/** Explicit native build plans. Never silently omit a requested target. */
import { relative } from 'node:path'
import appTargets from './targets.json' with { type: 'json' }
export { appTargets }

export function bundleKinds(target) {
  return target.bundle === 'dmg' ? ['app'] : [target.bundle]
}
/** Tauri parses Windows drive-letter strings as URLs, so use a project-relative asset directory. */
export function frontendDirectory(project, directory) {
  return relative(project, directory).replaceAll('\\', '/')
}
export function appBuildPlan(name, platform) {
  if (name === 'host')
    name =
      platform === 'win32'
        ? process.arch === 'ia32'
          ? 'win-32'
          : 'win-64'
        : platform === 'darwin'
          ? process.arch === 'arm64'
            ? 'mac-arm'
            : 'mac-intel'
          : 'linux'
  const ids =
    name === 'win' ? ['win-32', 'win-64'] : name === 'mac' ? ['mac-intel', 'mac-arm'] : [name]
  const targets = ids.map((id) => appTargets[id])
  if (targets.some((target) => !target)) throw new Error('Unknown application build target')
  for (const target of targets)
    if (target.platform !== platform)
      throw new Error(`${target.id} requires a ${target.platform} build host`)
  return targets
}
