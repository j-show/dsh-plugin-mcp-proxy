import { withToolProcesses } from '../process/index.mjs'
/** Publish the self-contained server installation helper and its compatibility patch. */
import { copyFile, readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { build } from 'tsdown'
import { writeInstallerLicenses } from './licenses.mjs'
import config from './config.json' with { type: 'json' }
import compatibility from '../install/config.json' with { type: 'json' }
/** @param root - Package root. @param output - Plugin release directory. @returns After installation assets are emitted. */
export async function packageInstaller(root, output) {
  return withToolProcesses(root, async () => {
    const manifest = JSON.parse(await readFile(join(root, 'package.json'), 'utf8'))
    const archive =
      manifest.name.replace('@', '').replace('/', '-') + '-' + manifest.version + '.tgz'
    await writeFile(
      join(output, 'release.json'),
      JSON.stringify({ format: 1, archive, dsh: compatibility.version }, null, 2) + '\n',
    )
    await build({
      ...config.installerBuild,
      config: false,
      cwd: root,
      entry: { install: fileURLToPath(new URL('../install/index.mjs', import.meta.url)) },
      outDir: output,
      deps: {
        alwaysBundle: config.bundledDependencies.map((name) => new RegExp(`^${name}(?:/|$)`)),
        onlyBundle: false,
      },
    })
    await copyFile(
      join(root, 'compat', compatibility.patchFile),
      join(output, compatibility.patchFile),
    )
    await writeInstallerLicenses(root, output)
    await copyFile(new URL('./README.template.md', import.meta.url), join(output, 'README.md'))
  })
}
