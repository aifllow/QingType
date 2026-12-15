<div align="center">
  <img src="assets/icon.svg" width="64" alt="">
  <h1>轻言 · QingType</h1>
  <p>给 Ubuntu 的中文输入法。全拼、小鹤双拼，遇到英文接着打。装好离线听写，按住 F8 就能说。</p>
  <p><a href="https://github.com/aifllow/QingType/releases/latest"><strong>下载 Ubuntu 版</strong></a>　·　<a href="#安装">怎么装</a>　·　<a href="https://aifllow.github.io/QingType/A.html?watch">看 48 秒短片</a>　·　<a href="docs/guide.md">使用指南</a>　·　<a href="README.en.md">English</a></p>
  <a href="https://aifllow.github.io/QingType/A.html?watch"><img src="docs/media/show.webp" width="900" alt="轻言短片。中英混打、按住 F8 离线听写、用四个字母调出常用回复"></a>
  <p><a href="https://aifllow.github.io/QingType/strip.mp4"><img src="docs/media/floating.webp" width="760" alt="悬浮条会跟着输入变。选词、录音、整理，下一步按哪个键，一眼就知道。"></a><br>
  <a href="https://aifllow.github.io/QingType/strip.mp4">看 15 秒悬浮条演示</a>　·　<a href="https://aifllow.github.io/QingType/">三套外观</a></p>
</div>

**写「我用 Rust 写代码」，你会切几次输入法？**

试试一口气敲完 `woysRustxpddma`，再按空格。用全拼就敲 `woyongRustxiedaima`。大写的 R 留着，Rust 两边的空格也有了。

发一句「生日快乐」，也可以只敲 `srkl`，在候选里找。想单打一个「银」？打出「银行」，选中这个词，按 `Alt + [` 取第一个字。

我做轻言的起因，说来有点好笑，就是懒。我用惯了小鹤双拼，换台电脑，又得选方案、找词库、把常用的术语添一遍。后来想，要是这些事能少做几遍，我就可以把心思放在要写的话上了。

自己用了好一阵，觉得顺手，索性打个包，分享给大家。谢谢开源社区的前辈们铺好的路。如果你也在找一款简单的输入法，轻言恰好能帮上忙，甚幸。

## 不用背一串快捷键

刚开始拼，悬浮条会提示怎么切换双拼和全拼。按住 F8 听写，它就变成声波和计时器。松手看稿，按 Tab 对照原话，空格确认，Esc 放弃。上面的动图用三套外观演示这些状态。

在「偏好 → 外观」里，可以让它跟着光标，停在屏幕边缘，或只看桌面顶栏。

## 打到最后，才发现中间多敲了一个 f

<img src="docs/media/typo.webp" width="780" alt="输入 nengbadizhizaiffayibianma，候选里找到“能把地址再发一遍吗”">

