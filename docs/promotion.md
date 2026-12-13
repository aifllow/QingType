# 轻言 · 词库审核中心

**[打开待审报告 →](https://github.com/aifllow/QingType/issues?q=is%3Aissue+is%3Aopen+assignee%3Aaifllow+%22%5B%E8%AF%8D%E5%BA%93%5D%22+in%3Atitle)**　[已处理](https://github.com/aifllow/QingType/issues?q=is%3Aissue+is%3Aclosed+assignee%3Aaifllow+%22%5B%E8%AF%8D%E5%BA%93%5D%22+in%3Atitle)　[当前状态](https://github.com/aifllow/QingType/actions/workflows/review.yml)　[运行记录](https://github.com/aifllow/QingType/actions/workflows/promote.yml)

每周二检查[新词](trends.md)，每月 1 日检查[公共词库](https://github.com/aifllow/QingType/actions/workflows/sources.yml)和[行业词库](https://github.com/aifllow/QingType/actions/workflows/industry.yml)。有候选时，GitHub 会把中文报告指派给维护者。没有变化就不发待审通知。若希望收到邮件，请在 [GitHub 通知设置](https://github.com/settings/notifications)中为参与的讨论开启邮件。

## 看哪几项

1. **词条**　先看同一个拼音换了哪个词，再看删除项、专名纠错和排序变化。报告里的「完整差异表」可下载 `review-details`，解压后用表格软件打开 `changes.tsv`。下载保留 21 天。
2. **来源**　核对[公共词库](sources.md)、[行业词库](industry.md)和[公开语料](corpus.md)的许可、署名和改动。遇到授权范围变化，先暂停更新。
3. **实测**　看抽测的首选、前五、误改、延迟和内存。点进 [键盘](https://github.com/aifllow/QingType/actions/workflows/check.yml) 和 [听写](https://github.com/aifllow/QingType/actions/workflows/voice.yml) 可查看[测试详情](verification.md)。

## 怎样决定

在对应报告下新发一条评论。复制报告末尾的整行指令，保留随附的 12 位编号。

| 报告 | 同意 | 需要修改 |
| --- | --- | --- |
| 公共或行业词库初审 | **送交复测**　回放公开语料，检查合成语音，逐字重建并测试。通过才提交到 `main` | **驳回修改**　可在后面加空格和原因 |
| 词库发布审核 | **批准发布**　再次核对同一次提交的三份实测，通过后更新 `lexicon-stable` | **驳回修改**　保留线上版本 |

只有 `aifllow` 能作决定。请勿在公开评论中填写个人输入或录音。编辑原评论不会触发操作。手动运行「词库复测与发布」仅演练复测，不会提交或发布。

## 如果卡住了

- **上游检查暂停**　打开报告里的失败步骤，核对来源后重新运行。行业词库手动检查时勾选「检查上游更新并生成待审包」。
- **待审包过期或主分支变化**　重新生成初审包。如果候选已在 `main`，请补跑同一提交缺失的检查，再运行[词库审核中心](https://github.com/aifllow/QingType/actions/workflows/review.yml)。
- **要撤回已发布的词**　用更高版本号提交修正。保留已经发布的编号文件和审核记录。
