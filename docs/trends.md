# 新词怎样进轻言

「活人感」有年份，也查得到整词读音，能送审。「氛围编程」同样有据可查，先留在观察清单。旧版轻言会把四字以上的补充词直接放到首位，容易挤掉原来的候选。

[每周检查](https://github.com/aifllow/QingType/actions/workflows/trends.yml)看两份公开词表。年份来自词条标注，权重来自万象。它们能帮我们发现新用法，不能代表实时热度。整个过程用不到你的输入记录。

## 筛选与退出

- 取本年和前两年标注的 2–8 字中文词。按整词核对读音，沿用[读音修订](../examples/words/readings.tsv)和[排除表](../examples/words/exclusions.txt)。缺读音、多音、多词同码、已有短语或公共补充词占用同码的，都不自动补入。
- 目前只送审三字词。二字词同音多，长词涉及旧版排序，都留给人工核对。词条只影响键盘候选，不触发听写替换。
- 公共包里的这组词用 1–30 分。当年、上一年、前年的起分依次为 21、11、1。再加上万象权重以 2 为底取对数的整数部分，最多加 9 分。下一年降档，超期或上游撤词时列为待删除。删除和新增走同一套审核，个人选词记录不受影响。

## 查看与复测

在工作流的附件中下载 `trends-observations`。其中 `observe.tsv` 列出未入选的词和原因。只有实际变化才生成 `public-review`，`trends.tsv` 是本次待审词，`changes.tsv` 列出与主分支相比的增删和调权。附件保留 21 天。

工作流用同一套引擎，关闭个人学习和行业词库，逐条敲入全拼。对照组去掉新词，其他内容保持一致。加入新词后，每个词都须进入前五，原来的首选不能改变。通过后再测试公共词、行业词和日常输入。

[词库审核中心](promotion.md)会把结果发给维护者。维护者同意复测后，才会逐字重建、回放听写并检查误改。复测通过还要单独批准发布。

[新词清单](../examples/trends/lock.json)和[公共来源](../examples/words/sources.json)固定提交和 SHA-256。年份 0 表示还没有获准加入公共包的新词批次。每次用已核准的清单重建，结果不受本机日期影响。授权文件或署名变化时暂停收集。

在全新的本地副本里查看候选，不改正式词包。

```sh
mkdir -p dist
examples/trends/watch dist/proposal
if [ -s dist/proposal/lock.json ]; then
    cp dist/proposal/lock.json examples/trends/lock.json
    cp dist/proposal/sources.json examples/words/sources.json
    cargo run --release --locked --example build_words -- --fetch
    rev=$(jq -er .version lexicon/v2/latest.json)
    examples/trends/compare "lexicon/v2/$rev.json" dist/research15/words.json dist/proposal/changes.tsv
fi
```

## 来源与署名

```text
chinese-meme-dict — 中文网络梗词库
作者：sky（出力）、楠（出token）
来源：https://github.com/re-skylar/chinese-meme-dict
许可：CC BY 4.0
```

从[中文网络梗词库](https://github.com/re-skylar/chinese-meme-dict/blob/e02f1eaf823000dbfa31ea0427afe920466f3626/ATTRIBUTION.md)只取词形和标注年，不收录释义。[amzxyz · 万象](https://github.com/amzxyz/rime-wanxiang-data/blob/216495b15990cb5402078dfdd6d1a499c7b5a788/LICENSE-SCOPE.md)提供整词拼音和权重。两者按 [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) 使用，经筛选、去声调和分年调权。
