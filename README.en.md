<div align="center">
  <img src="assets/icon.svg" width="76" alt="">
  <h1>QingType · 轻言</h1>
  <p>A Chinese input method for Ubuntu, with mixed Chinese and English typing and optional offline dictation.</p>
  <p><a href="https://github.com/aifllow/QingType/releases/latest">Download .deb</a> · <a href="https://aifllow.github.io/QingType/A.html?watch">48-second demo</a> · <a href="README.md">中文</a></p>
  <a href="https://aifllow.github.io/QingType/A.html?watch"><img src="docs/media/show.webp" width="720" alt="Mixed typing, offline dictation and custom shortcuts"></a>
  <p><a href="https://aifllow.github.io/QingType/strip.mp4"><img src="docs/media/floating.webp" width="760" alt="The floating bar shows the next key to press as you type, dictate or review."></a><br>
  <a href="https://aifllow.github.io/QingType/strip.mp4">Watch the floating bar</a>　·　<a href="https://aifllow.github.io/QingType/">Explore the themes</a></p>
</div>

Try typing **我用 Rust 写代码** without switching keyboards. Enter `woyongRustxiedaima` in full Pinyin or `woysRustxpddma` in Xiaohe Shuangpin. Press Space once. QingType keeps the capital R and adds the spaces around Rust.

Try `srkl` for 生日快乐 (happy birthday). To pick a single character, highlight a short word such as 银行 and press `Alt + [` for 银 or `Alt + ]` for 行.

Under **偏好 → 外观**, pick [Prism](docs/media/prism.webp), [Pulse](docs/media/pulse.webp) or [Orbit](docs/media/orbit.webp). Type in the preview to see it respond. You can adjust light and dark mode separately.

On multicore systems, QingType looks up words and builds full sentences in parallel. If the first choice has a wrong character, look for the complete sentence further down the list. While you keep talking, QingType can review the previous phrase locally. It checks where an English word fell in the recording before filling in a missing sound. On supported NVIDIA systems, it can load the optional editor while you are still speaking. The [benchmarks](docs/verification.md) distinguish shipping features from our [experimental Transformer reranker](docs/training.md).

Type 我妈妈把我的头发剪得太短了 (Mom cut my hair too short). With the optional context model, QingType 1.19 picks 剪得 over the similar-sounding 间的 by checking both characters together. [See how often it works on fresh messages](docs/verification.md).

## Install

The package targets **Ubuntu 26.04 x86-64 with GNOME and IBus**. The interface is in Chinese. If you previously ran `./install`, run `./install --detach` from the 1.8 source tree before installing the system package. It keeps your settings and models.

Download the [Debian package](https://github.com/aifllow/QingType/releases/download/v1.21.0/qingtype_1.21.0_amd64.deb) and [checksum](https://github.com/aifllow/QingType/releases/download/v1.21.0/qingtype_1.21.0_amd64.deb.sha256) into the same directory. Open a terminal there and run

```sh
sha256sum -c qingtype_1.21.0_amd64.deb.sha256 && sudo apt install ./qingtype_1.21.0_amd64.deb
```

Open **轻言 · QingType**, click **启用轻言** and pick QingType in the top bar. Sign out and back in if it hasn't appeared. The keyboard needs no model downloads.

Click the version in the top left to update QingType, refresh the [public dictionary](docs/lexicon.md) or turn off daily checks. New terms arrive independently of app releases. Select optional [domain dictionaries](docs/industry.md) under **词库 → 行业词库**. The system package requires administrator approval. From 1.8 onward, keep the update window active while QingType reloads when idle. Upgrading from 1.7? Finish typing and dictation, reopen QingType and choose **组件 → 加载新版**. If reloading is unavailable, save your work and sign out and back in. For older per-user installs, check the [system libraries](docs/build.md#迁移与卸载) before updating. The .deb installs them through APT.

## Try it

| Key | Action |
| --- | --- |
| Tap Shift | Switch between Chinese and English |
| Tab while composing | Try the other Pinyin layout for this phrase |
| Space or 1–5 | Select a candidate |
| Enter while composing | Insert the letters as typed |
| Esc | Discard the pending text |

Install the subject dictionaries you need under **词库 → 行业词库**. QingType can pick out a term in the middle of a sentence and offer the full sentence at the end of the first page. Your first choice stays in place.

For dictation, open **组件**, select **离线听写** (about 419 MiB), review the terms and download. Switch to another input source and back to QingType. Focus a text field and hold F8 to speak, release to preview and press Space to insert. [Watch the voice indicator](https://aifllow.github.io/QingType/strip.mp4).

Typing, speech recognition and editing run locally. QingType learns from repeated corrections in similar contexts. You can review and delete individual entries under **偏好 → 学习**. Ordinary dictation does not save audio files. Confirmed test recordings are kept locally, up to five at a time, and removed at the next cleanup after 24 hours. Update checks contact GitHub without sending your text, word lists or audio. Please report issues using invented examples.

[User guide](docs/guide.md) · [Architecture](docs/architecture.md) · [Build](docs/build.md) · [Contribute](CONTRIBUTING.md) · [Third-party terms](THIRD_PARTY.md) · [GPL-3.0-or-later](LICENSE)
