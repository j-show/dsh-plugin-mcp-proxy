import { defineConfig } from 'vite'
import { readFileSync } from 'node:fs'
import { readFile, writeFile } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import { transform } from 'lightningcss'

const root = import.meta.dirname
const pkg = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8'))
const browserPeers = new Set([
  'react',
  'react/jsx-runtime',
  'react-dom',
  'react-dom/client',
  '@deepseek-ai/cordis',
  '@deepseek-ai/dsh-client-store',
  '@deepseek-ai/dsh-client-ui-slots',
  '@deepseek-ai/dsh-client-ui-primitives',
  '@deepseek-ai/dsh-client-ui-dockkit',
])

export default defineConfig(({ mode }) => {
  const development = mode === 'development'
  return {
    root,
    envDir: false,
    publicDir: false,
    logLevel: 'warn',
    build: {
      outDir: 'dist',
      target: 'esnext',
      watch: process.argv.includes('--watch') ? { include: join(root, 'src/**') } : null,
      sourcemap: development,
      emptyOutDir: false,
      minify: false,
      modulePreload: false,
      lib: { entry: { client: join(root, 'src/client/index.ts') } },
      rolldownOptions: {
        output: [
          { format: 'es', entryFileNames: '[name].mjs', chunkFileNames: '[name]-[hash].mjs' },
          { format: 'cjs', entryFileNames: '[name].cjs', chunkFileNames: '[name]-[hash].cjs' },
        ],
        external: (source) => browserPeers.has(source),
      },
    },
    define: { 'process.env.NODE_ENV': '"production"' },
    plugins: [
      {
        name: 'plugin-css-modules',
        enforce: 'pre',
        resolveId(source, importer) {
          if (!source.endsWith('.module.css')) return null
          if (importer === undefined) throw new Error('CSS module requires an importer')
          return '\0mcp-css:' + resolve(dirname(importer), source) + '.mjs'
        },
        async load(id) {
          if (!id.startsWith('\0mcp-css:')) return null
          const filename = id.slice('\0mcp-css:'.length, -4)
          this.addWatchFile(filename)
          const result = transform({
            filename,
            code: await readFile(filename),
            cssModules: true,
            minify: true,
          })
          const classes = Object.fromEntries(
            Object.entries(result.exports ?? {}).map(([key, value]) => [key, value.name]),
          )
          const css = JSON.stringify(result.code.toString()),
            key = JSON.stringify('mcp-proxy/' + filename.split(/[\\/]/).at(-1))
          return `const key=${key};if(typeof document!=='undefined'&&!document.querySelector('style[data-mcp-css="'+key+'"]')){const s=document.createElement('style');s.dataset.mcpCss=key;s.textContent=${css};document.head.appendChild(s)}export default ${JSON.stringify(classes)};`
        },
      },
      {
        name: 'dsh-browser-adapter',
        async writeBundle(output, bundle) {
          if (output.format !== 'cjs') return
          const client = bundle['client.cjs']
          if (!client || client.type !== 'chunk') throw new Error('DSH CommonJS client missing')
          await writeFile(
            join(root, 'dist/client.browser.js'),
            `window.__ModuleLoader__.load({id:${JSON.stringify(pkg.name)},factory:(require)=>{'use strict';const module={exports:{}};const exports=module.exports;\n${client.code}\nreturn module.exports;}});`,
          )
        },
      },
    ],
  }
})
