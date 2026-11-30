/** Build the release body from the Git history since the previous published tag. */
import { execFileSync, spawnSync } from 'node:child_process'
import { readFile } from 'node:fs/promises'
import { resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

const stableTag = /^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/
const maxChangesPerSection = 5
const sectionNames = ['不兼容变更', '新功能', '修复', '打包与维护']

function git(...args) {
  return execFileSync('git', args, { encoding: 'utf8' }).trim()
}

function previousTag(releases, revision) {
  const candidates = releases
    .filter(
      (entry) =>
        !entry.draft && !entry.prerelease && entry.published_at && stableTag.test(entry.tag_name),
    )
    .sort((a, b) => b.published_at.localeCompare(a.published_at))
  for (const { tag_name: tag } of candidates) {
    const ref = `refs/tags/${tag}`
    const check = spawnSync('git', ['merge-base', '--is-ancestor', ref, revision])
    if (check.status === 0) return tag
    if (check.status !== 1) throw new Error(`Cannot verify the history of published tag ${tag}`)
  }
}

function markdownText(text) {
  const escaped = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '@': '&#64;' }
  return text.replace(/[&<>@]/g, (character) => escaped[character]).replace(/[\\`*_[\]~]/g, '\\$&')
}

function summarize(subjects) {
  const groups = sectionNames.map(() => new Set())
  for (const subject of subjects.split('\n').filter(Boolean)) {
    const conventional = /^([a-z]+)(?:\([^)]+\))?(!)?:\s+(.+)$/.exec(subject)
    const [, type, breaking, text] = conventional ?? []
    const group = breaking ? 0 : type === 'feat' ? 1 : type === 'fix' || type === 'perf' ? 2 : 3
    groups[group].add(text ?? subject)
  }

  return groups.flatMap((group, index) => {
    if (!group.size) return []
    const changes = [...group]
      .slice(0, maxChangesPerSection)
      .map((text) => '- ' + markdownText(text))
    const omitted = group.size - changes.length
    if (omitted) changes.push(`- 其余 ${omitted} 项见完整变更。`)
    return [`### ${sectionNames[index]}`, '', ...changes, '']
  })
}

async function main() {
  const [tag, releasesFile] = process.argv.slice(2)
  const { GITHUB_SHA, GITHUB_SERVER_URL, GITHUB_REPOSITORY, GITHUB_RUN_ID } = process.env
  if (!stableTag.test(tag ?? '') || !releasesFile || !/^[0-9a-f]{40}$/.test(GITHUB_SHA ?? ''))
    throw new Error('Use release-notes.mjs <tag> <releases-json> with the release GITHUB_SHA')
  if (!GITHUB_SERVER_URL || !GITHUB_REPOSITORY || !GITHUB_RUN_ID)
    throw new Error('Missing GitHub repository or run context')

  const releases = JSON.parse(await readFile(releasesFile, 'utf8')).flat()
  if (releases.some((entry) => entry.tag_name === tag))
    throw new Error(`GitHub Release ${tag} already exists`)
  const previous = previousTag(releases, GITHUB_SHA)
  const revision = previous ? `refs/tags/${previous}..${GITHUB_SHA}` : GITHUB_SHA
  const notes = summarize(git('log', '--no-merges', '--format=%s', revision, '--'))
  const repo = `${GITHUB_SERVER_URL}/${GITHUB_REPOSITORY}`
  const changes = previous ? `${repo}/compare/${previous}...${tag}` : `${repo}/commits/${tag}`
  const body = [
    previous ? `## ${previous} → ${tag} 更新摘要` : `## ${tag} 首次发布`,
    '',
    ...(notes.length ? notes : ['本次发布范围内没有新的提交。', '']),
    `[完整变更](${changes}) · [验收记录](${repo}/actions/runs/${GITHUB_RUN_ID})`,
    '',
    '请按操作系统和架构选择安装包。DSH 插件请解压安装归档并参照其中的 README。',
    '',
  ]
  process.stdout.write(body.join('\n'))
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href)
  await main()
