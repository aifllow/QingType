# 构建与安装

在 Ubuntu 26.04 amd64 上准备 Rust 1.93 或更新版本、Cargo 和系统依赖。

```sh
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev \
  libibus-1.0-5 ibus ibus-table libpinyin15 libpinyin-data libopencc1.1 libopencc-data \
  libimepinyin-dev libimecore-dev libfcitx5utils-dev libboost-dev libime-data libime-data-language-model \
  pipewire-bin wamerican dbus-daemon wget ca-certificates tar bzip2 perl desktop-file-utils
packaging/build-deb
```

构建脚本校验 sherpa-onnx 静态库，按 Cargo.lock 编译并汇总第三方声明。首次构建需要联网获取依赖，构建和安装都不会下载模型。产物在 `dist/`。安装前先核对同一版本的校验文件。

```sh
cd dist
sha256sum -c qingtype_1.7.0_amd64.deb.sha256
sudo apt install ./qingtype_1.7.0_amd64.deb
qingtype welcome
```

「组件」页可从应用顶栏再次打开。复听模型安装后，到「偏好 → 听写 → 识别方案」选择，长文整理在同页选择「优先使用 4B」。没有相应模型时可继续用键盘。

## 迁移与卸载

**继续用用户版**。从 1.3 至 1.6 更新，先运行下列命令，再点轻言左上角的版本号。即使这些库已作为间接依赖安装，这一步也能让 APT 保留它们。缺少依赖时，旧版可能提示「更新包校验失败」。

```sh
sudo apt install libimepinyin0 libimecore0 libime-data libime-data-language-model
```

**从用户版换到系统包**。如果以前用过 `./install`，先结束手头的输入，运行已装的轻言移除用户版程序和注册项，再用 APT 安装系统包。无需编译新版。APT 会装好依赖。

```sh
"${XDG_DATA_HOME:-$HOME/.local/share}/qingyan/app/qingyan" install --detach
```

两种方式都保留词库、设置和模型。窗口更新后请注销并重新登录。移除用户版会重启当前用户的 IBus。1.2 及更早版本需手动升级，先装齐本文开头的构建依赖，再到新版源码目录运行 `./install`。

卸载系统版时，先确认有另一个可用的键盘布局，在 GNOME 键盘设置中移除轻言，然后运行 `sudo apt remove qingtype`。个人文件仍留在[用户目录](architecture.md#哪些东西会留下来)。

## 在源码目录试用

```sh
cargo build --locked --release
./launch settings
./launch setup
```

上面的命令只打开窗口。需要让其他应用也能输入时，选择系统包，或用 `./install` 安装当前用户版。不要同时安装两个版本。用户版卸载命令为 `./install --uninstall`，会删除运行模型，保留个人设置和学习数据。
