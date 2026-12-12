import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { createHash } from 'node:crypto'

export const digest = data => createHash('sha256').update(data).digest('hex')
const safe = text => String(text).replace(/[`|<>@\r\n\t]/g, ' ').slice(0, 100)
const show = value => value == null ? '—' : safe(value)
const fields = ['新增', '删除', '同码换词', '调权', '规则调整']
const stringify = JSON.stringify

export function compare(before, after) {
  const counts = fields.map(() => 0)
  const rows = []
  function record(index, category, key, old, next) {
    counts[index]++
    rows.push([fields[index], category, key, show(old), show(next)])
  }
  function pairs(category, a, b, type) {
    for (const key of new Set([...a.keys(), ...b.keys()])) {
      const left = a.get(key), right = b.get(key)
      if (stringify(left) === stringify(right)) continue
      const change = type === 'rule' ? 4 : !a.has(key) ? 0 : !b.has(key) ? 1 :
        type === 'weight' || left[0] === right[0] ? 3 : 2
      record(change, category, key, left, right)
    }
  }
  const words = x => new Map(Object.values(x.dictionary ?? {}).flat())
  const entries = x => new Map(Object.entries(x ?? {}))
  const phrases = x => new Map(Object.entries(x.phrases ?? {}).map(([k, v]) => [k, [v]]))
  const aliases = x => new Map((x.groups ?? []).flatMap(g => Object.entries(g.aliases ?? {})))
  const terms = x => new Map((x.groups ?? []).flatMap(g => g.names.map(n => [n, g.cues])))
  const contexts = x => new Map(Object.entries(x.collocations ?? {})
    .flatMap(([word, cues]) => Object.entries(cues).map(([cue, weight]) => [word + ' · ' + cue, weight])))
  pairs('英文词', words(before), words(after), 'weight')
  pairs('短语', phrases(before), phrases(after))
  pairs('专名', terms(before), terms(after), 'rule')
  pairs('纠错', aliases(before), aliases(after), 'rule')
  pairs('搭配', contexts(before), contexts(after), 'rule')
  pairs('拼音', entries(before.supplement), entries(after.supplement))
  if (stringify(before.model) !== stringify(after.model))
    record(4, '排序参数', '权重或阈值', digest(stringify(before.model ?? null)).slice(0, 10),
      digest(stringify(after.model ?? null)).slice(0, 10))
  return { counts, rows }
}

export function inventory(read) {
  const root = 'lexicon/v2/'
  const pub = JSON.parse(read(root + 'latest.json'))
  const packs = JSON.parse(read(root + 'industry/catalog.json'))
  return [{...pub, name: '公共词库', id: 'public'}, ...packs].map(info => {
    const { id, version, size, sha256, name } = info
    if (!/^[a-z]{3,16}$/.test(id) || !Number.isSafeInteger(version) || version <= 0)
      throw Error('词包目录无效')
    const path = root + (id === 'public' ? '' : 'industry/' + id + '/') + version + '.json'
    return {id, name: safe(name), version, sha256, load() {
      const file = read(path)
      if (file.length !== size || digest(file) !== sha256) throw Error('词包校验失败 · ' + name)
      return JSON.parse(file)
    }}
  })
}

export function changes(ref) {
  if (!/^[0-9a-f]{40}$/.test(ref)) throw Error('缺少基准版本')
  const previous = inventory(file => execFileSync('git', ['show', ref + ':' + file], {maxBuffer: 5000000}))
  const current = inventory(file => readFileSync(file))
  if (previous.some(old => !current.some(p => p.id === old.id))) throw Error('缺少历史词包')
  const tables = [], details = [], risks = []
  const totals = fields.map(() => 0)
  const sources = new Set()
  for (const pack of current) {
    const old = previous.find(p => p.id === pack.id)
    if (old?.sha256 === pack.sha256) continue
    if (old && pack.version <= old.version) throw Error('词包版本没有递增')
    const a = old?.load() ?? {}, b = pack.load()
    const {counts, rows} = compare(a, b)
    const names = new Set([...(a.sources ?? []), ...(b.sources ?? [])].map(source => source.name))
    for (const name of names) {
      const prev = a.sources?.find(x => x.name === name)
      const next = b.sources?.find(x => x.name === name)
      if (prev?.sha256 !== next?.sha256 || prev?.license !== next?.license) {
        const label = src => src ? safe(src.license) + ' · ' + src.sha256.slice(0,10) : '—'
        sources.add(`- ${safe(name)}　${label(prev)} → ${label(next)}`)
      }
    }
    counts.forEach((v, i) => { totals[i] += v })
    tables.push([pack.name, `${old?.version ?? '—'} → ${pack.version}`, ...counts])
    for (const change of rows) {
      details.push([pack.name, ...change])
      if (['同码换词','规则调整'].includes(change[0])) risks.push(change)
    }
  }
  if (!tables.length) return null
  const examples = [...risks.slice(0, 6), ...details.filter(r => r[1] === '删除').slice(0, 2).map(r => r.slice(1)),
    ...details.filter(r => r[1] === '新增').slice(0, 3).map(r => r.slice(1))]
  const summary = [
    '## 本次变化', '',
    `**新增 ${totals[0]}**　删除 ${totals[1]}　同码换词 ${totals[2]}　调权 ${totals[3]}　规则调整 ${totals[4]}`,
    '', '| 词库 | 版本 | ' + fields.join(' | ') + ' |', '|---|---|---:|---:|---:|---:|---:|',
    ...tables.map(cells => '| ' + cells.join(' | ') + ' |'), '',
    '各包单独计数，跨包的同一个词可能出现多次。', '',
    risks.length ? `**优先复核 ${risks.length} 项**　同音换词、专名纠错或排序变化可能影响原来的输入。` :
      '未发现同码换词或规则调整，仍需抽查新词和删除项。', '',
    ...examples.map(([kind, group, key, a, b]) => `- ${kind} · ${group}　\`${safe(key)}\`　\`${a}\` → \`${b}\``),
    '', '### 来源核对', '', ...(sources.size ? sources : ['原料摘要和许可标识未变化。'])
  ].join('\n')
  const tsv = [['词库','变化','类别','键','原值','新值'], ...details]
    .map(row => row.map(x => String(x).replace(/[\n\r\t]/g, ' ').replace(/^[=+\-@]/, "'$&")).join('\t')).join('\n')
  return {summary, tsv}
}

