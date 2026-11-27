/** Resolve the platform implementation for development initialization and host packaging. */
import { windows } from './win.mjs'
import { mac } from './mac.mjs'
import { linux } from './linux.mjs'
import { prepareResources, isEntry, runPlatform } from './package.mjs'

function platformFor(os) {
  const platform = [windows, mac, linux].find((candidate) => candidate.os === os)
  if (!platform) throw new Error(`Unsupported native build host: ${os}`)
  return platform
}

export function prepareTargetResources(packageRoot, target, development, presets, stage) {
  return prepareResources(
    platformFor(target.platform),
    packageRoot,
    target,
    development,
    presets,
    stage,
  )
}

if (isEntry(import.meta.url)) await runPlatform(platformFor(process.platform))
