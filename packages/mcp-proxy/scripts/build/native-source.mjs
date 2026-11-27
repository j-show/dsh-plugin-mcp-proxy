/** Stable native source identity, independent of generated target and debug state. */
import { createHash } from 'node:crypto'
import { readFile, readdir } from 'node:fs/promises'
import { join, relative, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
export async function nativeSourceDigest(project) {
  const base = join(project, 'src-tauri'),
    hash = createHash('sha256')
  const walk = async (directory) => {
    for (const entry of (await readdir(directory, { withFileTypes: true })).sort((a, b) =>
      a.name < b.name ? -1 : a.name > b.name ? 1 : 0,
    )) {
      const path = join(directory, entry.name)
      if (entry.isDirectory()) await walk(path)
      else if (entry.isFile() && !entry.name.endsWith('.md')) {
        hash.update(relative(base, path).replaceAll('\\', '/'))
        hash.update(await readFile(path))
      }
    }
  }
  for (const name of ['Cargo.toml', 'Cargo.lock', 'build.rs', 'tauri.conf.json']) {
    hash.update(name)
    hash.update(await readFile(join(base, name)))
  }
  await walk(join(base, 'src'))
  return hash.digest('hex')
}

// Cargo uses the same fingerprint algorithm as the manual resource generator.
if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url)
  process.stdout.write(await nativeSourceDigest(resolve(import.meta.dirname, '../..')))
