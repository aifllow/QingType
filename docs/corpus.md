# 真人语料回放

[准备脚本](../examples/corpus/fetch)从公开数据集提取录音和参考稿。下载前请先看下方的来源与许可。脚本在 Ubuntu 26.04 x86-64 上使用 Bash、wget、jq、Perl 和 FFmpeg。首次获取 ASCEND 时会下载并校验 DuckDB CLI 2.0.1。全套约占 1.8 GiB。

在项目根目录运行 `examples/corpus/fetch`。也可加上 `ascend`、`tai` 或 `aishell` 只取一组。网络中断或服务限流时，稍后重跑即可复用已下载的文件。

| 清单 | 条数 | 说话人 | 用途 |
| --- | ---: | ---: | --- |
| `train.tsv` | 2,739 | 18 | ASCEND 混说训练 |
| `validation.tsv` | 213 | 3 | ASCEND 混说开发与选阈值 |
| `test.tsv` | 373 | 2 | ASCEND 混说最终验收 |
| `zh.tsv` | 655 | 3 | ASCEND 验证集内的纯中文对照 |
| `tai.tsv` | 20 | 1 | TaiMECS 开发场景，限真人录音 |
| `aishell.tsv` | 40 | 8 | AISHELL-1 普通话误改对照 |

清单位于 `dist/research15/corpus/`，每行依次是从零开始的行号、说话人、WAV 绝对路径、参考稿，字段之间用 Tab 分隔。录音统一为 16 kHz、单声道、16 位 PCM。原始录音、逐字稿和回放结果留在本机，不要提交到仓库。

ASCEND 沿用上游划分，脚本检查训练、验证和测试三组说话人没有交集。调参时只看训练和验证结果，定稿后再打开测试集。纯中文对照与混说验证来自同一组说话人。TaiMECS 只有一位说话人，不能代表所有人的发音。

## 来源与处理

- [ASCEND](https://huggingface.co/datasets/CAiRE/ASCEND/tree/737e9800ae31be9932ba8464c80366559bd28424) · Holy Lovenia 等，LREC 2022，[CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/)。按语言标签筛选，保留原始音频，从参考稿移除方括号内的标注，合并空白。
- [TaiMECS](https://huggingface.co/datasets/JacobLinCool/TaiMECS/tree/83f397e41840ba187cc6833e1320bd2e5fa858f1) · JacobLinCool，[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)。按 `source=human` 选出录音，MP3 转 WAV，保留繁体参考稿。
- [AISHELL-1](https://www.openslr.org/33/) · Hui Bu 等，Oriental COCOSDA 2017，上游标注 [Apache 2.0](https://www.apache.org/licenses/LICENSE-2.0)。从 [TwinkStart 测试集镜像](https://huggingface.co/datasets/TwinkStart/AISHELL-1/tree/2a509ef3a7a88d3234205eaeecba39fdd9d50518) 选取第 `floor(i × 7176 / 100)` 行，`i` 从 0 至 39。移除分词空格，首次取样时已逐条对照[原始转写](https://huggingface.co/datasets/AISHELL/AISHELL-1/blob/bbe295d530192a4cd41644b711c9aecd087df653/data_aishell/transcript/aishell_transcript_v0.8.txt)。

脚本固定来源版本和 SHA-256。ASCEND 核验每个 Parquet 文件，TaiMECS 核验标注文件及音频清单，AISHELL-1 核验抽样录音与标注清单。各数据集保留各自许可。

## 回放与训练

先装基础离线听写组件和 `wamerican`。在项目根目录运行。回放为每条录音重置识别状态，复用已加载的权重。在隔离目录中关闭学习和前文，不加载个人词库。默认并行四个进程，内存紧张时可设 `JOBS=1`。

```sh
examples/corpus/fetch
examples/corpus/replay train validation tai aishell zh
cargo run --release --locked --example ranker -- fit
```

[训练工具](../examples/ranker.rs)从训练集的多个识别结果提取特征。单独替换一个词后，命中参考稿的英文词次增加才算正例。用验证集选择最低分和领先分差。记录在 `dist/research15/model.json`，核对来源、参数和改写结果后才可替换 [score.json](../examples/words/score.json)。重新生成[公共包](lexicon.md)，再用下列命令记录候选版本的回归结果。

```sh
examples/corpus/verify --record
examples/quality/voice --record
```

每次改词库或排序权重都要重新计分。声学模型、录音处理、识别器或决定是否追加识别的规则变动时，重新回放覆盖旧缓存。更换训练特征或候选来源时，先把新词表构成临时包，训练完成再打正式候选包。不要把临时包放进发布分支。

从 1.6 起，回归对照取多路纠错和排序之前的文本。逐条检查英文词次命中有没有下降，原来整段英文正确的有没有被改错。还要比较未与参考稿匹配的输出词次总数，避免靠多插词提高召回。纯中文对照逐字比较。跨版本的差异另用两版完整成稿核对。

冻结参数后，才运行留出的最终验收。测试集不参与日常选词或选阈值。

```sh
examples/corpus/replay test
cargo run --release --locked --example ranker -- test
```

## 英文词的声学候选

[离线工具](../examples/acoustic.rs)从已导出的 CTC 声学帧中找出英文单词，保留各自的起止帧和相对权重。可分别输入自动语种和英文两路结果。它不访问麦克风，也不修改听写成稿。

```sh
cargo run --release --locked --example acoustic -- tokens.txt < frames.ctc > words.lat
```

词表每行写词元、空格和连续编号，编号 0 代表空白。输入每行是一段录音的 JSON 数组，依次为编号和逐帧候选。每个候选包括词元编号和减去本帧最高分后的分数，按分数降序排列。示例中第一帧有两种读法，第二帧是空白。

```json
["sample", [[[1, 0.0], [2, -1.2]], [[0, 0.0]]]]
```

输出每行依次为编号、逐帧首选拼出的词、合并多条路径得到的候选。帧号从 0 开始，包含首尾。算法保留未拼完的英文词和上个词元，在词边界累加同一时间段的路径权重。温度取 1.05，每帧最多保留 48 个状态。裁剪和重新归一化会影响数值，不能把权重直接当作正确率，也不能把两路同源模型当成两次独立确认。

## 英文词位复核

[词级评分工具](../examples/word_score.rs)只比较已经对齐的候选。每行输入为原词和候选数组，候选依次包含小写英文词、按训练顺序排列的特征和是否允许替换。必须包含原词。专名、大小写和原文保护由上游决定，受保护的候选也参加排名。

```sh
cargo run --release --locked --example word_score -- model.weights 0.25 0.06 < words.jsonl
```

权重文件为 JSON 数字数组。输出为最终选词、最高概率、与第二名的概率差。第一名未获准替换或任一门槛未过时保留原词。给输入行末尾追加这三个预期值，再加上 `--check` 可核对训练端和 Rust 的结果。复听和特征提取不计入这一步的耗时。
