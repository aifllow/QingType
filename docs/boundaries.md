# 听写断句实验

“明天再。讨论。”中间的句号多余。“说完了。你呢？”中间的句号要留着。这个实验只判断已有的句号，保留原字、空格和换行。最后仍走轻言原有的文字整理流程。桌面输入法不加载实验权重。

## 两次判断

[小模型](../examples/boundaries/net.rs)看每处字缝两边各两个字，再通过一层双向注意力看前后各十二个位置。24 维隐藏状态预测无标点、逗号、句号和问号。参数按小端浮点数保存，共 512,364 字节。

[训练器](../examples/boundaries/train.rs)逐字核对参考稿与教师稿。正文一致时，参考标点占 75%，教师标点占 25%。若两稿文字不同，整行只用参考稿。教师提供最终标点，没有输出概率。训练和评测均在本机运行。

[回放](../examples/boundaries/main.rs)支持两种模式。小模型独立运行时只尝试接回置信度高的半句话。指定 [CT-Transformer](https://k2-fsa.github.io/sherpa/onnx/punctuation/pretrained_models.html) 时，两者需要同时支持改动，才会删去句号、换成逗号或补回句末问号。教师若改动正文，保留原稿交给常规整理。引号、路径、列表等内容会跳过模型判断。

## 复现

训练和验证文件采用 UTF-8，每行一段，保留标点。先按正文去重并排除评测句，分组后再拼接短句。同一篇稿件的不同朗读应分到同一组。以下命令在项目根目录运行，文件都放在本地的 `dist/boundaries` 里。

```sh
cargo build --release --locked --example boundaries
cd dist/boundaries
tool=../../target/release/examples/boundaries
"$tool" label ct.onnx < train.txt > labels.txt
"$tool" fit train.txt dev.txt /dev/null plain
"$tool" fit train.txt dev.txt labels.txt taught
"$tool" apply taught-10.bin < asr.txt > local.txt
"$tool" apply taught-10.bin ct.onnx < asr.txt > paired.txt
```

用第十轮做对照。每轮打印的 F1 衡量四分类，误断统计只算应为空白却预测成句号的位置。应用效果要另看两份输出，逐句统计修好多少、改坏多少、原本正确的句号丢了多少。真人转写还要与参考稿对齐，单列正文变化。

本轮用到 [Tatoeba 普通话句表](https://tatoeba.org/en/downloads)和 [FLEURS 中文训练稿](https://huggingface.co/datasets/google/fleurs/tree/70bb2e84b976b7e960aa89f1c648e09c59f894dd)。前者按原始下载包保留作者及句子编号，后者标注 CC BY 4.0。使用文字的授权与录音授权需分别核对。原始语料、教师模型、派生标注和本轮权重均未随代码分发。
