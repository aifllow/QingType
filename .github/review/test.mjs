import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, mkdirSync, writeFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { bot, decision, seal } from './decision.mjs'
import { compare, metrics, digest, inventory } from './report.mjs'
import { read, install, repo, requireRun, validateLock, validateTrends } from './proposal.mjs'

const sha = 'a'.repeat(40), base = 'b'.repeat(40)
const who = {actor:'aifllow', triggering:'aifllow', sha, base}
const owner = {id:12, login:'aifllow'}
const fixture = (kind = 'release') => {
  const body = seal(kind,sha,base,kind === 'release' ? '0' : '9','4','## 中文报告\n\n许可及测试结果')
  return {
    repository:{full_name:repo,owner}, action:'created', sender:owner,
    issue:{user:{login:bot},body,state:'open'},
    comment:{user:owner, body:body.split('```text\n')[1].split('\n')[0],created_at:1,updated_at:1}
  }
}

test('初审只能复测，正式审核才可发布', () => {
  for (const kind of ['public','industry','release']) {
    const event = fixture(kind)
    assert.equal(decision(event,who).action,kind === 'release' ? 'publish' : 'stage')
    event.comment.body = event.comment.body.replace('送交复测','批准发布') + ' '
    if (kind !== 'release') assert.throws(() => decision(event,who))
    event.comment.body = '驳回修改 请核对读音'
    assert.equal(decision(event,who).action,'reject')
  }
})

test('忽略代审、编辑、无关讨论、过期提交和复用的口令', () => {
  for (const change of [{actor:'other'}, {triggering:'other'}, {sha:base}, {base:sha}])
    assert.throws(() => decision(fixture(), {...who,...change}))
  for (const mutate of [
    e => e.comment.user = {id:1}, e => e.sender = {id:2}, e => e.action = 'edited',
    e => e.issue.state = 'closed', e => e.issue.pull_request = {},
    e => e.issue.user.login = 'other', e => e.repository.full_name = 'other/QingType',
    e => e.comment.updated_at = 3, e => e.issue.body = e.issue.body.replace('许可','改写'),
    e => e.comment.body = '批准发布', e => e.comment.body += '\n还有别的意见',
    e => e.comment.body = '驳回修改后批准发布', e => e.comment.body = fixture('public').comment.body
  ]) {
    const e = fixture()
    mutate(e)
    assert.throws(() => decision(e, who))
  }
})

test('区分扩词、删除、同音替换、词频与语境规则', () => {
  const old = {supplement:{a:['旧',1], b:['删',1], c:['调',2]}, dictionary:{x:[['Git',2]]}}
  const next = {supplement:{a:['新',1], d:['增',1], c:['调',3]}, dictionary:{x:[['Git',1]]},
    groups:[{names:['GitHub'],aliases:{githop:'GitHub'},cues:['仓库']}]}
  assert.deepEqual(compare(old, next).counts,[1,1,1,2,2])
  assert.equal(compare(next,next).rows.length,0)
  assert.match(metrics('公共词库　3128 条　首选 61/64　前五 64/64\nchemistry　3 条　首选 1/3　前五 3/3'),/首选 62\/67/)
  assert.match(metrics('其中写入 123 次　P50 0.1 ms　P95 1.4 ms　P99 3.1 ms　最长 4.0 ms'),/其中写入 123 次.*最长 4.0 ms/)
  assert.equal(metrics('没有统计数据'),'')
})

test('仅采用本仓库主分支成功的上游检测包', () => {
  const run = {head_repository:{full_name:repo},head_branch:'main',head_sha:sha,path:'.github/workflows/industry.yml',conclusion:'success',event:'schedule'}
  requireRun(run,sha,'industry')
  const trends = {...run, path:'.github/workflows/trends.yml'}
  requireRun(trends,sha,'public')
  assert.throws(() => requireRun(trends,sha,'industry'))
  assert.throws(() => requireRun({...trends, event:'pull_request'},sha,'public'))
  for (const change of [{head_repository:{full_name:'fork'}},{head_sha:base},{head_branch:'temp'},
    {path:'fake'},{conclusion:'failure'},{event:'pull_request'}])
    assert.throws(() => requireRun({...run,...change},sha,'industry'))
})

test('新词来源必须固定到提交，禁止回退年份、冒用署名或修改许可', () => {
  const year = new Date().getUTCFullYear()
  const old = {...read('examples/trends/lock.json'), year}
  validateTrends(old, structuredClone(old))
  for (const change of [x => x.year--, x => x.year++, x => x.terms.name = 'other',
    x => x.terms.license = 'unknown', x => x.terms.sha256 = '123', x => x.extra = 'other',
    x => x.terms.url = x.terms.url.replace(/[a-f0-9]{40}/,'main')]) {
    const next = structuredClone(old)
    change(next)
    assert.throws(() => validateTrends(old, next))
  }
})

test('上游更新不允许改授权范围、站点或许可证', () => {
  for (const kind of ['public','industry']) {
    const old = read(kind === 'public' ? 'examples/words/sources.json' : 'examples/industry/sources.json')
    const next = structuredClone(old)
    validateLock(old,next,kind)
    if (kind === 'industry') next.sha256.scope = 'b'.repeat(64)
    else next['it.txt'].url = 'https://other.invalid'
    assert.throws(() => validateLock(old,next,kind))
  }
})

test('只装入编号连续且摘要匹配的候选，不带入额外文件', () => {
  const root = process.cwd()
  const dir = mkdtempSync(join(tmpdir(),'qingtype-review-'))
  const sources = read('examples/words/sources.json')
  const lock = read('examples/trends/lock.json')
  try {
    process.chdir(dir)
    for (const path of ['incoming','examples/words','examples/trends','lexicon/v2/industry']) mkdirSync(path,{recursive:true})
    for (const dest of ['incoming','examples/words']) writeFileSync(dest+'/sources.json', JSON.stringify(sources))
    writeFileSync('incoming/3.json','{"version":3}')
    writeFileSync('incoming/other','x')
    writeFileSync('lexicon/v2/latest.json','{"version":2}')
    writeFileSync('lexicon/v2/industry/catalog.json','[]')
    writeFileSync('incoming/latest.json', JSON.stringify({version:3,size:13,sha256:digest('{"version":3}')}))
    assert.deepEqual(install('public','incoming'),['examples/words/sources.json','lexicon/v2/latest.json','lexicon/v2/3.json'])
    assert.equal(inventory(file => Buffer.from(JSON.stringify(read(file))))[0].load().version,3)
    assert.throws(() => install('public','incoming'))
    const next = {...lock, year:new Date().getUTCFullYear()}
    writeFileSync('examples/trends/lock.json',JSON.stringify(lock))
    writeFileSync('incoming/lock.json',JSON.stringify(next))
    writeFileSync('incoming/4.json','{"version":4}')
    writeFileSync('incoming/latest.json', JSON.stringify({version:4,size:13,sha256:digest('{"version":4}')}))
    assert.deepEqual(install('public','incoming'),['examples/words/sources.json','examples/trends/lock.json','lexicon/v2/latest.json','lexicon/v2/4.json'])
    assert.deepEqual(read('examples/trends/lock.json'), next)
    writeFileSync('lexicon/v2/latest.json','{"version":2}')
    writeFileSync('incoming/latest.json', JSON.stringify({version:3,size:13,sha256:digest('{"version":3}')}))
    writeFileSync('incoming/3.json','{"version":4}')
    assert.throws(() => install('public','incoming'))
  } finally {
    process.chdir(root)
    rmSync(dir,{recursive:true})
  }
})
