<div align="center">
  <img src="assets/icon.svg" width="76" alt="">
  <h1>轻言 · QingType</h1>
  <p>Ubuntu 上的中文输入法。小鹤双拼、全拼和英文可以混着打，也能离线听写。</p>
</div>

**说来有点好笑，我动手做了个输入法，起因倒是懒。**

我用惯了小鹤双拼。好用的输入法很多，可每次换一个，总得重新挑方案、调设置、找词库，还要把常用的术语一个个添回来。

于是我想，能不能把这些琐事交给输入法？能预先设好的就先设好，常用的词、惯用的说法，平时打字、说话时慢慢记住。打开电脑，我只管写。

就这样，有了轻言。

自己用了一段时间，觉得挺顺手，索性打个包，开源分享给大家。轻言是我凭兴趣维护的个人项目。很庆幸生在这个时代，有 AI 帮我把许多想法做出来，也有开源社区的前辈们铺好的路。

> 我希望，轻言越用越懂你，而你需要花在它身上的心思越来越少。

目前轻言支持全拼，双拼只做了我最熟悉的小鹤方案。如果你也在找一款简单顺手的输入法，轻言恰好能帮上忙，甚幸。

<div align="center">
  <p><a href="https://github.com/aifllow/QingType/releases/latest"><strong>下载 .deb</strong></a>　·　<a href="docs/guide.md">使用指南</a>　·　<a href="docs/media/typing.mp4">看 14 秒演示</a>　·　<a href="README.en.md">English</a></p>
  <a href="docs/media/typing.mp4"><img src="docs/settings.png" width="720" alt="轻言试打页。可以直接打字、按 F8 听写，或照着左下角的提示练习双拼。"></a>
</div>

写「**我用 Rust 写代码**」时，你会切几次输入法？

用小鹤双拼，敲 `woysRustxpddma`。用全拼，敲 `woyongRustxiedaima`。最后按一次空格就好，连 Rust 两边的空格也替你留好了。

## 安装

目前提供 **Ubuntu 26.04 x86-64** 安装包，桌面环境为 GNOME，输入框架为 IBus。用过 `./install` 的朋友，请先看[迁移说明](docs/build.md#迁移与卸载)。

1. 下载 [轻言 1.9.0](https://github.com/aifllow/QingType/releases/download/v1.9.0/qingtype_1.9.0_amd64.deb) 和 [SHA-256 校验文件](https://github.com/aifllow/QingType/releases/download/v1.9.0/qingtype_1.9.0_amd64.deb.sha256)，放在同一个目录。
2. 在这个目录打开终端，校验通过后安装。

   ```sh
   sha256sum -c qingtype_1.9.0_amd64.deb.sha256 && sudo apt install ./qingtype_1.9.0_amd64.deb
   ```

3. 打开「轻言 · QingType」，点「启用轻言」。桌面顶栏还没出现轻言时，先按窗口提示操作。

只打字，到这里就装好了。去「试打」敲 `nihaoshijie`，第一次用双拼也可以照着左下角的提示试一遍。

点左上角的版本号，可以[更新轻言或单独刷新公共词库](docs/guide.md#版本与更新)。收录新词不必重装输入法。可以看看[一个新词怎样进入候选](docs/trends.md)。

做开发常打「重采样」，写财报常打「市盈率」。打开「词库 → [行业词库](docs/industry.md)」，挑自己用得上的下载。个人短语和[选词习惯](docs/learning.md)留在本机。

## 按住 F8，说完再松手

在「组件」里勾选「离线听写」（约 419 MiB），查看来源和许可后下载。装好后切到其他输入源，再切回轻言。

把光标放进输入框，按住 F8 说话，松手看预览。按空格送进输入框，按 Esc 放弃。装了「文字整理」后，可以按 Tab 对照原话。

<p align="center">
  <a href="docs/media/hud.mp4"><img src="docs/media/strip.gif" width="550" alt="悬浮条演示，显示选词、录音和确认状态"></a><br>
  <a href="docs/media/hud.mp4">播放悬浮条演示</a>　·　<a href="docs/media/hud.png">查看录音状态</a>
</p>

<details>
  <summary>看看组件、浅色界面、词库、联测和偏好</summary>

  <p>每个组件都能单独查看大小和许可。已有的组件会标出来。</p>
  <img src="docs/media/welcome.png" width="720" alt="组件选择和启用入口">
  <p>试打也能练双拼。切换拼法，练习提示跟着换。</p>
  <img src="docs/media/settings.png" width="720" alt="浅色试打页">
  <p>给常用回复设个简码。人名和项目名放到共享专名里，听写纠错也用得上。</p>
  <img src="docs/media/phrases.png" width="720" alt="个人短语和共享专名">
  <p>想知道哪几个字容易听错，可以用「联测」跟读一句。</p>
  <img src="docs/media/lab.png" width="720" alt="跟读、纠错和本机样本">
  <img src="docs/media/preferences.png" width="720" alt="键盘偏好">
  <p>窗口截图取自 1.3。两段无声视频录于 1.1，听写用的是示例音频。</p>
</details>

## 一口气说完

试着说「第一步，检查文件。第二步，不要删除备份。」智能整理会把两步分行。说到「怎么换行」，这四个字仍留在原句里。按 `Tab` 就能对照原稿。

## 一个词，什么时候该改

说「推送到 ktHub 的仓库」，轻言会试着把它写成 GitHub。说「仓库名为 ktHub」，它会保留你给仓库起的名字。自己添的专名优先。

同一个词在相似的场景里改过几次，轻言会逐渐记住你的写法。想看看它记住了什么，打开「偏好 → 学习」就能逐条查看和删除。

## 写过的话留在哪里

组词、听写和文字整理都在本机完成。普通听写不保存录音文件，确认联测会留样。选词记录可能包含短词，可以随时[关闭学习或清除记录](docs/guide.md#管理本机记录)。默认每天向 GitHub 检查新版并更新公共词库和启用的行业包，不发送输入内容。点左上角的版本号可以关闭。安装包不带听写和文字整理模型。下载可选组件会连接上游站点，详见[来源与许可](THIRD_PARTY.md)。

[选词和改拼音](docs/guide.md#选词和改拼音) · [短语和专名](docs/guide.md#短语和专名) · [安装可选组件](docs/guide.md#安装可选组件) · [常见问题](docs/guide.md#常见问题)

## 从按键到上屏

轻言用 Rust 编写。键盘保留原始按键，整句已经有了候选，仍能退回去改一个音节。语音识别在独立进程里运行。切换输入框会取消旧任务，避免把刚才的话写错地方。

[架构图与源码导读](docs/architecture.md) · [构建 .deb](docs/build.md) · [按键延迟与选词实测](docs/verification.md) · [整句排序实验](docs/training.md)

## 一起改进轻言

一个老是选错的词就值得报。写下按键、实际首选和想要的结果，换掉例子里的真实姓名即可。

[反馈问题](https://github.com/aifllow/QingType/issues/new?template=bug.yml) · [提个建议](https://github.com/aifllow/QingType/issues/new?template=feature.yml) · [给公共词库加词](docs/lexicon.md) · [词库审核中心](docs/promotion.md) · [参与贡献](CONTRIBUTING.md)

## 许可

Copyright © 2026 QingType contributors. [GPL-3.0-or-later](LICENSE)

欢迎使用、修改和分发，包括商业用途。分发受许可覆盖的修改版时，请保留版权和许可声明，标明修改与日期，并按 GPL 提供对应源码。请勿用轻言的名称或图标暗示官方发布或背书。
