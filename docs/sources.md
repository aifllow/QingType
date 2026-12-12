# 公共词库从哪里来

拿「集群」举例。统计 Kubernetes 附近的中文词时，只读正文。代码块、导航、链接和注释都跳过。同一搭配至少出现两次才给它计分。这样，文档里的仓库链接再多，也不会把 GitHub 推到每个候选的前面。

## 来源与署名

[来源清单](../examples/words/sources.json)固定了上游版本、文件地址和 SHA-256。转换后的数据保留各自的来源与许可。

| 来源 | 取用与处理 | 许可 |
| --- | --- | --- |
| [amzxyz · 万象](https://github.com/amzxyz/rime-wanxiang-data/tree/216495b15990cb5402078dfdd6d1a499c7b5a788/dicts) | 英文表合并大小写，按词频取对数。混输表提供「Docker 镜像」这类搭配，基础词表提供拼音。只使用[许可范围](https://github.com/amzxyz/rime-wanxiang-data/blob/216495b15990cb5402078dfdd6d1a499c7b5a788/LICENSE-SCOPE.md)内的词库数据 | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| [THUNLP · THUOCL IT](https://github.com/thunlp/THUOCL/blob/a30ce79d895d01ab5132a5c74c29703ff7efb4cc/data/THUOCL_IT.txt) | 取文档频次至少 1,000 的中文词，与万象基础词表按原词匹配，去掉声调，按频次对数赋权。同音时保留高分项，避开轻言已有的短语 | [MIT](licenses/THUOCL.txt) |
| [GitHub, Inc. · Linguist](https://github.com/github-linguist/linguist/blob/ebda35ed17a8c60935e25f0a9845507b1417e479/lib/linguist/languages.yml) | 筛选编程语言的规范拼写和别名，与软件开发语境关联 | [MIT](licenses/Linguist.txt) |
| [Kubernetes Authors · 中文文档](https://github.com/kubernetes/website/tree/cc19388ff745f6e1c5e887d228308c10290fcb22/content/zh-cn/docs/concepts) | 从[选取的页面](../examples/words/pages.txt)提取术语，在同一分句、专名前后各八个字符内统计搭配。只保留词对和权重 | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |

## 复现

在项目根目录运行。首次下载需要 `wget`，已有本地缓存时可省略 `--fetch` 离线构建。

```sh
cargo run --release --locked --example build_words -- --fetch
```

[构建工具](../examples/build_words.rs)把原始文件放在 `dist/research15/sources/`，核对摘要后生成 `dist/research15/words.json`。多页文档按页面清单顺序，逐页拼接相对路径、一个零字节和原文件内容，再计算整体 SHA-256。校验失败时，移走对应的缓存文件，重新下载。

构建时按整词筛查侮辱用语、粗口和成人站点名。英文忽略大小写，常见词形单独列出。普通单词不会因为中间几个字母相同而被删掉。中文也按完整词条检查，保留「操作符」「垃圾回收」这样的术语。[排除表](../examples/words/exclusions.txt)用于构建公共词库和行业词库，不检查你输入的文字。

英文检索表和纠错专名分开。一个词能查到，不代表它有权替换原文。检索权重 255 标记特别常见的普通词。中文文档频次只影响候选初始顺序，和个人选词记录分开保存。

[更新词库](lexicon.md) · [真人语料](corpus.md) · [输入质量评测](verification.md)

## 排序参数

[18 项权重、阈值与分差](../examples/words/score.json)由轻言使用 Holy Lovenia 等的 [CAiRE · ASCEND](https://huggingface.co/datasets/CAiRE/ASCEND/tree/737e9800ae31be9932ba8464c80366559bd28424) 训练并校准，按 [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) 单独提供。参数包含在公共包的 `model` 字段。训练将原始录音转写为多个候选，按人工参考稿计算改写收益，拟合逻辑回归。包内没有录音和逐字稿。

来源摘要取自[语料清单](../examples/corpus/fetch)中的三条训练分片与一条验证分片记录，原样按顺序用换行连接，末尾不加换行，再算 SHA-256。详见[复现步骤](corpus.md)。

[上游检查](../.github/workflows/sources.yml)每月比对锁定版本和最新文件，只提供变更线索。更新时先核对许可和内容，再改来源清单。已复核的多音字用[整词读音](../examples/words/readings.tsv)修正。
