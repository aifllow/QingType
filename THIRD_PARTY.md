# 依赖与许可

轻言的源码、界面和随附示例按 [GPL-3.0-or-later](LICENSE) 发布。上游依赖、字体、词库和可选模型保留各自的许可。

## 安装包

- 系统提供 [libpinyin](https://github.com/libpinyin/libpinyin)（GPLv3+）、[IBus](https://github.com/ibus/ibus)、[OpenCC](https://github.com/BYVoid/OpenCC)、GTK 4、libadwaita、PipeWire 和系统词库。Ubuntu 的版权文件在 `/usr/share/doc/<包名>/copyright`。
- [libime](https://github.com/fcitx/libime) 及简体字典、中文语言模型由 Ubuntu 的 `libimepinyin0`、`libimecore0`、`libime-data` 和 `libime-data-language-model` 提供（LGPL-2.1+）。系统安装依赖时一并取得，无需启用 Fcitx。
- Rust 依赖的版本和校验值见 [Cargo.lock](Cargo.lock)。可用 `cargo vendor --locked vendor` 取得依赖源码。SQLite 源码随 libsqlite3-sys 提供。
- 语音运行库取自 [sherpa-onnx 2.0.4](https://github.com/k2-fsa/sherpa-onnx/tree/v2.0.4)。[构建配置](https://github.com/k2-fsa/sherpa-onnx/tree/v2.0.4/cmake)列出各原生依赖。包括 [ONNX Runtime 1.28.2](https://github.com/microsoft/onnxruntime/tree/v1.28.2)、[Eigen 5.0.1](https://gitlab.com/libeigen/eigen/-/tree/5.0.1) 和 [Kaldi Decoder](https://github.com/k2-fsa/kaldi-decoder/tree/v0.6.5)。
- [原生库清单](packaging/native-notices)列出上游项目、修订版本和许可文件。构建时由 [packaging/notices](packaging/notices) 汇总至 `/usr/share/doc/qingtype/NOTICE.txt`。

## 词库与训练数据

[公共词库](docs/sources.md)包含万象数据和 Kubernetes 中文文档提取的搭配（CC BY 4.0）、THUOCL 与 Linguist 数据（MIT）。[流行词候选](docs/trends.md)取自中文网络梗词库和万象基础词表（CC BY 4.0），只使用通过审核的词形与读音。[行业包](docs/industry.md)按需下载。署名、修订、许可和修改说明见各自的来源页及 [MIT 原文](docs/licenses/)。

公共包的排序参数和[英文复核模型](assets/recovery.json)由 Holy Lovenia 等的 [ASCEND](https://huggingface.co/datasets/CAiRE/ASCEND/tree/737e9800ae31be9932ba8464c80366559bd28424) 训练得到，按 [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) 单独提供。TaiMECS 和 AISHELL-1 只用于评测。[原始语料](docs/corpus.md)不随包分发。
[整句排序实验](https://github.com/aifllow/QingType/blob/v1.10.0/docs/training.md)使用 Tatoeba 贡献者的普通话句子与万象注音资料。训练数据、教师标注和实验权重不随包分发。

## 可选组件

轻言默认每天向 GitHub 查询正式版，并从本项目仓库更新[公共词库](docs/lexicon.md)和启用的行业包。可在窗口左上角关闭自动检查。软件安装包仅在确认更新后下载。

安装包不带下列可选模型。选择下载后，轻言向 GitHub 或 Hugging Face 请求文件，下载站点会接收到网络请求和 IP 地址。键入的内容、录音和个人词库不参与下载。每个文件的来源与 SHA-256 见 [models.json](assets/models.json)。

| 功能 | 来源与条款 |
| --- | --- |
| 离线听写 | [Zipformer](https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-bilingual-zh-en-2023-02-20) · Apache 2.0，[Silero VAD](https://github.com/snakers4/silero-vad/blob/master/LICENSE) · MIT，[SenseVoiceSmall](https://github.com/FunAudioLLM/SenseVoice) · [FunASR 模型许可](https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE) |
| 文字整理 | [Qwen2.5 1.5B](https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF) · Apache 2.0 |
| 长文整理 | [Qwen3 4B](https://huggingface.co/unsloth/Qwen3-4B-Instruct-2507-GGUF) · Apache 2.0 |
| 整理运行库 | [llama.cpp b13171](https://github.com/ggml-org/llama.cpp/releases/tag/b13171) · [MIT](https://github.com/ggml-org/llama.cpp/blob/b13171/LICENSE) |
| 精细复听 | [Qwen3-ASR 1.7B 转换版](https://huggingface.co/thieunv-asilla/sherpa-onnx-qwen3-asr-1.7B-int8) · Apache 2.0 |

SenseVoiceSmall 来自阿里巴巴集团（Alibaba Group），使用 [sherpa-onnx 转换版](https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17)。请保留来源、作者和模型名称。商用或再分发前请核对 [FunASR 模型许可](https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE) 的使用范围和限制。

[UER 语境选词](https://huggingface.co/uer/chinese_roberta_L-4_H-256/tree/68d674689f3c9d425e5436149c8acece077187f1)和 [Qwen3-ASR 0.6B 转换版](https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/tree/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a)未在对应版本标明权重许可。轻言只接受本地导入。请在有权使用这些文件时选择对应版本的模型目录。
