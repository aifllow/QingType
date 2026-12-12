<div align="center">
  <img src="assets/icon.svg" width="82" alt="">
  <h1>轻言 · QingType</h1>
  <p>在 Ubuntu 上打中文。会双拼就用双拼，偶尔忘了怎么拆，直接打全拼。</p>
  <p><a href="https://github.com/aifllow/QingType/releases">下载 .deb</a> · <a href="docs/media/typing.mp4">看 14 秒演示</a> · <a href="docs/architecture.md">设计与实现</a> · <a href="README.en.md">English</a></p>
  <a href="docs/media/typing.mp4"><img src="docs/settings.png" width="760" alt="试打页，左边可以打字或听写，右边的声环随输入起伏"></a>
</div>

有时一句话里最麻烦的是夹在中间的几个英文字母。试试直接敲 `woysRustxpddma`，再按空格。你会得到「我用 Rust 写代码」，中途不用切换输入法。

要写一大段，按住 **F8** 说，松开再看一遍。拿不准的地方按 Tab 对照原稿，空格确认，Esc 放弃。键盘和听写共用一份专名表，人名、项目名只需教一次。

<p align="center">
  <a href="docs/media/hud.mp4"><img src="docs/media/strip.gif" width="550" alt="从选词、听写到确认的悬浮条"></a><br>
  <a href="docs/media/hud.mp4">悬浮条演示</a> · <a href="docs/media/hud.png">录音状态</a>
</p>

## 装好就能打字

目前支持 **Ubuntu 26.04、x86-64、GNOME 和 IBus**。从[发布页](https://github.com/aifllow/QingType/releases)下载同一版本的安装包和校验文件。在下载目录运行下面两行。

```sh
sha256sum -c qingtype_1.2.0_amd64.deb.sha256
sudo apt install ./qingtype_1.2.0_amd64.deb
```

打开「轻言 · QingType」，点「启用轻言」，在顶栏切换输入源。若暂时看不到，注销后重新登录。用过早期用户版的朋友，先看[迁移说明](docs/build.md#迁移与卸载)。

键盘不需要模型。想用听写就勾选「离线听写」，约 419 MiB。需要整理口述稿，再选「文字整理」。组件页会一起选好必需的依赖，显示大小、来源和[许可](THIRD_PARTY.md)。确认后才下载。

<details>
  <summary>查看组件、词库、联测和偏好</summary>

  <img src="docs/media/welcome.png" width="760" alt="首次启用和可选组件">
  <p>试打时可以随时改用全拼，练习码也会一起换。</p>
  <img src="docs/media/settings.png" width="760" alt="试打与连打练习">
  <img src="docs/media/phrases.png" width="760" alt="简码和个人短语">
  <img src="docs/media/lab.png" width="760" alt="跟读、校正和样本管理">
  <img src="docs/media/preferences.png" width="760" alt="键盘偏好">

  截图取自 1.2。两段无声视频录于 1.1，听写用的是示例音频。
</details>

## 几个顺手的按键

| 想做的事 | 按键 |
| --- | --- |
| 切换中英文 | 轻按 Shift |
| 换一种拼法，或改变默认拼法 | Tab 或 Ctrl + 分号 |
| 选词，或按编号上屏 | 空格或 1 到 5 |
| 在拼音里按音节移动、删除 | Ctrl + ← / → 或 Ctrl + 退格 |
| 保留原样输入的字母 | 回车 |
| 忘记高亮的已学词 | Ctrl + Delete |
| 整理当前首选句 | Ctrl + 回车 |

## 写下的话留在哪里

组词、识别和整理都在本机完成。普通听写不保存录音文件。「联测」需要你确认才会保存录音和稿件，最多 5 条，超过 24 小时会在下次清理时移除。选词记录可能含有原文短词，可以在「偏好 → 学习」关闭或清除。

## 这套输入法是怎么做的

轻言用 Rust 写成，键盘组词直接在输入引擎里完成。语音识别放在单独的进程里，预览先回来，整理可以稍后完成。输入框换了焦点，轻言会丢弃旧任务的结果。界面跟着按键和音量动，静下来就停止逐帧绘制。

[架构与数据流](docs/architecture.md) · [从源码构建](docs/build.md) · [测试方法和结果](docs/verification.md)

如果一个词总是选错，欢迎在 [Issues](https://github.com/aifllow/QingType/issues) 留下拼法、实际首选和期望结果。把真实姓名换成例子，就能帮我们复现。请别上传个人词库、原始录音或完整配置。

## 许可

Copyright © 2026 QingType contributors. [GPL-3.0-or-later](LICENSE)

欢迎使用、修改和分发，包括商业用途。分发受许可覆盖的修改版时，请保留版权和许可声明，标明修改与日期，并按 GPL 提供对应源码。衍生项目请清楚标注来源，避免用轻言的名称或图标暗示官方发布或背书。
