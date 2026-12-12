import { digest } from './report.mjs'
import { repo } from './proposal.mjs'

export const bot = 'github-actions[bot]'
export const link = 'https://github.com/' + repo
export const title = {public: '公共词库初审', industry: '行业词库初审', release: '词库发布审核'}
const strip = s => s.replace(/\r\n/g, '\n').trim()
const header = /^<!-- qingtype:1 (public|industry|release) ([a-f0-9]{40}) ([a-f0-9]{40}) (\d+) (\d+) -->\n/
export function seal(kind, sha, base, run, artifact, body) {
  const report = strip(`<!-- qingtype:1 ${kind} ${sha} ${base} ${run} ${artifact} -->\n${body}`)
  const formal = kind === 'release'
  const step = formal ? '批准发布' : '送交复测'
  const action = formal ? '我已核对来源许可、变化和测试结果，同意将本次词库发给用户。' :
    '我已核对来源许可和变化，同意云端复测。通过后提交到 main，正式发布另行确认。'
  return report + '\n\n## 我的决定\n\n' + action +
    '\n\n复制下一行，在本报告下单独评论。\n\n```text\n' + step + ' ' + digest(report).slice(0, 12) +
    '\n```\n\n需要修改时，评论 `驳回修改`，可在后面加空格和原因。仅 aifllow 的新评论有效。'
}

export function decision(event, {actor, triggering, sha, base}) {
  const {issue, comment, sender, repository} = event
  const owner = repository.owner
  if (repository.full_name !== repo || owner.login !== 'aifllow' || actor !== owner.login ||
      triggering !== actor || sender.id !== owner.id || comment.user.id !== owner.id ||
      event.action !== 'created' || issue.pull_request || issue.state !== 'open' ||
      issue.user.login !== bot || comment.created_at !== comment.updated_at)
    throw Error('仅仓库所有者可在未结案的审核报告下作决定')
  const text = strip(issue.body)
  const match = text.match(header)
  if (!match) throw Error('缺少报告编号')
  const [, kind, candidate, previous, run, artifact] = match
  const original = text.split('\n\n## 我的决定\n\n')[0].slice(match[0].length)
  if (text !== seal(kind, candidate, previous, run, artifact, original)) throw Error('报告有变动')
  const command = strip(comment.body)
  const common = {kind, run, artifact, candidate, previous}
  if (/^驳回修改(?: [^\r\n]+)?$/.test(command)) return {...common, action:'reject'}
  if (candidate !== sha || previous !== base) throw Error('版本已变化，请以最新报告为准')
  const formal = kind === 'release'
  const prefix = formal ? '批准发布 ' : '送交复测 '
  if (command !== prefix + digest(text.split('\n\n## 我的决定\n\n')[0]).slice(0,12))
    throw Error('确认口令与报告不匹配')
  return {...common, action: formal ? 'publish' : 'stage'}
}
