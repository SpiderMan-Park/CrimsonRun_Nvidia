# CrimsonRun Nvidia

<p align="center">
  <img src="assets/logo.png" alt="CrimsonRun 标志" width="420">
</p>

CrimsonRun 是一款本地游戏启动器。将游戏所在的文件夹添加到库中，即可从同一处启动游戏、查看游玩记录、检查文件和备份存档。默认界面为简体中文，可在「设置 → 常规 → 语言」切换语言。

仓库根目录是 CrimsonRun 启动器，[Crimson 引擎](engine/) 是 Crimson 引擎的独立 Rust 工作区。启动器与引擎分别按各自目录中的 MIT 和 GPL-3.0-or-later 许可证发布。

## 快速上手

1. 打开 CrimsonRun，点击「添加游戏」，或把游戏文件夹拖进窗口。
2. 检查识别结果。需要单独启动器或兼容程序的游戏，在「可执行文件」中选择该程序，并在「启动参数」中填写它需要的选项。
3. 点击「添加到游戏库」，打开游戏页面并点击「启动」。

Windows 游戏可在 Windows 上直接启动。macOS 和 Linux 上的 Windows 游戏需要安装 Wine。Xbox 主机程序需要相应平台或可用的兼容环境。CrimsonRun 会调用你选定的可执行程序。


Windows 便携版可从已有的同版本游戏目录中启动。内置的引擎、键位和 NVIDIA 插帧组件由构建时提供的本地文件决定。启动器也会识别游戏目录中已有的执行器和运行组件。

## 主要功能

- **游戏库** · 搜索、收藏、隐藏、排序，以及记录游玩时长和最近活动。
- **文件检查** · 快速检查文件是否存在及大小是否匹配。完整检查使用 BLAKE3 校验文件内容。可以在游戏正常运行时记录一份文件基准。
- **病毒扫描** · 调用本机杀毒软件检查游戏的可执行文件和脚本。
- **存档备份** · 可通过 Ludusavi 数据库查找常见存档位置。在首次启动前和每次游玩后备份，也可同步到指定文件夹。
- **游戏详情与封面** · 可配置 SteamGridDB、IGDB 和 Discord。
- **启动选项** · 支持工作文件夹、环境变量、启动方案、桌面快捷方式和 `crimsonrun://play/<游戏 ID>` 链接。

## 构建

需要稳定版 [Rust](https://rustup.rs/) 和 [Bun](https://bun.sh/) 1.4。Windows 需要 Visual Studio 的 C++ 桌面开发工具和 WebView2，macOS 需要 Xcode 命令行工具。Linux 构建依赖见下方贡献指南。

```sh
bun install --frozen-lockfile
bun run dev
bun run build
```

`bun run dev:web` 可在浏览器中打开包含示例游戏的开发界面。打包结果位于 `target/release/bundle`。Windows x64 也可用 `bun run tauri build --no-bundle` 生成独立程序。

在 Windows 上构建带引擎的启动器时，先在本地打包引擎：

~~~powershell
Push-Location engine
cargo build --locked --profile diag --features diagnostics -p crimson
Pop-Location
python tools/build_crimson_portable.py --local-engine engine/target/diag/crimson.exe
bun run tauri build --no-bundle
~~~

[键帽打包脚本](tools/build_crimson_prompts.py) 和[NVIDIA 运行库打包脚本](tools/build_nvidia_runtime.py) 使用本地输入。游戏文件、运行库、缓存以及生成的打包资源存放在 Git 之外。详情见[引擎资源说明](engine/docs/asset-policy.md)。

## 数据位置

| 系统 | 游戏库、设置和备份 |
| --- | --- |
| Windows | `%APPDATA%\CrimsonRun` |
| macOS | `~/Library/Application Support/CrimsonRun` |
| Linux | `$XDG_DATA_HOME/CrimsonRun`，默认 `~/.local/share/CrimsonRun` |

可用 `CRIMSONRUN_DATA_DIR` 指定其他数据目录。有关网络请求和本地数据的说明，请参阅 [隐私说明](PRIVACY.md)。

## 项目文档

- [贡献指南](CONTRIBUTING.md)
- [更新日志](CHANGELOG.md)
- [MIT 许可证](LICENSE)
