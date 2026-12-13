import { appendFileSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { spawnSync } from 'node:child_process'
import { changes, metrics } from './report.mjs'
import { bot, decision, link, seal, title } from './decision.mjs'
import { api, call, install, latest, proposal, read, repo, stable, upstream } from './proposal.mjs'

const env = process.env
const event = read(env.GITHUB_EVENT_PATH)
const sha = env.GITHUB_SHA
const base = stable()
const runLink = id => `${link}/actions/runs/${id}`
const note = s => appendFileSync(env.GITHUB_STEP_SUMMARY, s + '\n')
const output = (key, value) => appendFileSync(env.GITHUB_OUTPUT, key + '=' + value + '\n')
const gh = (...args) => call('gh', ...args, '--repo', repo)
const current = () => {
  if (latest('main') !== sha || latest('lexicon-stable') !== base)
    throw Error('主分支或稳定版已更新，需要重新核对')
}
function reportIssue(subject, body) {
  if (env.PREVIEW === 'true') return
  const previous = JSON.parse(gh('issue','list','--state','all','--author',bot,'--limit','200','--json','title,url'))
    .find(i => i.title === subject)
  if (previous) return note('已有报告　' + previous.url)
  current()
  note(gh('issue', 'create', '-a', 'aifllow', '-t', subject, '-b', body))
}

function baseline() {
  const statuses = api('commits/' + base + '/status').statuses
  const audit = statuses.find(s => s.context === 'lexicon/review' && s.state === 'success')
  const catalog = read('lexicon/v2/industry/catalog.json')
  const pub = read('lexicon/v2/latest.json')
  const message = [
    '## 词库审核中心', '',
    '当前主分支与稳定版的词库一致，无需批准发布。', '',
    '**公共词库**　第 ' + pub.version + ' 版　　**行业词库**　' + catalog.length + ' 包 · ' +
      catalog.reduce((n, item) => n + item.count, 0).toLocaleString('zh-CN') + ' 条', '',
    '[待办与初审](' + link + '/issues?q=is%3Aissue+is%3Aopen+assignee%3Aaifllow+in%3Atitle+%E8%AF%8D%E5%BA%93)',
    audit ? ' · [上次发布](' + audit.target_url + ')' : '', ' · [审核说明](' + link + '/blob/main/docs/promotion.md)'
  ]
  note(message.join('\n'))
}

function review() {
  const trigger = event.workflow_run
  if (trigger && (trigger.head_repository?.full_name !== repo || trigger.head_branch !== 'main' ||
      trigger.head_sha !== sha || !['push','schedule','workflow_dispatch'].includes(trigger.event))) return
  let kind = 'release', artifact = '0', evidence = '', data = ''
  const type = trigger && trigger.event !== 'push' && upstream(trigger.path)
  if (type && trigger.conclusion === 'failure') {
    const body = `[上游检查失败，查看原因](${trigger.html_url})。请先核对下载、授权范围和测试结果。本次没有发布入口。`
    note(body)
    reportIssue(`[词库] 上游检查暂停 · ${trigger.name} · ${sha.slice(0,10)}`, body)
    return
  }
  if (type && trigger.conclusion === 'success') {
    const id = proposal(trigger.id, type, sha)
    if (id) {
      kind = type
      artifact = id
      data = readFileSync('dist/review/typing.txt','utf8')
      evidence = `[候选包与抽测记录](${trigger.html_url}) · 文件保留 21 天`
      if (trigger.path.endsWith('/trends.yml'))
        evidence += `\n\n[新词观察清单](${trigger.html_url}#artifacts)　下载 trends-observations 查看二字词、长词和读音冲突。这些词没有加入候选包。`
    }
  }
  const formal = kind === 'release'
  const delta = changes(formal ? base : sha)
  if (!delta) return formal ? baseline() : note('上游文件变化，但没有可供审核的词包。')
  if (formal) {
    const result = spawnSync('packaging/promote-dictionary', ['--checks'],
      {encoding: 'utf8', env:{...env, CANDIDATE:sha}})
    if (result.status !== 0) {
      note('## 暂不能发布\n\n' + result.stderr)
      if (trigger?.conclusion === 'failure') reportIssue(`[词库] 测试未通过 · ${sha.slice(0,10)}`,
        `[查看失败的检查](${trigger.html_url})。请修正后重测，本次没有发布入口。`)
      return
    }
    const urls = result.stdout.trim().split('\n')
    const tests = ['键盘与纠错', '合成语音', '来源与重建']
    if (urls.length !== tests.length) throw Error('缺少实测链接')
    evidence = urls.map((url, i) => `[✓ ${tests[i]}](${url})`).join('　')
    data = gh('run','view',urls[0].split('/').at(-1),'--log')
  }
  const measurements = metrics(data)
  if (!measurements) throw Error('无法读取候选实测结果')
  const trendScore = data.match(/新词前五 \d+\/\d+ → \d+\/\d+　首选变化 \d+/)
  if (trendScore) evidence += '\n\n' + trendScore[0] + '（同一引擎，关闭个人学习和行业词库）'
  const audit = `${link}/blob/${sha}/docs/`
  const issueTitle = `[词库] ${title[kind]} · ${sha.slice(0,10)}` + (formal ? '' : ' · ' + artifact)
  const corpus = read('examples/corpus/results.json')
  const validation = ['validation','tai','aishell','zh'].map(k => corpus[k])
  const quality = formal ? `- 真人语料　${validation.reduce((n,v)=>n+v.samples,0)} 条　原本正确、改后出错 ${validation.reduce((n,v)=>n+v.damaged,0)} 条` :
    '- 送交复测后检查真人录音和合成语音。'
  const lines = [`[主分支 ${sha.slice(0,10)}](${link}/commit/${sha}) · [稳定版](${link}/tree/${base}/lexicon/v2) · [完整差异表](${runLink(env.GITHUB_RUN_ID)}#artifacts)`,
    '', delta.summary, '', '## 校验与实测', '',
    `[公共来源](${audit}sources.md) · [新词](${audit}trends.md) · [行业许可](${audit}industry.md) · [语料说明](${audit}corpus.md)`, '',
    evidence, '', measurements, quality, '', '抽样成绩只代表本次用例，请重点核对同音词、专名和误改。']
  const body = seal(kind,sha,base,formal ? '0' : String(trigger.id),artifact,lines.join('\n'))
  mkdirSync('dist/reports',{recursive:true})
  writeFileSync('dist/reports/changes.tsv', delta.tsv)
  writeFileSync('dist/reports/report.md', body)
  writeFileSync('dist/reports/title.txt', issueTitle)
  note(body)
  output('ready','true')
}

function verify() {
  const {issue,comment} = event
  const live = api('issues/' + issue.number)
  const answer = api('issues/comments/' + comment.id)
  if (live.state !== 'open' || live.body !== issue.body || answer.body !== comment.body ||
      answer.updated_at !== comment.updated_at || answer.id !== comment.id) throw Error('报告或评论已更新')
  const result = decision(event,{actor:env.GITHUB_ACTOR,triggering:env.GITHUB_TRIGGERING_ACTOR,sha,base})
  if (result.action !== 'reject') current()
  for (const [key, value] of Object.entries(result)) output(key,value)
  return result
}

switch (process.argv[2]) {
  case 'report': review(); break
  case 'notify': reportIssue(readFileSync('dist/reports/title.txt','utf8'),readFileSync('dist/reports/report.md','utf8')); break
  case 'decision': verify(); break
  case 'prepare': {
    const {kind,run,artifact,action} = verify()
    if (action !== 'stage') throw Error('未批准复测')
    proposal(run,kind,sha,artifact)
    break
  }
  case 'commit': {
    const {kind,action} = verify()
    if (action !== 'stage') throw Error('未批准合入')
    gh('run','download',env.GITHUB_RUN_ID,'-n','verified-' + env.GITHUB_RUN_ATTEMPT,'-D','dist/verified')
    const files = install(kind,'dist/verified',true)
    call('examples/corpus/verify','--check')
    call('examples/quality/voice','--check')
    call('git','add','--',...files)
    call('git','-c','user.name=github-actions[bot]','-c','user.email=41898282+github-actions[bot]@users.noreply.github.com',
      'commit','-m',`更新${title[kind].replace('初审','')}候选 · #${event.issue.number}`)
    current()
    call('git','push','origin','HEAD:refs/heads/main')
    for (const flow of ['check','industry','voice']) gh('workflow','run',flow+'.yml','--ref','main')
    break
  }
  default: throw Error('未知操作')
}
