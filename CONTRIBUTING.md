# 贡献指南

欢迎反馈问题、提出建议，或完善 CrimsonRun 的代码和文档。

## 准备开发环境

1. 安装稳定版 Rust 和 Bun 1.4。
2. 安装对应系统的依赖。
   - Windows · Visual Studio 的「使用 C++ 的桌面开发」工作负载和 WebView2。
   - macOS · 运行 `xcode-select --install` 安装命令行工具。
   - Debian / Ubuntu · 安装下面列出的软件包。
3. 在项目根目录运行 `bun install --frozen-lockfile`，再运行 `bun run dev`。

```sh
sudo apt install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf libssl-dev libxdo-dev
```

只修改界面时，可以运行 `bun run dev:web`。使用单独的数据目录可以让开发版使用独立的游戏库。

```sh
CRIMSONRUN_DATA_DIR=/tmp/crimsonrun-dev bun run dev
```

Windows PowerShell 使用下面的命令。

```powershell
$env:CRIMSONRUN_DATA_DIR = "$env:TEMP\crimsonrun-dev"
bun run dev
```

## 项目结构

| 路径 | 内容 |
| --- | --- |
| `crates/crimsonrun-core/src` | 游戏库、可执行文件识别、校验、病毒扫描、存档和启动逻辑。 |
| `src-tauri/src` | 桌面命令、系统托盘、游玩会话和桌面集成。 |
| `src` | SolidJS 界面、语言资源和样式。 |
| `assets` | 横版标志和方形图标源图。 |

## 提交改动

请使用 Conventional Commits 命名，例如 `feat: 增加启动选项`、`fix: 修复存档路径选择` 或 `docs: 补充构建说明`。提交前运行下面的检查，并在合并请求中写明验证步骤。报告问题时请附上版本、系统和复现步骤。

```sh
cargo fmt --all --check
cargo test --workspace
bun run lint
```

## 发布

将版本变更合并到 `main` 后，Release Please 会根据提交标题生成发布 PR 和更新日志。合并发布 PR 后，工作流会构建 Windows、macOS 和 Linux 的安装包。

为自己的 GitHub 仓库启用应用内更新时，在根 `Cargo.toml` 的 `[workspace.package]` 中设置 `repository`，并在桌面包的 `[package]` 中继承该字段。在 `src-tauri/tauri.conf.json` 中设置 `plugins.updater` 的 `pubkey` 和 HTTPS `endpoints`，启用 `bundle.createUpdaterArtifacts`，并在发布工作流里启用 `includeUpdaterJson`。签名私钥和口令应通过 CI 密钥传入。