export function metrics(text) {
  const samples = [...text.matchAll(/([a-z]+|公共词库)　\d+ 条　首选 (\d+)\/(\d+)　前五 (\d+)\/\d+/g)]
  const total = col => samples.reduce((sum, m) => sum + Number(m[col]), 0)
  const stats = text.match(/(\d+) 条\s+(\d+) 键\s+P95 ([\d.]+) ms\s+P99 ([\d.]+) ms\s+峰值 RSS ([\d.]+) MiB/)
  const learning = [...text.matchAll(/(个人选词|其中写入) (\d+) 次\s+P50 [\d.]+ ms\s+P95 ([\d.]+) ms\s+P99 ([\d.]+) ms\s+最长 ([\d.]+) ms/g)]
  const correction = text.match(/成稿准确率 ([\d.]+%（\d+\/\d+）)\s+误改率 ([\d.]+%（\d+\/\d+）)/)
  return [
    samples.length && `- 词库抽测　首选 ${total(2)}/${total(3)}　前五 ${total(4)}/${total(3)}`,
    stats && `- ${stats[2]} 次按键　P95 ${stats[3]} ms　P99 ${stats[4]} ms　峰值内存 ${stats[5]} MiB`,
    ...learning.map(([, label, count, p95, p99, max]) =>
      `- ${label} ${count} 次　P95 ${p95} ms　P99 ${p99} ms　最长 ${max} ms`),
    correction && `- 文字纠错　成稿准确率 ${correction[1]}　误改率 ${correction[2]}`
  ].filter(Boolean).join('\n')
}
