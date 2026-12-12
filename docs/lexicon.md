# 给轻言加个词

公共词库单独发版。比如要加「量子计算」，改词库就够了，无需发布新版轻言。个人姓名、公司内部术语请留在「词库 → 共享专名」。

## 改哪里

复制 [`latest.json`](../lexicon/latest.json) 指向的完整词库，给文件名和里面的 `version` 同时加一。例如从 [`1.json`](../lexicon/1.json) 复制出 `2.json`，把 `version` 改成 `2`。已发布的文件保持原样。

| 字段 | 写法 | 例子 |
| --- | --- | --- |
| `phrases` | 4 至 96 个小写字母，全拼连写，对应 2 至 16 个汉字 | `"liangzijisuan": "量子计算"` |
| `groups[].names` | 同一领域的专名，保留标准大小写，限 2 至 32 个英文字母 | `"GitHub"`、`"GitLab"` |
| `groups[].cues` | 能帮人判断语境的词，限 2 至 16 个汉字或英文字母，也可用两个 2 至 8 字母的英文词 | `"仓库"`、`"分支"` |
| `groups[].aliases` | 常见听写误认，指向同组专名。限 4 至 32 个英文字母，不区分大小写，可拆为两个词 | `"get upub": "GitHub"` |

只收录有权分享的内容。加一条纠错时，也请给[评测集](../examples/quality/correction.tsv)补一句容易误改的话。用 Tab 隔开原句和预期结果，应该原样保留的句子写两遍。

## 生成清单并验证

在项目根目录运行。把第一条命令中的 `2` 换成新词库的版本号。

```sh
cargo run --release --locked --example lexicon -- 2
cargo test --release --locked --lib install::lexicon
cargo run --release --locked --example typing
```

第一条命令检查词库格式并生成含字节数和 SHA-256 的清单。词库上限为 2 MiB。改完词库后要重新生成清单，连同新版本文件和[评测用例](verification.md)一起提交。

合入 `main` 后，用户可从轻言左上角点「公共词库」旁的刷新按钮。开启「每天检查新版并更新词库」时，轻言会在后台自动更新。下载或校验失败会保留原词库。若要撤回出错的词条，用正确的内容再发一个更高版本即可。
