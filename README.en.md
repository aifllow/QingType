# 轻言 · QingType

A Chinese input method for GNOME on Ubuntu 26.04 x86-64. Mix Xiaohe Shuangpin, full Pinyin and English in the same sentence. Type `woysRustxpddma` and press Space for “我用 Rust 写代码”.

[中文](README.md) · [Releases](https://github.com/aifllow/QingType/releases) · [Demo](docs/media/typing.mp4) · [Voice indicator](docs/media/hud.mp4)

[![Typing in QingType](docs/settings.png)](docs/media/typing.mp4)

Download the package and its checksum from the same release. From the download directory, run

```sh
sha256sum -c qingtype_1.2.0_amd64.deb.sha256
sudo apt install ./qingtype_1.2.0_amd64.deb
```

Open **轻言 · QingType** and choose **启用轻言**. Select the new IBus input source in GNOME. Sign out and back in if it hasn't appeared. The interface is in Chinese.

The keyboard works offline without additional models. In **组件**, choose **离线听写** for dictation. Hold F8 to speak, release to preview, then press Space to insert or Esc to discard. Tap Shift to switch between Chinese and English.

Processing runs locally. Downloads contact upstream hosts only when requested. Ordinary dictation does not save audio files. Confirmed test samples are kept locally, up to five at a time, and expire after 24 hours. Use made-up examples when reporting issues.

[Build and migration](docs/build.md) · [Architecture](docs/architecture.md) · [Third-party terms](THIRD_PARTY.md) · [GPL-3.0-or-later](LICENSE)
