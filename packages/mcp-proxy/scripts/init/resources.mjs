/** Publish immutable development resources and the private Tauri dev override. */
import { readFile, lstat } from 'node:fs/promises'
import { join } from 'node:path'
import { writeFileAtomic } from '@deepseek-ai/dsh-atomic-write'
import { appBuildPlan } from '../build/targets.mjs'
import { developmentPaths, checkDevelopmentDirectory } from './profile.mjs'
import { withTargetStage } from '../build/stage.mjs'
import { prepareTargetResources } from '../build/index.mjs'

export async function generateLocalResources(packageRoot) {
  const target = appBuildPlan('host', process.platform)[0]
  const paths = developmentPaths(packageRoot)
  await checkDevelopmentDirectory(packageRoot, paths)
  const presets = JSON.parse(await readFile(paths.presets, 'utf8'))
  await withTargetStage(
    packageRoot,
    target,
    true,
    async (stage, finalStage) => {
      const payload = await prepareTargetResources(packageRoot, target, true, presets, stage)
      const resources = join(finalStage, 'distribution/resources')
      const plugins = {
        mcpProxyBuild: {
          sha256: payload.runtimeDigest,
          target: target.triple,
        },
        mcpProxyDevelopment: {
          environment: {
            DSH_HOME: paths.localHome,
            LOCALAPPDATA: paths.localAppData,
            NODE_EXTRA_CA_CERTS: join(paths.tls, 'ca.pem'),
            MCP_PROXY_DEVELOPMENT_ROOT: paths.root,
            MCP_PROXY_INVOKING_CWD: paths.workspace,
            MCP_PROXY_DEV_RESOURCES: resources,
            MCP_PROXY_DEV_SETTINGS: paths.settings,
            HOME: join(paths.root, 'os-home'),
            USERPROFILE: join(paths.root, 'os-home'),
            XDG_DATA_HOME: paths.localAppData,
          },
        },
      }
      const generated = join(packageRoot, '.local/dev')
      const directoryStat = await lstat(generated)
      if (!directoryStat.isDirectory() || directoryStat.isSymbolicLink())
        throw new Error('Linked local environment directory')
      const config = join(generated, 'package-dev.json')
      try {
        const stat = await lstat(config)
        if (!stat.isFile() || stat.isSymbolicLink())
          throw new Error('Linked Tauri generated config')
      } catch (error) {
        if (!(error && typeof error === 'object' && 'code' in error && error.code === 'ENOENT'))
          throw error
      }
      return {
        publish: () =>
          writeFileAtomic(
            config,
            JSON.stringify(
              {
                plugins,
                bundle: {
                  targets: [target.bundle],
                  resources: { [resources + '/']: 'resources/' },
                },
              },
              null,
              2,
            ) + '\n',
            { mode: 0o600, dirMode: 0o700 },
          ),
      }
    },
    'prepared',
  )
  process.stdout.write(`Prepared isolated Tauri dev resources for ${target.id}\n`)
}
