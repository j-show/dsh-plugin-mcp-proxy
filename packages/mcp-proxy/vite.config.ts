import { defineConfig } from 'vite'
import { resolve } from 'node:path'
const directory = import.meta.dirname
export default defineConfig(({ mode }) => ({
  root: resolve(directory, 'src/client'),
  base: './',
  envDir: false,
  publicDir: resolve(directory, 'resources'),
  clearScreen: false,
  server: {
    host: '127.0.0.1',
    port: 1420,
    strictPort: true,
    fs: { allow: [directory] },
  },
  build: {
    outDir: resolve(directory, 'dist'),
    emptyOutDir: true,
    target: 'esnext',
    minify: false,
    sourcemap: mode === 'development',
  },
  plugins: [
    {
      name: 'tauri-owned-csp',
      transformIndexHtml(html) {
        return html.replace(/\s*<meta http-equiv="Content-Security-Policy"[^>]+>/, '')
      },
    },
  ],
}))
