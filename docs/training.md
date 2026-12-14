# 整句候选排序实验

如果正确的句子没进候选，单靠排序就找不回来。早期实验测候选排序，后面的[逐字搜索](#逐字搜索)让模型沿着拼音另找几种写法。

## 从连续全拼重新组句

一次空格上屏的 150 句里，只有 108 句在当前候选列表中包含完整答案。把同长度的候选拆开，每个位置允许任选其中的字，还能拼出 11 句。其余 31 句至少有一个位置缺字。

[连续全拼词图](../examples/train/graph.rs)从按键直接找词。比如 `xian` 可以读作「先」，也可以切成「西安」。每段保留至多 32 个同码项。每个按键位置保留 64 条不同的文字前缀。同一串文字有多种切分时，只取各词对数概率之和最高的一条。

| 150 句 | 首选 | 前五 | 前十六 | 前三十二 | 前六十四 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 离线词图 | 91 | 121 | 135 | 141 | 144 |

不输入参考分词。先生成并保存全部候选，再对照参考稿。首选相较于发布版多答对 28 句，同时把 12 句原本正确的改错了。前五新增 20 句、丢掉 5 句。64 条里能补回原先缺失的 36 句。这个实验衡量整串按键能生成什么，不负责逐键显示，未接入输入引擎。

使用[万象字表和基础词表](sources.md)，按[来源清单](../examples/industry/sources.json)校验 `zi.dict.yaml` 和 `jichu.dict.yaml`。脚本只读取小写全拼，每行输出原键码和按分数排列的候选，字段用制表符分开。下例使用仓库附带的日常消息。

```sh
cut -f1 examples/quality/ready/messages.tsv |
  cargo run --release --locked --example train -- graph "$dict" > candidates.tsv
```

## 实测

在开发验证集上，6,022 条里有 906 条的正确答案根本没进候选。保留这些失败，比较第 12 轮的结果。每行的起点都是按音节分隔的 libime 候选，和[逐键输入](verification.md)的条件不同。

| 方案 | 首选正确 | 挽回 | 新增错误 | 单组排序 P95 |
| --- | ---: | ---: | ---: | ---: |
| 原始顺序 | 3,716 | — | — | — |
| 小型 Transformer | 4,237 | 673 | 152 | 0.028 ms |
| 加入 800 组教师标注 | 4,225 | 656 | 147 | 0.027 ms |

教师使用本地 [Qwen3 4B](https://huggingface.co/unsloth/Qwen3-4B-Instruct-2507-GGUF)，每批 40 题，只给拼音和打乱顺序的候选。800 题答对 588 题。在这些训练行上，原句占 75% 权重，教师选择占 25%。这次教师参与后少误改了 5 句，也少挽回了 17 句。两份权重均留在实验目录，1.8 不加载它们。

[单层网络](../examples/train/student.rs)有 784 个可训练参数，输入是 16 维的字频、相邻字、音节和位置特征。单头双向注意力把查询和键的线性变换合并为一个矩阵。训练使用候选组交叉熵和 Adam。另有约 2.5 MiB 的统计表。计时从已有候选开始，包含特征提取，不含解码、界面或模型加载。

## 本地复测

在[构建环境](build.md)中准备以下文件。实验只读公开数据，不读输入记录。

- [Tatoeba 普通话详细句表](https://downloads.tatoeba.org/exports/per_language/cmn/)保留句子编号和作者信息。[下载页](https://tatoeba.org/en/downloads)说明许可与署名要求。使用 2026 年 12 月 12 日的压缩包，后续滚动更新会改变结果。
- [万象](https://github.com/amzxyz/rime-wanxiang-data/tree/216495b15990cb5402078dfdd6d1a499c7b5a788/dicts)的 `zi.dict.yaml` 和 `jichu.dict.yaml` 放进 `dist/dict`。作者 amzxyz，[CC BY 4.0](https://github.com/amzxyz/rime-wanxiang-data/blob/216495b15990cb5402078dfdd6d1a499c7b5a788/LICENSE-SCOPE.md)。用于推导读音和频次。

```sh
set -eu
mkdir -p dist/experiment
cd dist
echo 'aa78ac9fe4686e3a2b366251d5d1d4a84caa0b05b3a8a96aa4d833893b6171ed  cmn_sentences_detailed.tsv.bz2' | sha256sum -c -
jq -r '.sha256 | to_entries[] | select(.key == "zi.dict.yaml" or .key == "jichu.dict.yaml") | "\(.value)  dict/\(.key)"' ../examples/industry/sources.json | sha256sum -c -
cd ..
cargo build --locked --release --example train
train=target/release/examples/train
bzcat dist/cmn_sentences_detailed.tsv.bz2 | "$train" prepare dist/dict /dev/null > dist/experiment/phrases.tsv
"$train" decode < dist/experiment/phrases.tsv > dist/experiment/train.tsv
"$train" fit dist/experiment/train.tsv dist/dict /dev/null dist/experiment/plain
"$train" evaluate dist/experiment/train.tsv dist/experiment/plain/model-11.json
```

`prepare` 转简体、去重，取 4–12 字纯中文句。按原句编号末位 0 留作验证，其余行统计词频。上表实验当时解码出 59,688 行，45,324 组参与梯度更新。训练日志只诊断候选中有答案的 5,116 组，完整结果用 `evaluate` 计算。系统解码器偶尔会调整同分候选的顺序。另一次逐行解码有 7 条训练行的候选不同，验证行未变。

第二个 `/dev/null` 可换成制表符分隔的「句子编号、教师选择」。只在训练集取候选内的标注。原句、教师标注、频次表和权重均不随软件分发。

### 长句训练与留出集

把上面的 `prepare` 换成 `prepare-long` 可扩到 16 字。沿用同一份原料，现有过滤规则下分别留下 59,687 和 66,062 条。两种模式都按最后一列排除[整句测试](../examples/train/prepare.rs)，包括错键样本和同一句的两种拼法。外部测试需要另行排除。用摘要文件代替第一个 `/dev/null`，每行写一个目标句的 SHA-256 小写摘要。文本先转为简体，去掉末尾句号、问号和感叹号，计算时不含换行。

新增的 6,375 条长句都曾用于开发或回放。保留这些题目做对照时，这份语料就没有新的长句可供训练。实验权重仅用于离线排序，结果不能换算成逐键上屏率。

### 逐键回放

```sh
cargo run --release --locked --example ready -- --check
cargo run --release --locked --example ready -- --check --context "$context" --spelling "$spelling"
```

第一条在无模型环境下检查全拼、小鹤、错拼和两种布局下的简拼。第二条需要已准备好的 UER 目录和拼写索引文件。在多核电脑上用全拼和小鹤分别输入[同一批 24 条消息](../examples/quality/ready/messages.tsv)，每条按一次空格，核对实际提交和候选首项。1.14.1 答对的 15 条须留在首选，另外 5 条须保住前五。每次检查都从空白配置开始，不读取个人词库。

## 研究与取舍

- [PERT](https://arxiv.org/abs/2205.11737) 和[拼音约束的中文 GPT](https://aclanthology.org/2022.acl-long.133/)启发了候选与排序分工。全拼、双拼和简拼分开统计。
- 参考 [TinyBERT](https://arxiv.org/abs/1909.10351) 做教师对照。本实验只使用最终选择，未蒸馏中间层。
- 参考 [GeneInput](https://aclanthology.org/2024.findings-acl.218/) 和 [Gboard 新词发现](https://research.google/blog/improving-gboard-language-models-via-private-federated-analytics/)，把[实际上屏结果](../examples/ready.rs)和[公共新词审核](trends.md)分开。个人纠正只留本机。
- [Apple 语音专名研究](https://machinelearning.apple.com/research/retrieval-asr)给了听写另一条思路。轻言结合附近出现的名称、同位置的识别结果与词库核对拼写。相同模型的重复结果只算一次。

## 逐键对照

[实验重排器](../src/keyboard/neural.rs)读取 [MSIME 的 25M 权重](https://github.com/metasequoiaime/chinese-ime-lm)。它把候选的相同前缀合并，只在各自的前文上计算注意力。一次按键内完成排序，看到候选后位置不再变动。

把上游 `sentence-model.safetensors` 放进单独的测试目录，保留上游的 LICENSE 和 NOTICE。加载时检查文件摘要和 x86-64 AVX-VNNI 支持。评测工具会打印实际使用的模型，明确请求实验模型而未加载时退出。

```sh
QINGTYPE_MSIME=1 cargo run --features experimental-msime --release --locked --example ready -- \
  --context dist/msime --spelling dist/spelling.json --details dist/full.tsv
```

这项实验替换默认语境模型，只对 5 至 12 个完整音节的等长候选排序。短词和拼写纠错不会得到默认语境模型的补充打分。比较时同时检查短句、长句、按键耗时、进程峰值内存和一次空格上屏率。权重不随安装程序下载。

## 逐字搜索

[实验解码器](../src/keyboard/neural/step.rs)把原有整句和按音节逐字生成的句子放在一起比较。每一步保留六条路径，共用前缀的注意力缓存。回删时退到相同的音节，清空输入或切换上下文时丢弃缓存。部分选词不参加整句评分。

用 [MSIME 8M v2](https://huggingface.co/msime/pinyin-ime-keystroke-reranker-8M/tree/ea91fcbc94ab8d801faab250ee02d78ed0de5b77) 的 `lm_step.ort`、`vocab.json` 和上文万象的 `zi.dict.yaml` 建立独立目录。保留上游署名、许可及 NOTICE。固定摘要不符、处理器缺少 AVX2 或 AVX-VNNI 时，评测会报告加载失败。日常安装不会启用这条路径。

```sh
QINGTYPE_MSIME=8 cargo run --features experimental-msime --release --locked --example ready -- \
  --context dist/context-8m --spelling dist/spelling.json --details examples/quality/ready/full.tsv
```

搜索参考 [Chime 的拼音约束和前缀复用](https://tyrchen.github.io/chime/chime-paper.pdf)。Rust 直接读取固定图中的量化权重，逐行量化激活值。与上游整批动态量化的推理结果可能有差异。

令 `L` 为逐字语言分之和，`P` 为各字对应读音的对数概率之和，`r` 为从 1 开始的候选名次，新增候选取 11。把句号、问号、叹号、逗号、省略号和换行的下一字分数用 log-sum-exp 合并，得到句末分 `B`。这一步只衡量一句话是否自然收尾，不插入标点。

```text
S = 0.684 L + 0.440 P − 0.813 log(r) + 1.059 B
```

系数来自 10,000 句 Tatoeba 普通话样本，冻结基础模型，按组最小化带 L2 正则的交叉熵。8,972 句中有 8,372 句包含正确候选，参与拟合。另 1,028 句用于选特征，缺失答案也计入分母。加句末分后首选从 77.6% 升至 79.1%。这是给定音节和候选池的开发结果。实际逐键输入还涉及切分、布局、候选保护和选词操作。

### 同音字和否定词

五个音节以上的整句，取基础候选前三项，尝试把最后一个有分歧的字换成搜索首选的同音字。例如两条路径各错一处时，组合后的句子也有机会参加整句打分。

「先补发文件」和「先不发文件」读音相近，意思却相反。新路径不能增删或挪动否定词。补全时间等标记时，要保留原有的时间和数量。首选须领先原句至少 4 分，距最高分不足 3 分的候选必须同意标记的位置，至少有三种不同的非拼接写法支持。相近写法可能来自同一次搜索，仍要检查人名和语义误判。

150 句自编全拼逐键输入时，1.10.0 开启 UER 能一次上屏 75 句，原有 8M 实验版 111 句，初版改动 115 句。独立评审发现低分候选可能引入否定词，第一轮收紧后同题复测为 113 句，前五 135 句。进一步禁止新增否定词后复测为 112 句，前五仍有 135 句。

## 整句错键

开启 8M 实验模型和拼写纠错后，[解码器](../src/keyboard/neural/step/repair.rs)会为低置信度的长全拼同时保留原拼和一次编辑的路径。允许漏键、多键、邻键和相邻交换，交换可以跨音节。先从结尾倒推剩余音节数，淘汰走不到句末的路径，再用同一模型逐字打分。

原拼和错拼各留 4 条和 10 条路径。错拼分数不足时只列备选。比较首选时还要核对否定词、时间和数量，选了纠错候选也不把错码学成个人习惯。测试时把同一句的正确拼写和错拼成对回放，分别统计一次空格上屏、前五命中和新增错误。
