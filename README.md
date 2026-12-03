# CrimsonRun Nvidia

<p align="center">
  <img src="assets/logo.png" width="340" alt="CrimsonRun">
</p>

**Windows x64 上的 GTA VI 1.0.2.1 键鼠试玩客户端。玩家只需提供完整的游戏本体。**

单文件客户端 `CrimsonRun.exe` 内置融合引擎、三档画质推荐、着色器与管线预热工具，以及离线运行库。首次启动和游玩都无需另装 SDK、下载 DLL 或配置手柄。

[开始游玩](#开始游玩) · [画质与帧率](#画质与帧率) · [键鼠操作](#键鼠操作) · [预热](#预热) · [存档与恢复](#存档与恢复) · [从源码构建](#从源码构建)

## 开始游玩

1. 把 `CrimsonRun.exe` 放在 `game_scarlett_master.exe` 旁边，双击 `CrimsonRun.exe`。也可以从别处运行客户端，再点「快速启动 → 选择游戏目录」。
2. 可先打开「着色器与管线预热」提前编译。保留「自动推荐」，点「启动游戏」。首次进入时按游戏提示完成初始化。
3. 进入 3D 场景后，等游戏完成一次保存再退出。要提前编译用过的渲染管线，可在下次启动前运行[预热](#预热)。

电脑需要支持 AVX2 的处理器，以及支持 D3D12、Shader Model 6.6 和网格着色器的显卡与驱动。游戏目录和用户数据目录都需要写入权限。

**找不到游戏？** 请选择直接包含 `game_scarlett_master.exe`、`MicrosoftGame.config`、`data.rpf`、`common.rpf` 和 `shaders.rpf` 的目录。请保留游戏的完整文件结构。

### 客户端会写入什么

| 组件 | 何时使用 |
| --- | --- |
| `Crimson.exe` | 客户端在游戏目录释放并校验内置引擎。已识别的旧版会在启动时更新。遇到来源不明的同名文件，客户端会保留它并提示冲突。 |
| WebView2 | 优先使用系统已有的兼容版本。缺少时从内置微软离线包解压到 `%LOCALAPPDATA%\CrimsonRun\runtime`。首次解压约需 1.4 GiB 可用空间，之后约占 946 MiB。 |
| NVIDIA Streamline 和 VC++ x64 | 启用插帧时解压到游戏目录的 `crimson-nvidia-fg-runtime`，逐文件校验。无需修改系统 DLL。 |

日常从 `CrimsonRun.exe` 启动。游戏资源包保持原样，存档、个人设置和图形缓存由本机生成。可在「设置 → 关于」查看内置组件和许可证。

## 画质与帧率

| 档位 | 主机模式 | 输出目标 | 纹理 | 默认原生帧率上限 |
| --- | --- | --- | --- | --- |
| 低 | Series S | 1080p | 大纹理减半 | 30 FPS |
| 中 | Series X | 1080p | 中等 | 40 FPS |
| 高 | Series X，亦可选 Series S | X 为 1440p，S 为 1080p | 完整 | 60 FPS |

自动推荐会检查当前显存预算、内存余量、处理器和屏幕，并参考相同引擎与驱动下的游玩记录。8 GB 显卡通常选低档。高档通常需要 16 GB 显存、32 GB 内存、12 个逻辑处理器和 1440p 屏幕。手动选档优先。

- **调帧率**　在「快速启动 → 游戏设置 → 画面与帧率」选择跟随档位、30、40、60 FPS 或不限。单独改上限可以保留自动选档，下次启动生效。
- **看帧率**　右上角第一项是实际渲染的 FPS，ms 是每帧平均耗时。插帧生效时另列驱动报告的倍率与估算显示帧率，例如 `60.0 FPS   16.7 ms   FG ×2   ~120.0 FPS`。按 `F3` 可切换简洁模式、显存读数或隐藏面板。
- **试插帧**　选高档，打开「游戏设置 → 画面与帧率」，选择 Series S 或 Series X，再选择 NVIDIA 插帧倍率。保存后仍使用高档纹理，启动器会记住主机模式和倍率。RTX 40 系列可选 2×，RTX 50 系列可选 2×、3×、4×、5×、6×，实际倍率由驱动报告。启用插帧时客户端会加载内置的 DLSS 质量模式。首次使用和全部预热均无需另行下载组件。三档默认关闭插帧和光追。

**30、40、60 FPS 都是上限。** 复杂场景或显存不足时，实际帧率可能低于 30 FPS。游戏可动态缩放场景分辨率，表中的输出目标指最终画面尺寸。

选择插帧倍率后，游戏窗口在前台、连续 2 秒原生均值达到 58 FPS 且至少 95% 的帧不超过 20 毫秒时才开始插帧。运行中每半秒复查，低于 50 FPS、超过 5% 的帧慢于 25 毫秒，或单帧达到 50 毫秒时暂停。恢复稳定后自动重新启用。

启动器识别到 Core i9-13900K 时，将游戏线程交给 Windows 调度。Darner 在这款处理器上测到，固定绑定核心时每帧多花 4.7 毫秒。[上游测试说明](https://git.gtahub.st/github/codefloe.com--TrustNo1--Darner/src/tag/v2026.12.02.02/apps/darner/src/play.rs#L226)

低档按需映射大缓冲区中的内存页。RTX 5060 在同一段过场关闭插帧测试四轮，共享显存平均少用 3.77 GiB，进程提交内存少用 3.84 GiB。两组原生帧率平均为 23.55 与 23.78 FPS。

## 键鼠操作

鼠标始终控制视角。打开菜单或切出窗口时自动释放光标。实体手柄输入已屏蔽。游戏仍可能显示「控制器」页签，控制方案中的按键提示会随绑定更新。

| 默认操作 | 键鼠输入 |
| --- | --- |
| 移动、奔跑 | `W A S D`、`Ctrl` |
| 瞄准、开火 | 鼠标右键、鼠标左键 |
| 确认、返回 | `Shift` 或 `Enter`、`R` 或 `Backspace` |
| 上下载具、掩护 | `F`、`Q` |
| 驾驶时加速、制动、纵向倾斜 | `W`、`S`、`1` / `2` |
| 地图、暂停 | `V`、`Esc` |

在「键位绑定」中可修改 20 项输入。每项最多两个键，同一个键只能分给一项。鼠标灵敏度和反转垂直轴在「游戏设置 → 鼠标与视角」中调整。更改在下次启动时生效。

## 预热

首次游玩前即可打开「快速启动 → 着色器与管线预热」，选择范围并点「开始预热」。

| 范围 | 会编译哪些管线 |
| --- | --- |
| 常用管线 · 推荐 | 以往游玩时实际绘制过的管线。首次使用会从游戏包还原并预热管线 |
| 全部已知管线 | 游戏包内可还原的管线和本机历次记录的组合，可能耗时数小时 |

启动器读取游戏自带的 `shaders.rpf`，转换着色器，并根据着色器和渲染状态还原管线描述。本机驱动按所选范围编译，最后把加载时用到或曾经编译很慢的管线写进游戏启动时读取的 D3D12 管线库。暂停后再次开始会复用已完成的兼容记录。界面将游戏包内还原的描述数与驱动实际编译进度分别显示。

在 RTX 5060 上，游戏版本 1.0.2.1 的 25,889 条着色器均可预热，包括 195 条体素化几何着色器和 1 条自适应阴影计算着色器。升级后直接运行预热即可，启动器会检查并复用兼容的管线缓存。

客户端内置 2,153 个常用管线的内容标识。每个标识都来自实玩记录，并与游戏包里可还原的完整描述逐字节核对。首次预热和「全部已知管线」会把与当前游戏匹配的组合一并送入本机 D3D12 管线库。索引只保存标识，着色器和渲染状态取自玩家选择的游戏本体。

预热时，同一工作进程会复用多个管线共用的着色器。游玩中首次遇到带采样掩码的变体时，引擎会记下它。下次创建相同基础管线时，引擎会提前编译该变体。

预热完成后可以直接启动游戏。只更新启动器界面并在原目录启动，磁盘上的着色器和管线缓存会继续使用。游戏遇到新的管线时按需创建，下次预热会检查新增记录。更新显卡驱动、改变会影响编译的设置、更新引擎的着色器编译器或移动游戏目录时，部分缓存需要重新生成。图形缓存与存档独立保存。

## 存档与恢复

**游戏负责保存进度，启动器负责备份已经写入磁盘的文件。** 在序章到达第一个自动保存点前，剧情槽可能显示为零。点「立即备份」无法强制游戏保存当前位置。

- **查看或备份**　在「快速启动 → 存档设置」查看剧情槽和实际路径。自动备份默认开启，首次启动前备份已有存档，之后每次退出时备份有变化的内容。每款游戏保留最近 20 份，可另选一个目录存放副本。
- **恢复进度**　先退出游戏，在备份列表选中时间，点「恢复 → 恢复这份备份」。客户端先校验所选副本，再备份当前文件。恢复会一并替换游戏内设置。
- **从旧版升级**　如果新目录尚不存在，且游戏库已登记同款游戏的旧版存档，客户端会核对后复制一次并保留原档。新安装不会自行读取其他引擎的进度。

| 数据 | 默认位置 |
| --- | --- |
| 当前 GTA VI 存档 | `%LOCALAPPDATA%\crimson\data\7952987A\saves` |
| 本地备份 | `%APPDATA%\CrimsonRun\saves\<游戏库 ID>` |
| 启动器设置与游戏库 | `%APPDATA%\CrimsonRun` |
| 自定义键位 | 游戏目录的 `controller-bindings.ini` |
| 着色器与管线缓存 | `%LOCALAPPDATA%\crimson\fusion\cache` |

`CRIMSON_DATA_DIR` 指定游戏数据根目录，相对路径以游戏目录为准。`CRIMSONRUN_DATA_DIR` 指定启动器数据目录，包含游戏库、设置和本地备份。

## 从源码构建

本节面向开发者。仓库保存源码、校验清单和打包脚本。单文件客户端及第三方运行库的二进制包不提交到 Git。

### 准备依赖

在 Windows x64 上安装 Visual Studio C++ 桌面生成工具、Rust MSVC 工具链、Bun 1.4 和 Python 3。启动器使用稳定版 Rust，引擎使用 [engine/rust-toolchain.toml](engine/rust-toolchain.toml) 固定的版本。首次构建先在仓库根目录获取依赖。

~~~powershell
bun install --frozen-lockfile
cargo fetch --locked --target x86_64-pc-windows-msvc
Push-Location engine
try { cargo fetch --locked --target x86_64-pc-windows-msvc } finally { Pop-Location }
~~~

准备与下列清单匹配的官方文件。打包脚本按文件大小和 SHA-256 校验。VC++ 库取自 Visual Studio 的 x64 Redist 目录。

| 构建输入 | 文件清单 |
| --- | --- |
| WebView2 Fixed Version 158.0.4370.45 x64 CAB | [下载地址与校验值](src-tauri/assets/webview2-x64.json) |
| Visual C++ x64 CRT 目录 | [3 个微软运行库文件](src-tauri/assets/vc-runtime.json) |
| NVIDIA Streamline 2.14.16 x64 目录 | [8 个 NVIDIA 文件，包含 DLSS 超分和插帧](src-tauri/assets/nvidia-streamline-2.14.16.json) |

### 打包与验证

把下面三个变量改为本机路径，在仓库根目录执行。

~~~powershell
$webview = 'D:\redist\Microsoft.WebView2.FixedVersionRuntime.158.0.4370.45.x64.cab'
$crt = 'D:\redist\x64\Microsoft.VC145.CRT'
$streamline = 'D:\redist\Streamline'

python -X utf8 tools/build_offline_runtime.py "$webview" "$crt"
python -X utf8 tools/build_nvidia_runtime.py "$streamline"
.\tools\build_fusion.ps1
~~~

输出为 `target\release\crimsonrun.exe`。脚本以离线模式构建引擎和客户端，检查前端、源码指纹与内置组件。缺少发行组件时会中止构建。

~~~powershell
python -X utf8 tools/build_crimson_portable.py --verify-release
cargo test --locked --offline --workspace -- --test-threads=1
Start-Process .\target\release\crimsonrun.exe -ArgumentList '--check-offline-runtime' -Wait -PassThru
~~~

最后一项会强制使用私有 WebView2，并在临时目录校验插帧组件。无需启动游戏。只调试界面可运行 `bun run dev:web`，页面使用演示数据。

## 源码与许可

- 启动器采用 [MIT](LICENSE)。融合引擎位于 [engine/](engine/)，采用 [GPL-3.0-or-later](engine/LICENSE)。
- 引擎整合 foxhound、Darner 和 Leonida 的图形与计时修复，流送和命令列表内存管理吸收了 OceanDrive 与 MiniVI 的改动。见[移植内容](engine/README.md)、[上游提交](engine/UPSTREAM.json)、[第三方说明](engine/THIRD_PARTY_NOTICES.md)和[作者名单](engine/CREDITS.md)。
- [隐私说明](PRIVACY.md) · [贡献指南](CONTRIBUTING.md) · [更新日志](CHANGELOG.md)
