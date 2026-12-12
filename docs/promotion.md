# 把候选词库发给用户

`main` 存放候选版本。轻言 1.5 起只从 `lexicon-stable` 读取新版公共词库和行业包。

1. 在同一条 `main` 提交上检查 [Ubuntu](../.github/workflows/check.yml)、[行业词库](../.github/workflows/industry.yml) 和 [SenseVoice](../.github/workflows/voice.yml) 的实测结果。任何一项缺失或跳过，都要补跑。
2. 请审核人核对[来源和许可](sources.md)、[行业包](industry.md)、新增词与易误改的反例，对照[质量指标](verification.md)。保留审核人、结论和具体数据，不写私人输入。
3. 在 Actions 打开[发布词库](../.github/workflows/promote.yml)，选择 `main`，粘贴已审核的 40 位提交号和审核记录，勾选确认后运行。提交变了，需要重新核对。
4. 确认 `lexicon-stable` 已指向该提交。打开轻言左上角的版本菜单，刷新公共词库，再核对已选行业包。

首次发布会创建稳定分支。之后只能向前更新。不要直接推送到稳定分支或修改已发布的编号文件。要撤回词条，把修正后的完整词库发成更高版本。

[发布检查](../packaging/promote-dictionary)会拒绝缺少测试、回退版本、删除旧包和改写历史内容。审核记录保存在运行日志中。审核通过后，工作流给这一条提交写入 `lexicon/review` 状态，链接到审核记录。稳定分支要求 `test`、`replay`、`verify` 和 `lexicon/review` 四项检查通过，禁止强推和删除。
