import { execFile } from 'node:child_process'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { expect, it, onTestFinished } from 'vitest'
import { pnpmInvocation } from '../../scripts/command/pnpm.mjs'

const run = promisify(execFile)

it('summarizes the commits after the most recent published stable ancestor', async () => {
  const cwd = await mkdtemp(join(tmpdir(), 'mcp-release-notes-'))
  onTestFinished(() => rm(cwd, { recursive: true, force: true }))
  const git = (...args) => run('git', args, { cwd, windowsHide: true })
  const commit = (subject) =>
    git(
      '-c',
      'user.name=Release Fixture',
      '-c',
      'user.email=fixture@example.invalid',
      '-c',
      'commit.gpgSign=false',
      'commit',
      '--quiet',
      '--allow-empty',
      '-m',
      subject,
    )
  await git('init', '--quiet', '--initial-branch=master')
  await commit('feat: First delivery')
  await git('tag', 'v0.1.0')
  await commit('fix: Prior release change')
  await git('tag', 'v0.2.0')
  await commit('feat(desktop): Connection settings')
  await git('tag', 'v0.3.0')
  await commit('fix: Reconnect after wake')
  await commit('fix: Reconnect after wake')
  await git('checkout', '--quiet', '-b', 'other', 'v0.1.0')
  await commit('feat: Unrelated branch')
  await git('tag', 'v0.4.0')
  await git('checkout', '--quiet', 'master')

  const release = (tag_name, published_at, prerelease = false) => ({
    tag_name,
    published_at,
    prerelease,
    draft: false,
  })
  const history = join(cwd, 'releases.json')
  const env = {
    ...process.env,
    GIT_DIR: join(cwd, '.git'),
    GIT_WORK_TREE: cwd,
    GITHUB_SHA: (await git('rev-parse', 'HEAD')).stdout.trim(),
    GITHUB_SERVER_URL: 'https://github.com',
    GITHUB_REPOSITORY: 'example/mcp-proxy',
    GITHUB_RUN_ID: '123',
  }
  await writeFile(
    history,
    JSON.stringify([
      [release('v0.4.0', '2026-03-01'), release('v0.3.0', '2026-02-22', true)],
      [release('v0.2.0', '2026-02-01'), release('v0.1.0', '2026-01-01')],
    ]),
  )
  const invocation = pnpmInvocation(['-w', '--silent', 'run', 'release:notes', 'v0.5.0', history])
  const notes = async () =>
    (await run(invocation.command, invocation.args, { env, windowsHide: true })).stdout
  const update = await notes()
  expect(update).toContain('### 新功能\n\n- Connection settings')
  expect(update.match(/Reconnect after wake/g)).toHaveLength(1)
  expect(update).toContain('/compare/v0.2.0...v0.5.0')
  expect(update).not.toMatch(/Prior release change|Unrelated branch|First delivery/)

  await writeFile(history, '[[]]')
  const firstRelease = await notes()
  expect(firstRelease).toContain('首次发布')
  expect(firstRelease).toContain('First delivery')
  expect(firstRelease).toContain('/commits/v0.5.0')
})
