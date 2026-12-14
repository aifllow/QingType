# 构建与安装

普通用户请按[安装步骤](../README.md#安装)用 APT 安装系统包。APT 会按已安装版本补齐运行依赖，安装前会列出改动。只在当前账号使用源码版时可以直接运行下方的用户版安装器。两种安装方式择一。

## 安装当前用户版

在 Ubuntu 26.04 amd64 的 GNOME 终端里进入源码目录，使用普通账号运行。

```sh
./install --check
./install
```

第一条只检查，可以跳过。第二条检查系统架构、桌面会话和输入框架，按[系统包的依赖清单](../packaging/control)核对软件包和最低版本。Wayland 会话会检查 Xwayland。需要编译时还会检查 Rust、Cargo 和开发包。发现缺项会列出软件包并请求 APT 授权。无法授权时，请在桌面终端按提示补齐依赖，再运行 `./install`。

轻言不会替你更换 Fcitx 等输入框架，也不会自动下载模型。安装器会保留原有输入源，预检轻言的注册文件。首次安装后如果当前桌面还找不到轻言，请先保存工作，正常注销并重新登录。

## 构建系统包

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
sha256sum -c qingtype_1.13.0_amd64.deb.sha256
sudo apt install ./qingtype_1.13.0_amd64.deb
qingtype welcome
```

「组件」页可从应用顶栏再次打开。复听模型安装后，到「偏好 → 听写 → 识别方案」选择，长文整理在同页选择「优先使用 4B」。没有相应模型时可继续用键盘。

## 迁移与卸载

**继续用用户版**。从 1.8 起，窗口更新会在校验安装包后检查新版所需的运行依赖，缺少时通过系统授权请求 APT 补齐。取消授权会保留原程序。从旧版升级也可在新版源码目录运行 `./install`。

使用 1.3 至 1.6 的旧窗口更新，先运行下列命令，再点轻言左上角的版本号。即使这些库已作为间接依赖安装，这一步也能让 APT 保留它们。缺少依赖时，旧版可能提示「更新包校验失败」。

```sh
sudo apt install libimepinyin0 libimecore0 libime-data libime-data-language-model
```

**从用户版换到系统包**。完成输入和听写后，在 1.8 或更新版的源码目录运行下面的命令，再用 APT 安装系统包。安装器优先使用已装的 1.8 或更新版。更早的卸载器会重启整个 IBus，因此迁移旧版时可能需要编译新版安装器。

```sh
./install --detach
```

切换到系统包后，当前会话的 IBus 可能还记着已移除的用户版路径。如果顶栏能看到轻言却无法输入，请保存工作后注销并重新登录，让 IBus 读取系统包的注册文件。

迁移和更新都保留词库、设置和模型。1.2 及更早版本需在新版源码目录运行 `./install` 手动升级。升级后可在「组件」查看[实际运行状态](guide.md#版本与更新)。

卸载系统版时，先确认有另一个可用的键盘布局，在 GNOME 键盘设置中移除轻言，然后运行 `sudo apt remove qingtype`。个人文件仍留在[用户目录](architecture.md#哪些东西会留下来)。

## 在源码目录试用

```sh
cargo build --locked --release
./launch settings
./launch setup
```

上面的命令只打开窗口。需要让其他应用也能输入时，选择系统包，或用 `./install` 安装当前用户版。不要同时安装两个版本。用户版卸载命令为 `./install --uninstall`，会删除运行模型，保留个人设置和学习数据。
