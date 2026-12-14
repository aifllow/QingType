# 整句生成与排序

如果正确的句子没进候选，单靠排序就找不回来。早期实验测候选排序，后面的[逐字搜索](#逐字搜索)让模型沿着拼音另找几种写法。

## 五条路径一起看

10 至 16 个音节的长句，如果前面的模型没改过首选，轻言会核对五条同切分路径。每个分歧位置都得一致。改一个字时，整句要领先至少 0.6 分，语境分要提高至少 1 分且达到 2.5。改多个字时，整句要领先至少 0.3 分，语境均分不能下降，每个字至少得 1 分，单字降幅不能超过 1.5。只在首屏已有的整句之间选择，复用上一步算过的分数。

四音节短句另有一个小变化。若第四、第五项都是前缀，轻言会从同一批解码结果里再找一条整句放在第五项。前四项保持原序，原来的第五项往后挪一位。

对照 1.18.0，同样的 27,735 条开发回放里，首选从 15,350 增至 15,370，前五从 21,428 增至 21,450，改对 41 个字，未发现原有正确字、首选和前五的损失。每条一次送入全部按键。新句子另看[独立实测](verification.md)。

## 1.18.0 五条候选都选了同一个字

10 至 16 个音节的长句里，两个解码器有时对整句话看法不同，却都支持改其中一个字。轻言复用[整句复核](../src/keyboard/semantic.rs)的语境分数，只看五条不同的同切分路径都选中的字。它至少得 4 分，还要比原字高 4 分。每次只试把分差最大的一个字换掉，换出的整句已在首屏，才有机会排到第一。

连续错了两个字时，13 至 16 个音节的[长句复核](../src/keyboard/sentence.rs)还会核对整段。五条路径要一致，第一条至少领先第二条 0.9 分，语境模型也得在每处都支持备选字或给出同分。两种复核都保留上一步已经改过的首选，保护数量、否定和已匹配的术语。整句分差小于 0.5 时，新来的第五项得比原第五项更接近首选。

用参与开发的 27,735 条全拼一次送入全部按键，首选比 1.17.0 多命中 30 条，前五多命中 29 条，改对 99 个字。这组回放里，原先正确的字、首选和前五都没有损失。两种复核都无需再跑一遍模型。

## 1.17.0 把没猜出来的字补进整句

「宝石师傅在胸针上镶了一枚大珍珠」。在这条全拼回放里，旧版首选是「向了一枚」，翻完候选也没有正确的整句。现在轻言会按 `xiang` 找到「镶」，看它放在「胸针上」和「了一枚」之间是否说得通。

[整句复核](../src/keyboard/semantic.rs)会留下每个分歧位置算好的语境向量。原有的逐字选择做完后，对仍然得分很低的单字，[生成器](../src/keyboard/contrast.rs)从 libpinyin 取这个音节的前 36 个候选，只对同音单字打分。每个位置都沿用同一轮语境计算。没有新增权重或下载步骤。

这一步限于 10 至 16 个音节的同切分整句。相邻位置同时有分歧时跳过。原字得分至多 2，同音首位要比第二位和原字都高至少 3。原有的字至少得 5 分。新字至少得 7 分，还要比原来两条路径的字都高至少 3 分，即使有个字没进这 36 项也照样比较。要把首屏外的整句提到第一位，还得有超出两条原路径的新证据，每个替换字都达到 7 分，且不会挤掉受保护的第五项。时间、否定、数量和已匹配的行业术语继续受保护。

## 1.16.0 的逐字选择

同一串拼音有两种整句写法，两句也可能各对一半。轻言用[一个 784 参数的注意力层](../src/keyboard/attention.rs)，让每个有分歧的位置看到其他位置的证据，再分别给「保留」和「替换」打分。

这条路径复用本机语境选词已有的遮盖分数。只比较音节切分一致、等长的两条候选。相邻的分歧字交给原来的整段判断。原首选未变、单字证据充分、替换结果已在首屏且通过保护检查时，才会调整首选。已启用的行业词表能定位到一个术语时，原本选对的术语用字也受保护。第一次出现的拼法留给第二页。没有加载语境选词模型时走原有路径。

用九组日常句式组合出 31,143 条输入，保留其中有分歧且原首选没有被换掉的 4,568 组。仓库里的[训练特征](../examples/train/contrast.tsv)只有数字。每行先给出编号、句长和整句分差，再按位置列出从零开始的字位、两条路径的语境分数和替换标签。备选字与目标一致时标签为 1，其余为 0。两边都错也不鼓励替换。

按句子编号末位分组，末位为零的 754 个位置留作验证，其他 7,552 个位置训练。第 12 轮在验证组答对 727 个位置。这是合成句里的局部选择，不能换算成真实整句命中率。用新的输出目录可以复训，发布的[小模型](../assets/contrast.json)按零开始的轮次编号取最后一轮。

```sh
cargo run --release --locked --example train -- contrast-fit examples/train/contrast.tsv dist/contrast
cmp dist/contrast/select-11.json assets/contrast.json
```

在同一版解码器上关闭或开启这一步，13,235 条历史输入的首选命中从 6,747 增至 6,807，前五净增两条。这里一次送入全部按键，样本用于开发。另用[逐键盲测](verification.md)检查实际按空格得到的文字。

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

### 会议口语

从 [AISHELL-4 训练集](https://huggingface.co/datasets/AISHELL/AISHELL-4/tree/aada72727856313b19d4a030383c426364931dbf)取 130 份会议转写，只下载 TextGrid。[OpenSLR](https://www.openslr.org/111/) 标为 CC BY-SA 4.0，镜像页面的许可标记不同。原始标注、派生语料和实验权重只用于本地研究，不打包。[ASCEND](https://huggingface.co/datasets/CAiRE/ASCEND) 的纯中文对话按原划分保留，验证集 3 人，测试集 2 人。

[构建脚本](../examples/train/spoken)先验摘要和说话人，再把整句去重。与测试集相同的句子从验证集和训练集删去，与验证集相同的句子从训练集删去。读音来自词表，仍可能读错多音字。每条会议转写按整段处理，最长 16 字。初始短句集决定最后的行数，比较时要用同一份。

```sh
examples/corpus/fetch meetings
examples/corpus/fetch ascend
train=target/release/examples/train
corpus=dist/research15/corpus
out=dist/spoken
examples/train/spoken "$train" dist/dict "$corpus/meetings" "$corpus" dist/experiment/train.tsv "$out"
for group in control combined; do
    "$train" fit "$out/$group.tsv" dist/dict /dev/null "$out/$group"
    "$train" evaluate "$out/test.tsv" "$out/$group/model-11.json"
    "$train" evaluate "$out/test.tsv" "$out/$group/model-11.json" "$out/dev.tsv"
done
```

在另外排除了历史回放句的 52,883 条短句上，加了 15,686 条会议口语，其中 3,386 条长达 13–16 字。另抽 400 条会议训练样本，把最多五个候选打乱给本地 Qwen3 4B，答对 286 条，原首选答对 282 条。396 条标注参与训练。下面只比较同一批 298 组候选，原首选对 206 组，候选里有答案的共 264 组。

| 训练数据 | 直接排序命中 | 原首选被改错 | 校准后命中 | 原首选被改错 | 校准后新增错字的句数 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 短句 | 197 | 26 | 206 | 1 | 1 |
| 加入会议口语 | 215 | 14 | 210 | 3 | 3 |
| 再加入教师选择 | 213 | 13 | 211 | 2 | 3 |

校准时只看 320 条验证句。只要有一个原本正确的字被改错，就记下该次的第一、二名分差。测试时，分差高于这些失误中的最大值才换首选。即便这样也会误改。另一组 2,395 条历史长句上，三组未校准结果依次命中 1,432、1,411、1,418 条。口语组上的收益没有延续到这批长句，暂不替换默认模型。

### 按音节逐字生成

[逐字模型](../examples/train/emit.rs)沿已分好的音节查一到四字词，前后各走一次，给每个同音字计算经过它的最佳整句分数。每个位置保留原字和最多七个有完整路径的备选。训练时先从字频、相邻字频里扣掉当前句的全部贡献，再为每个备选计算特征。即使标准答案没进原候选，也能学到其中的字。

逐字和整句模型各有 784 个参数。前者让候选字对原句各位置做注意力计算，按字扩展五条路径。后者在新生成的句子与原候选中比较，整句分数加各字相对最佳字的分差。两个模型使用同一份训练集，判断可能一起出错。

沿用上面的 `train`、`out` 和 `dist/dict`。解码只读两列，分别为带空格的音节和用 `|` 分开的原候选。校准时再对照保留的原句，只要改坏一个原本正确的字就记下该次分差。两路未选中同一句、分差不超过验证失误的最大值时，保留原来的前五。

```sh
"$train" char-fit "$out/combined.tsv" dist/dict "$out/letters"
char="$out/letters/char-11.json"
rank="$out/combined/model-11.json"
awk -F '\t' '$3 ~ /0$/' "$out/combined.tsv" > "$out/calibrate.tsv"
cat "$out/dev.tsv" >> "$out/calibrate.tsv"
cut -f2,4 "$out/calibrate.tsv" | "$train" char-decode dist/dict "$char" "$rank" > "$out/calibrate.out"
floor=$("$train" char-floor "$out/calibrate.tsv" < "$out/calibrate.out")
cut -f2,4 "$out/test.tsv" | "$train" char-decode dist/dict "$char" "$rank" "$floor"
```

输出依次为解码纳秒数、分差和候选。去掉最后一个参数可看直接融合结果，再去掉整句模型可单测逐字生成。以下各组与训练集、校准集没有重复原句。历史样本反复用过，数字只表示已有音节和原候选时的离线表现。

| 样本 | 原首选 | 逐字 | 融合 | 校准后 | 校准后原首选被改错 | 原前五 → 融合前五 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 对话 298 句 | 206 | 225 | 229 | 210 | 0 | 264 → 278 |
| 短句 4,000 条 | 2,304 | 2,549 | 2,657 | 2,335 | 1 | 3,214 → 3,417 |
| 长句 2,395 条 | 1,266 | 1,370 | 1,470 | 1,284 | 0 | 1,840 → 1,952 |

直接融合后，三组分别有 14、86、59 条原候选之外的正确整句成为首选，也分别改错了 14、110、111 条原本正确的句子。校准后仍有「由十二名成员组成」误写为「有十二名成员组成」。两份权重和实验统计均不随包分发。

### 不给音节边界时能猜对多少

[离线生成器](../examples/train/sequence.rs)从连续全拼取最多两种切分，每种都独立组句。逐字模型负责每个音节，四元模型看前三个字。分别用三档权重保留八条路径，再让整句模型和原解码器一起打分。[词表索引](../examples/train/packed.rs)把最多四个音节压成一个整数，在排序后的词条里查找。模型和训练语料只用于研究。

沿用上面的两份权重。每行输入一串小写全拼，输出三列，分别是总耗时、其中生成部分的耗时（均为纳秒）和以 `|` 分隔的前五。原句只用于事后计分。

```sh
cut -f2 "$out/test.tsv" | tr -d ' ' > "$out/full.keys"
for mode in libime no-net no-char no-rank no-lm full; do
    "$train" sequence "$out/combined.tsv" dist/dict "$char" "$rank" "$mode" \
        < "$out/full.keys" > "$out/$mode.out"
done
```

下表均为首选 / 前五命中条数。左列取 ASCEND 历史对话，右列取历史长句。各组与训练集没有重复原句。去掉某层后不重新调权。各组都加载词表和两份权重，表中对照只衡量命中率，不能用来比较启动时间或内存。

| 解码路径 | 对话 298 句 | 长句 2,395 条 |
| --- | ---: | ---: |
| 1.17.0 完整键盘，一次输入全拼 | 203 / 249 | 1,151 / 1,686 |
| 只用 libime | 206 / 264 | 1,265 / 1,838 |
| 去掉两层注意力 | 214 / 261 | 1,354 / 1,841 |
| 去掉逐字模型 | 210 / 260 | 1,356 / 1,827 |
| 去掉整句模型 | 229 / 277 | 1,457 / 1,974 |
| 去掉四元模型 | 230 / 279 | 1,477 / 1,959 |
| 完整生成器 | 227 / 276 | 1,482 / 1,976 |

逐字模型对长句帮助最大。四元模型让长句更准，对话却退了三句。直接用生成器替换 1.17.0 的首选，还会改错 19 句对话和 134 条长句，暂不接入日常输入。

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
