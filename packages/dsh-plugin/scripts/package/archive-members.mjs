/** Inspect a generated npm archive without extracting it. */
import { execFileSync } from 'node:child_process'
import { nativeTar } from '../command/tar.mjs'
export function tarballFiles(archive) {
  return execFileSync(nativeTar(), ['-tzf', archive], {
    encoding: 'utf8',
    windowsHide: true,
    maxBuffer: 4194304,
  })
    .split(/\r?\n/)
    .filter(Boolean)
}
