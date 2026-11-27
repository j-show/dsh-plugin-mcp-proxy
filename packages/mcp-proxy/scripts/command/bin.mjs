import { createRequire } from 'node:module'
import { dirname, resolve } from 'node:path'

const require = createRequire(import.meta.url)

export function packageBin(name, command = name) {
  const manifest = require.resolve(name + '/package.json')
  return resolve(dirname(manifest), require(manifest).bin[command])
}