先看一眼候选。上面这句多敲了一个 `f`。打开拼写建议，回放时正确的整句排在第一位。再导入[语境选词](docs/guide.md#安装可选组件)，它排到了第五位。选中它，轻言也不会把这个错拼记成习惯。

[200 句全拼错键回放](docs/verification.md)里，两版都开了拼写建议和语境选词。1.9 有 35 句能在前五找到原句，1.10 有 76 句。遇到没猜中的，仍能退回去只改那个音节。

## 今天想用哪一款？

<p>
  <a href="docs/media/prism.webp"><img src="docs/media/prism.webp" width="32%" alt="流光，浅色虹彩"></a>
  <a href="docs/media/pulse.webp"><img src="docs/media/pulse.webp" width="32%" alt="声场，暖橙声波"></a>
  <a href="docs/media/orbit.webp"><img src="docs/media/orbit.webp" width="32%" alt="日常，紫色轨迹"></a>
</p>

左起是 **流光、声场、日常**。打开[偏好 → 外观](docs/guide.md#切换外观)，边打边试。明暗可以单独调。也能先看[流光](https://aifllow.github.io/QingType/A.html)、[声场](https://aifllow.github.io/QingType/B.html)和[日常](https://aifllow.github.io/QingType/C.html)的短片。

## 安装

<img src="docs/media/start.webp" width="780" alt="下载 .deb，用 APT 补齐依赖，打开轻言并启用。只打字不用下载模型">

目前提供 **Ubuntu 26.04 x86-64** 安装包，桌面环境为 GNOME，输入框架为 IBus。用过 `./install` 的朋友，请先看[迁移说明](docs/build.md#迁移与卸载)。

1. 下载 [轻言 1.21.0](https://github.com/aifllow/QingType/releases/download/v1.21.0/qingtype_1.21.0_amd64.deb) 和 [SHA-256 校验文件](https://github.com/aifllow/QingType/releases/download/v1.21.0/qingtype_1.21.0_amd64.deb.sha256)，放在同一个目录。
2. 在这个目录打开终端，校验通过后安装。

   ```sh
   sha256sum -c qingtype_1.21.0_amd64.deb.sha256 && sudo apt install ./qingtype_1.21.0_amd64.deb
   ```

3. 打开「轻言 · QingType」，点「启用轻言」。桌面顶栏还没出现轻言时，先按窗口提示操作。

只打字，到这里就装好了。去「试打」敲 `nihaoshijie`，第一次用双拼也可以照着左下角的提示试一遍。

点左上角的版本号，可以[更新轻言或单独刷新公共词库](docs/guide.md#版本与更新)。收录新词不必重装输入法。可以看看[一个新词怎样进入候选](docs/trends.md)。

打开「词库 → [行业词库](docs/industry.md)」，从 12 个领域里挑自己常用的下载。装好「信息技术」，试着连打「这次灰盒测试结束了」。如果首选写成了「回合测试」，看看第五项，选整句就行，省得退回去单打「灰盒」。个人短语和[选词习惯](docs/learning.md)留在本机。

## 按住 F8，说完再松手

在「组件」里勾选「离线听写」（约 419 MiB），查看来源和许可后下载。装好后切到其他输入源，再切回轻言。

把光标放进输入框，按住 F8 说话，松手看预览。按空格送进输入框，按 Esc 放弃。装了「文字整理」后，可以按 Tab 对照原话。

说到「把代码推到 GitHub，明天再看」，不用在英文前后刻意停顿。你接着说，轻言在本机复听上一句。遇到没听清的英文，它会对照几种听法，先核实是不是同一段声音。要是听对了 GitHub，整理时却写成了 Git Hab，轻言还会尝试把拼法换回来，留下改好的标点。

同一句话里，正文和代码可以保留不同的写法。把个人词条设为 NeoDesk，再试试「用 neodesk 打开 `neodesk`」。前一个会写成 NeoDesk，反引号里的照原样留着。

[看悬浮条演示](https://aifllow.github.io/QingType/strip.mp4)　·　[听写和确认](docs/guide.md#听写和确认)

## 一口气说完

试着说「第一步，检查文件。第二步，不要删除备份。」智能整理会把两步分行。说到「怎么换行」，这四个字仍留在原句里。按 `Tab` 就能对照原稿。

如果电脑支持 NVIDIA 加速，装好「长文整理」并开启「说话时预先整理」，轻言就能趁你还在说时加载 4B 模型，松手后少等一会儿。

## 你在背的「古诗」，孩子在听的「故事」

<img src="docs/media/learn.webp" width="780" alt="同一个 gushi，在我在背和我在听之后可以有不同的选词习惯">

在「我在背」后把「故事」改成「古诗」，并不意味着以后每次打 `gushi` 都该出「古诗」。开启共享学习后，如果应用能把修改传回来，轻言会从重复的纠正里记住这个区别。换个语境，原来的偏好仍然在。

[查看或忘记一条习惯](docs/learning.md)　·　[给常用回复设个简码](docs/guide.md#短语和专名)

## 打到一半，前面的字不用从头算

<img src="docs/media/speed.webp" width="780" alt="Rust 输入引擎单机测试，按键到生成候选 P95 为 3.66 毫秒">

「下班的时候顺便帮我带一盒牛奶」。以前一按空格，「一盒」成了「一喝」。装好[语境选词](docs/guide.md#安装可选组件)，现在全拼和小鹤双拼都能把这句一次打对。

多核电脑上，轻言用 Rust 同时查词和组句，连拼写建议也一起算。听写在独立进程里运行，更新词库时也能照常打字。

「我妈妈把我的头发剪得太短了。」以前，轻言会把「剪得」打成「间的」。现在装有语境选词的轻言能把两个字放在一起看，按空格就能选对这句话。[看看新旧两版逐句怎么选](docs/verification.md)。

[架构与源码](docs/architecture.md)　·　[性能和准确率](docs/verification.md)　·　[自己构建 .deb](docs/build.md)

<details>
  <summary>轻言实验室 · 能不能让正确的整句排到第一位？</summary>

  <p><img src="docs/media/research.webp" width="780" alt="小型 Transformer 在离线开发集上从 3716 组首选正确提高到 4237 组"></p>

随包的[逐字选择器](docs/training.md)只有 784 个参数。它借用语境选词算过的分数，每个字都能参考同一句里其他位置的判断。

我们还训练过另一个 Transformer，结合音节、前后字和位置，重新比较一整组候选。6,022 组里，它救回了 673 句，也改错了原本正确的 152 句。这仍是离线实验，安装包没有启用它。正确的句子如果压根没进候选，还得从解码入手。

[看训练过程和失败样本的统计](docs/training.md)　·　[听写怎样比较多次识别结果](docs/corpus.md)
</details>

## 写过的话留在哪里

组词、听写和文字整理都在本机完成。普通听写不保存录音文件，确认联测会留样。选词记录可能包含短词，可以随时[关闭学习或清除记录](docs/guide.md#管理本机记录)。默认每天向 GitHub 检查新版并更新公共词库和启用的行业包，不发送输入内容。点左上角的版本号可以关闭。安装包不带听写和文字整理模型。下载可选组件会连接上游站点，详见[来源与许可](THIRD_PARTY.md)。

[选词和改拼音](docs/guide.md#选词和改拼音) · [短语和专名](docs/guide.md#短语和专名) · [安装可选组件](docs/guide.md#安装可选组件) · [常见问题](docs/guide.md#常见问题)

## 一起改进轻言

一个老是选错的词就值得报。写下按键、实际首选和想要的结果，换掉例子里的真实姓名即可。

[反馈问题](https://github.com/aifllow/QingType/issues/new?template=bug.yml) · [提个建议](https://github.com/aifllow/QingType/issues/new?template=feature.yml) · [给公共词库加词](docs/lexicon.md) · [词库审核中心](docs/promotion.md) · [参与贡献](CONTRIBUTING.md)

## 许可

Copyright © 2026 QingType contributors. [GPL-3.0-or-later](LICENSE)

欢迎使用、修改和分发，包括商业用途。分发受许可覆盖的修改版时，请保留版权和许可声明，标明修改与日期，并按 GPL 提供对应源码。请勿用轻言的名称或图标暗示官方发布或背书。
