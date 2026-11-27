/** Notices for JavaScript bundled into the WebView; no Node package deployment. */
import { findPackageJSON } from 'node:module'
import { mkdir, readFile, readdir, copyFile, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
export async function writeFrontendLicenses(destination) {
  const index = []
  await mkdir(destination, { recursive: true })
  for (const name of ['@tauri-apps/api', 'zod']) {
    const metadata = findPackageJSON(name, import.meta.url)
    if (!metadata) throw new Error('Missing frontend license metadata')
    const pkg = JSON.parse(await readFile(metadata, 'utf8')),
      source = dirname(metadata),
      key = name.replaceAll('@', '').replaceAll('/', '-')
    await mkdir(join(destination, key))
    const files = []
    for (const file of await readdir(source, { withFileTypes: true }))
      if (file.isFile() && /^(LICENSE|LICENCE|NOTICE)(?:$|[._-])/i.test(file.name)) {
        await copyFile(join(source, file.name), join(destination, key, file.name))
        files.push(key + '/' + file.name)
      }
    if (!files.length) throw new Error('Missing frontend dependency license')
    index.push({ name, version: pkg.version, license: pkg.license, files })
  }
  await writeFile(join(destination, 'index.json'), JSON.stringify(index, null, 2) + '\n')
}
