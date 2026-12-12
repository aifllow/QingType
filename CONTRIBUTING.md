# 一起改进轻言

一个总是选错的词、一段没看懂的说明，都值得告诉我们。

## 反馈问题或提建议

先看看[已有讨论](https://github.com/aifllow/QingType/issues)。遇到同一个问题，可以直接补充例子。也可以[反馈新问题](https://github.com/aifllow/QingType/issues/new?template=bug.yml)或[提个建议](https://github.com/aifllow/QingType/issues/new?template=feature.yml)。

涉及输入内容或录音外泄的问题，请[私下报告](SECURITY.md)。

请用虚构的例句重现问题。选词不准时，写清按键顺序、实际首选和想打的词。听写有误时，写下例句和识别结果。别上传个人词库、录音或完整配置。

## 提交改动

给公共词库加词，请看[词库维护说明](docs/lexicon.md)。改文档可以直接发 Pull Request。改代码时，按[构建说明](docs/build.md)准备依赖，在仓库根目录检查格式并运行测试。

```sh
cargo fmt --all -- --check
cargo test --release --locked --all-targets
```

如果改了键盘逻辑，可以在[按键用例](examples/typing.tsv)里补一行。每行用制表符分成五列，依次是分组、按键、结束键、预期输出和中途检查项。最后一列留空时也要保留制表符。用 `cargo run --release --locked --example typing` 回放。

每个 Pull Request 尽量只改一件事，写明改动原因和验证结果。请确认你有权按项目的 [GPL-3.0-or-later](LICENSE) 许可提交这些内容。
