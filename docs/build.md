# 构建与安装

在 Ubuntu 26.04 amd64 上准备 Rust 1.93 或更新版本、Cargo 和系统依赖。

```sh
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev \
  libibus-1.0-5 ibus ibus-table libpinyin15 libpinyin-data libopencc1.1 libopencc-data \
  pipewire-bin wamerican dbus-daemon wget ca-certificates tar bzip2 perl desktop-file-utils
packaging/build-deb
```

构建脚本校验 sherpa-onnx 静态库，按 Cargo.lock 编译并汇总第三方声明。首次构建需要联网获取依赖，构建和安装都不会下载模型。产物在 `dist/`。安装前先核对同一版本的校验文件。

```sh
cd dist
sha256sum -c qingtype_1.5.0_amd64.deb.sha256
sudo apt install ./qingtype_1.5.0_amd64.deb
qingtype welcome
```

「组件」页可从应用顶栏再次打开。复听模型安装后，到「偏好 → 听写 → 识别方案」选择，长文整理在同页选择「优先使用 4B」。没有相应模型时可继续用键盘。

## 迁移与卸载

保留用户版时，在新版源码目录运行 `./install` 即可原地升级，已有词库、设置和模型会保留。升级会重启当前用户的 IBus。

如果之前通过源码的 `./install` 安装过轻言，在安装系统包**之前**，从本版源码目录运行 `./install --detach`。它移除当前用户版的程序和注册项，保留词库、设置和模型。操作会重启用户的 IBus，建议先结束正在进行的输入。新装用户跳过这步。

卸载系统版时，先确认有另一个可用的键盘布局，在 GNOME 键盘设置中移除轻言，然后运行 `sudo apt remove qingtype`。个人文件仍留在[用户目录](architecture.md#哪些东西会留下来)。

## 在源码目录试用

```sh
cargo build --locked --release
./launch settings
./launch setup
```

上面的命令只打开窗口。需要让其他应用也能输入时，选择系统包，或用 `./install` 安装当前用户版。不要同时安装两个版本。用户版卸载命令为 `./install --uninstall`，会删除运行模型，保留个人设置和学习数据。
