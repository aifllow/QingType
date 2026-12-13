import { execFileSync } from 'node:child_process'
import { existsSync, lstatSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname } from 'node:path'
import { digest } from './report.mjs'

export const call = (cmd, ...args) => execFileSync(cmd, args, {encoding: 'utf8', maxBuffer: 32 * 1024 * 1024}).trim()
export const repo = 'aifllow/QingType'
export const api = path => JSON.parse(call('gh', 'api', `repos/${repo}/${path}`))
export const read = file => JSON.parse(readFileSync(file))
export const stable = () => call('git','rev-parse','origin/lexicon-stable')
export const latest = branch => api('git/ref/heads/' + branch).object.sha
const workflows = new Map([
  ['.github/workflows/sources.yml', 'public'],
  ['.github/workflows/trends.yml', 'public'],
  ['.github/workflows/industry.yml', 'industry']
])
export const upstream = path => workflows.get(path)

export function requireRun(run, sha, kind) {
  if (run.head_repository?.full_name !== repo || run.head_branch !== 'main' || run.head_sha !== sha ||
      !kind || upstream(run.path) !== kind || run.conclusion !== 'success' ||
      !['schedule', 'workflow_dispatch'].includes(run.event)) throw Error('来源任务不匹配')
}

export function proposal(runId, kind, sha, expected) {
  const run = api(`actions/runs/${runId}`)
  requireRun(run, sha, kind)
  const name = kind + '-review'
  const items = api(`actions/runs/${runId}/artifacts`).artifacts.filter(a => a.name === name && !a.expired)
  if (!items.length && !expected) return
  if (items.length !== 1 || (expected && String(items[0].id) !== expected)) throw Error('待审包已过期或被替换')
  call('gh', 'run', 'download', String(runId), '--repo', repo, '-n', name, '-D', 'dist/review')
  install(kind, 'dist/review')
  return String(items[0].id)
}

export function install(kind, from, reports = false) {
  const paths = []
  function take(src, dest, sha) {
    const file = from + '/' + src
    const st = lstatSync(file)
    if (!st.isFile() || st.size > 4194304) throw Error('候选文件异常')
    const bytes = readFileSync(file)
    const data = JSON.parse(bytes)
    if (sha && (digest(bytes) !== sha || existsSync(dest))) throw Error('新词包内容或版本冲突')
    mkdirSync(dirname(dest), {recursive: true})
    writeFileSync(dest, bytes)
    paths.push(dest)
    return data
  }
  const industry = kind === 'industry'
  const folder = 'lexicon/v2/' + (industry ? 'industry/' : '')
  const lock = 'examples/' + (industry ? 'industry' : 'words') + '/sources.json'
  const previous = read(lock)
  const next = take('sources.json', lock)
  validateLock(previous, next, kind)
  if (!industry && existsSync(from + '/lock.json')) {
    const file = 'examples/trends/lock.json'
    const old = read(file)
    const incoming = take('lock.json', file)
    validateTrends(old, incoming)
  }
  const manifest = industry ? 'catalog.json' : 'latest.json'
  const old = read(folder + manifest)
  const latest = take(manifest, folder + manifest)
  const items = industry ? latest : [latest]
  if (industry && (items.length !== old.length || new Set(items.map(p => p.id)).size !== old.length))
    throw Error('行业包不完整')
  for (const item of items) {
    const base = industry ? old.find(o => o.id === item.id) : old
    if (!base || item.version !== base.version + 1 || !/^[0-9a-f]{64}$/.test(item.sha256))
      throw Error('词包编号或摘要无效')
    const file = (industry ? base.id + '/' : '') + item.version + '.json'
    const data = take(file, folder + file, item.sha256)
    if (data.version !== item.version) throw Error('编号与目录不符')
  }
  if (reports) {
    take('results.json', 'examples/corpus/results.json')
    take('voice.json', 'examples/quality/voice.json')
  }
  return paths
}

export function validateTrends(old, next) {
  const year = new Date().getUTCFullYear()
  if (Object.keys(next).length !== 2 || Object.keys(next.terms).length !== 4 ||
      !Number.isInteger(next.year) || next.year < Math.max(old.year, year - 1) || next.year > year ||
      !/^https:\/\/raw\.githubusercontent\.com\/re-skylar\/chinese-meme-dict\/[0-9a-f]{40}\/data\/memes\.json$/.test(next.terms.url))
    throw Error('新词来源或年份无效')
  validateLock({terms:old.terms}, {terms:next.terms}, 'public')
}

export function validateLock(old, next, kind) {
  const keys = obj => Object.keys(obj).sort().join('\n')
  const hash = x => /^[a-f0-9]{64}$/.test(x)
  if (keys(old) !== keys(next)) throw Error('来源清单变更')
  if (kind === 'industry') {
    if (keys(old.sha256) !== keys(next.sha256) || ![next.thuocl, next.wanxiang].every(s => /^[a-f0-9]{40}$/.test(s)))
      throw Error('来源版本无效')
    for (const key of Object.keys(old.sha256)) {
      if (!hash(next.sha256[key]) || (!key.includes('.') && old.sha256[key] !== next.sha256[key]))
        throw Error('授权文件变更')
    }
  } else if (kind === 'public') {
    const template = url => url.replace(/\/[0-9a-f]{40}\//, '/')
    for (const [key, a] of Object.entries(old)) {
      const b = next[key]
      if (a.name !== b.name || a.license !== b.license || !hash(b.sha256) || template(a.url) !== template(b.url))
        throw Error('词表地址或许可变更')
    }
  } else throw Error('未知词库')
}
