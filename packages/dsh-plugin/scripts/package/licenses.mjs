/** Preserve license files for dependencies in the bundled installation helper. */
import { findPackageJSON } from 'node:module'
import { copyFile, mkdir, readFile, readdir, realpath } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { pathToFileURL } from 'node:url'
import config from './config.json' with { type: 'json' }
/** @param root - Package root. @param output - Plugin release directory. */
export async function writeInstallerLicenses(root, output) {
  const seen = new Set()
  async function visit(name, anchor) {
    const metadata = findPackageJSON(name, pathToFileURL(anchor))
    if (!metadata) throw new Error('Dependency manifest not found: ' + name)
    const directory = await realpath(dirname(metadata))
    const manifest = JSON.parse(await readFile(metadata, 'utf8'))
    if (seen.has(directory)) return
    seen.add(directory)
    const destination = join(
      output,
      'licenses',
      manifest.name.replaceAll('/', '__') + '@' + manifest.version,
    )
    await mkdir(destination, { recursive: true })
    for (const entry of await readdir(directory, { withFileTypes: true })) {
      if (entry.isFile() && /^(licen[cs]e|copying|notice)(?:[.-].*)?$/i.test(entry.name)) {
        await copyFile(join(directory, entry.name), join(destination, entry.name))
      }
    }
    for (const dependency of Object.keys(manifest.dependencies ?? {}))
      await visit(dependency, join(directory, 'package.json'))
  }
  for (const dependency of config.bundledDependencies)
    await visit(dependency, join(root, 'package.json'))
  for (const name of config.noticeFiles) {
    await copyFile(join(root, name), join(output, name))
  }
}
