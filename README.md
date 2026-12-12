<div align="center">
  <img src="assets/icon.svg" width="76" alt="">
  <h1>轻言 · QingType</h1>
  <p>Ubuntu 上的中文输入法。双拼、全拼和英文可以混着打，也能离线听写。</p>
  <p> 其实，已经有了很多非常优秀的输入法，但是我个人总觉得不同的输入法的各种配置十分麻烦或者使用起来不够顺手（一方面是懒，另一原因是因为我习惯了双拼的小鹤输入方案）觉得配置起来比较麻烦。所以，就尝试着能不能设计一个输入法符合自己的习惯： </p>
  <p> 把所有的东西都简化设置好或者交给 AI 来做，我就只管简简单单的使用，不再纠结与各类配置和语料、词库、术语等等……所以基于这个设想就有了 轻言 </p>
  <p>经过一段时间的使用，感觉用起来不错，索性就打包开源分享给大家，如果你也在找一款简单好用的全拼或者双拼（目前双拼只有小鹤方案）输入法，再如果 轻言 恰好能帮到你，甚幸！</p>
  <p>感谢生长在这个时代，AI 帮助我做了很多内容，也感谢开源社区的各位前辈，轻言是个人兴趣维护的项目，感谢开源社区的前辈们的贡献！</p>
  <p>我希望轻言接下来逐渐具备这样的特性：你越自然地使用它，它越了解你的表达习惯，而维护输入法本身所需要付出的精力越来越少。</p>
  <p><a href="https://github.com/aifllow/QingType/releases/latest"><strong>下载 .deb</strong></a>　·　<a href="docs/guide.md">使用指南</a>　·　<a href="docs/media/typing.mp4">看 14 秒演示</a>　·　<a href="README.en.md">English</a></p>
  <a href="docs/media/typing.mp4"><img src="docs/settings.png" width="720" alt="轻言试打页。可以直接打字、按 F8 听写，或照着左下角的提示练习双拼。"></a>
</div>

写「**我用 Rust 写代码**」时，你会切几次输入法？

用小鹤双拼，敲 `woysRustxpddma`。用全拼，敲 `woyongRustxiedaima`。最后按一次空格就好，连 Rust 两边的空格也替你留好了。

## 安装

目前提供 **Ubuntu 26.04 x86-64** 安装包，桌面环境为 GNOME，输入框架为 IBus。用过 `./install` 的朋友，请先看[迁移说明](docs/build.md#迁移与卸载)。

1. 下载 [轻言 1.3.1](https://github.com/aifllow/QingType/releases/download/v1.3.1/qingtype_1.3.1_amd64.deb) 和 [SHA-256 校验文件](https://github.com/aifllow/QingType/releases/download/v1.3.1/qingtype_1.3.1_amd64.deb.sha256)，放在同一个目录。
2. 在这个目录打开终端，校验通过后安装。

   ```sh
   sha256sum -c qingtype_1.3.1_amd64.deb.sha256 && sudo apt install ./qingtype_1.3.1_amd64.deb
   ```

3. 打开「轻言 · QingType」，点「启用轻言」，在桌面顶栏切换输入源。若没看到，注销后重新登录。

只打字，到这里就装好了。去「试打」敲 `nihaoshijie`，第一次用双拼也可以照着左下角的提示试一遍。

窗口左上角显示当前版本。点一下可以[检查更新](docs/guide.md#版本与更新)。从 1.3 起，有新版时点「更新到…」就能安装。系统版会请你授权。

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

## 写过的话留在哪里

组词、听写和文字整理都在本机完成。普通听写不保存录音文件，确认联测会留样。选词记录可能包含短词，可以随时[关闭学习或清除记录](docs/guide.md#管理本机记录)。默认每天向 GitHub 查询一次正式版，不发送输入内容。点左上角的版本号可以关闭。安装包不带模型。下载可选组件会连接上游站点，详见[来源与许可](THIRD_PARTY.md)。

[选词和改拼音](docs/guide.md#选词和改拼音) · [短语和专名](docs/guide.md#短语和专名) · [安装可选组件](docs/guide.md#安装可选组件) · [常见问题](docs/guide.md#常见问题)

## 从按键到上屏

轻言用 Rust 编写。键盘保留原始按键，整句已经有了候选，仍能退回去改一个音节。语音识别在独立进程里运行。切换输入框会取消旧任务，避免把刚才的话写错地方。

[架构图与源码导读](docs/architecture.md) · [构建 .deb](docs/build.md) · [按键延迟与选词实测](docs/verification.md)

## 一起改进轻言

一个老是选错的词就值得报。写下按键、实际首选和想要的结果，换掉例子里的真实姓名即可。

[反馈问题](https://github.com/aifllow/QingType/issues/new?template=bug.yml) · [提个建议](https://github.com/aifllow/QingType/issues/new?template=feature.yml) · [参与贡献](CONTRIBUTING.md)

## 许可

Copyright © 2026 QingType contributors. [GPL-3.0-or-later](LICENSE)

欢迎使用、修改和分发，包括商业用途。分发受许可覆盖的修改版时，请保留版权和许可声明，标明修改与日期，并按 GPL 提供对应源码。请勿用轻言的名称或图标暗示官方发布或背书。
