# 行业词库

写财报时常打「资产负债表」和「市盈率」，到「词库」里下载「金融财经」就够了。暂时用不到可以关掉开关，也可以移除。行业词只参与键盘候选，不能凭一次同音就改写听写原文。

轻言用基础词库处理日常输入，[公共词库](sources.md)补充常用专名和搭配。行业包按需下载，[个人习惯](learning.md)留在本机。构建行业包用不到用户的选词记录和录音。

## 词从哪里来

| 来源 | 取用与处理 | 许可 |
| --- | --- | --- |
| [THUNLP · 清华开放中文词库](https://github.com/thunlp/THUOCL/tree/a30ce79d895d01ab5132a5c74c29703ff7efb4cc/data) | 从十份分类词表提取词和文档频次，去重、补音、换算权重 | [MIT 全文与版权声明](licenses/THUOCL.txt) |
| [amzxyz · 万象](https://github.com/amzxyz/rime-wanxiang-data/tree/216495b15990cb5402078dfdd6d1a499c7b5a788/dicts) | 用字表和整词读音核对拼音，从基础表与专业表补词，去声调、合并、重新排序。仅取[授权范围](https://github.com/amzxyz/rime-wanxiang-data/blob/216495b15990cb5402078dfdd6d1a499c7b5a788/LICENSE-SCOPE.md)内的数据 | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |

[来源清单](../examples/industry/sources.json)锁定上游提交、文件和 SHA-256。每个包也保留来源、许可和文件摘要。再次分发请保留署名、许可和改动说明。

## 怎样选词

按上游分类和[补词规则](../examples/industry/patterns.tsv)整理出 12 个包。工作常用的有信息技术、金融财经、法律事务、临床医学、药品名称、化学、汽车。其他包涵盖餐饮美食、动植物、成语、地名、历史与人物。

- 收 3 至 16 个汉字的词。[筛选规则](../examples/industry/filter.rs)去掉重复项、常见残句、宣传语和错类词。比如「智能手机芯片」和「布洛芬片」都以「片」结尾，药品包要排除前者。每包最多 3 万条。同一个词可能适合多个领域。
- 先查整词，再逐字核音。缺少整词读音时，每个字去掉声调后都只有一种读法才补音。人工核过的读音写入[共用修正表](../examples/words/readings.tsv)，例如「多行注释」的「行」读 háng。读音仍有歧义就跳过。
- 同一包内若拼音相同，第一名的分数至少要达到第二名的四倍才保留。上游频次只用来排初始顺序，旧地名和旧称仍需抽查。

## 怎样更新

[行业词库任务](../.github/workflows/industry.yml)每月检查一次上游，也可手动运行并勾选「检查上游更新并生成待审包」。许可文件或授权范围有变化就停下。词表有变化时先跑按键抽测。通过后生成 `industry-review`，附上实测结果和新增、删除、同码换词、调权明细。任务只有读取权限。

1. 核对来源、署名和差异，优先看同码换词。改规则时把[应当命中的词](../examples/industry/checks.tsv)和[不该收录的例子](../examples/industry/rejected.tsv)都补上，重新生成。
2. 在提议变更的分支更新 `examples/industry/sources.json`，把各包新编号的 JSON 和 `catalog.json` 放进 `lexicon/v2/industry/`。旧编号保留原样。
3. 合并请求和主分支都要从锁定的原料重建，逐字节比对词包和目录。再看[输入实测](verification.md)中的候选命中、误改、延迟和内存。抽样结果只代表测过的用例。
4. 由审核人核对同一次提交的报告和实际改动，在[词库审核中心](promotion.md)确认后，才送到稳定分支。

## 本地复现

在仓库根目录运行。首次下载需要 `wget`，缓存齐全后可以离线重建。把示例中的 `1` 换成待核对的行业包版本，输出目录留空。

```sh
cargo run --release --locked --example industry -- build 1 dist/industry-input dist/industry-build
cargo run --release --locked --example industry -- check 1 dist/industry-input lexicon/v2/industry
cargo run --release --locked --example typing -- --packs dist/industry-build
```

检查上游新版本时换一个空缓存目录，使用下一个版本号。有变化才会生成目录和差异表。

```sh
cargo run --release --locked --example industry -- refresh 2 dist/industry-new dist/proposal
if test -f dist/proposal/catalog.json; then
    examples/industry/compare lexicon/v2/industry dist/proposal
fi
```
