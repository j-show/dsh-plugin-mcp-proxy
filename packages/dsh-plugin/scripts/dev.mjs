/** Start DSH only after both native Vite watchers finish their first dual-format build. */
import { createInterface } from 'node:readline'
import { stripVTControlCharacters } from 'node:util'
import { pathToFileURL } from 'node:url'
import { execa } from 'execa'
import { pnpmInvocation } from './command/pnpm.mjs'

const watcherArgs = ['--watch', '--mode', 'development', '--logLevel', 'info']

function run(name, args = [], options = {}) {
  const invocation = pnpmInvocation(['run', name, ...args])
  return execa(invocation.command, invocation.args, {
    stdin: 'inherit',
    stdout: 'inherit',
    stderr: 'inherit',
    ...options,
  })
}

function startWatcher(name) {
  const child = run(name, watcherArgs, { stdout: ['pipe', 'inherit'] })
  const ready = new Promise((resolve, reject) => {
    let completed = 0
    child.then(() => reject(new Error(`${name} stopped before readiness`)), reject)
    createInterface({ input: child.stdout }).on('line', (line) => {
      // Vite reports a separate completion for each ESM/CJS output; declaration logs do not count.
      if (/^built in [0-9]+ms[.]$/.test(stripVTControlCharacters(line).trim()) && ++completed === 2)
        resolve()
    })
  })
  return { child, ready }
}

async function main() {
  const tasks = ['build:server', 'build:client'].map(startWatcher)
  await Promise.race([
    Promise.all(tasks.map((task) => task.ready)).then(() => run('dev:dsh')),
    ...tasks.map((task) =>
      task.child.then(() => {
        throw new Error('Development watcher stopped')
      }),
    ),
  ])
  process.exit(0)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main()
