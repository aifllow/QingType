# 给轻言加个词

「量子计算」人人都能用，可以收进公共词库。只在你的团队里用的名字，放进「词库 → 共享专名」更合适。

轻言还会每周查找[新的流行用语](trends.md)。候选通过测试和审核后，才随公共词库发布。

## 加短语和专名

编辑 [entries.json](../examples/words/entries.json)。短语按全拼查找，专名按语境校对。比如

```json
{
  "phrases": {"liangzijisuan": "量子计算"},
  "groups": [
    {"names": ["GeoGebra"], "cues": ["几何", "函数图像"], "aliases": {"geogebrae": "GeoGebra"}}
  ]
}
```

- 短语用 4 至 96 个小写字母，对应 2 至 16 个汉字。
- 专名保留标准大小写，限 2 至 32 个英文字母。语境词限 2 至 16 个汉字或英文字母，也可用两个 2 至 8 字母的英文词。
- 误认写法对应同组专名，限 4 至 32 个英文字母，不区分大小写，可拆为两个词。给[回归集](../examples/quality/correction.tsv)补一句容易误改的反例。原句和预期结果用 Tab 隔开。

## 在本机验证

读过[上游说明](sources.md)后，在仓库根目录执行。将示例中的 3 换成下一个版本号。原料已有缓存时可省略 `--fetch`。

```sh
cargo run --release --locked --example build_words -- --fetch
cargo run --release --locked --example lexicon -- 3 dist/research15/words.json examples/words/score.json
cargo test --release --locked --all-targets
cargo run --release --locked --example typing
cargo run --release --locked --example typing -- --packs lexicon/v2/industry
```

构建器从已冻结的首版、手工词条和上游词表生成完整词库。每包上限 4 MiB。[清单](../lexicon/v2/latest.json)包含版本、字节数和 SHA-256。排序参数随公共词库更新，行业词库有[独立的构建工具](industry.md)。

提交前还要完成[真人回放](corpus.md)与[合成语音检查](verification.md)。旧版使用的 `lexicon/1.json` 和 `lexicon/latest.json` 保持不变。已发布的编号文件不覆盖，撤回词条也要用新编号。

## 送到用户手中

合入 `main` 后仍是候选。维护者对同一次提交核对来源、许可、词条和实测结果，再按[词库审核中心](promotion.md)发布到 `lexicon-stable`。轻言 1.5 起只从这里获取词库。下载中断或校验失败会继续用原来的版本。
