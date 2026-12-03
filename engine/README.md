# Crimson D3D12 运行引擎

代码按 GPL-3.0-or-later 提供。保留原作者版权及上游模块名。见 [LICENSE](LICENSE)、[第三方说明](THIRD_PARTY_NOTICES.md) 和 [Darner 作者名单](CREDITS.md)。引擎基底版本于北京时间 2026-12-03 10:04 核对，后续移植的来源和提交记录在 [UPSTREAM.json](UPSTREAM.json) 的 `patches` 中。

| 项目 | 核对的版本 | 合入内容 |
| --- | --- | --- |
| VI-BR-PORT | [1659af6a](https://git.gtahub.st/github/edsuuu--VI-BR-PORT/src/commit/1659af6a043d1cc02ca22a45cf66f27e8af6cfc4) | 单流三角形几何着色器的 DXIL 转换与 D3D12 管线绑定，以及分支内读取标量掩码时保留非活动线程位的修复 |
| VIctory-NVIDIA | [b97efa76](https://git.gtahub.st/github/trustno1-coder--VIctory-NVIDIA/src/commit/b97efa7676fd67da32f7a4e55cf846034b6c117c) | 运行时基底，D3D12 渲染、资源提交、DXGI 预算和缓存 |
| foxhound | [4114bdcc](https://git.gtahub.st/github/readmet3xt-lab--foxhound/src/commit/4114bdccdae9b98bcd95d991dd0c193a959fd694) | 从 94c3c5f 起移植 NVIDIA 浮点运算及有符号零处理、缓存区分和硬件对照测试。加入 0.8.3 按内存与提交上限切换预取预算的规则，保留小内存主机的固定安全线。0.8.3.1 更新小屏适配，CrimsonRun 按显示器可用区域及 DPI 缩小窗口并允许滚动 |
| Leonida | [40ac0418](https://git.gtahub.st/github/ubiquitarianism--leonida/src/commit/40ac04183322840c953fc120eb9bcba9b6cfb7f5) | 从 f37c4a8 起移植逐帧和逐管线等待时间核算、并发等待回归测试与场景比例。接入反射历史与透明表面的亮度限制、移位加法进位、转换饱和、着色器循环计数器的确定性顺序，以及长帧的游戏计时修正 |
| Darner | [321e1ad3](https://github.com/tyr0nsur/Darner/tree/321e1ad39f8e98d4f2d23a5dac9e795c4966ea2b) | 图形资源预留、共享显存与可提交内存紧张时暂缓纹理分配、描述符管理、NIS 锐化代码、面板和 HLE 改进 |

Darner 的后续提交将纹理等待限制为命令列表关闭前已开始的任务，并按列表记录是否依赖堆刷新。MiniVI 的绘制状态复用接入现有 D3D12 记录器，小内存机器的纹理上传块按物理内存选择 16 或 32 MiB。开启插帧时，运行时会按 DXGI 实际占用释放相应显存预留。Series S 的 FidelityFX 替代上下文支持 720p 和旧式 1080p 两种输入分配。离线预热从 ReVIctory 移植了按共用着色器分组和进程内复用，兼容原有的管线清单和完成记录。

本次融合修复了跨页描述符、小 mip 层复制、极小浮点数除法、重复语义名和两端未映射纹理的驻留判断。纹理上传在复制栅栏完成后发布，资源分配同时受显存、物理内存和系统提交余量约束。小显存自动保护先计算本地纹理系统已经留出的空间，仅在预算允许且现有余量不足时补到 512 MiB。

OceanDrive 的 DirectStorage 调度按读取、解压及分散写入所需的临时内存限制并发，沿用本地支持 BC2 的解码器。MiniVI 的精简命令列表在提交交接后归还底层对象，空闲池有上限。两项优化随融合引擎提供。

三档推荐在 crates/crimson-profiles 中，由启动器和执行器共同使用。启动入口 apps/victory/src/crimson.rs 把选项映射到每次运行的子进程。不会自动下载 SDK 或搬迁旧存档。游戏数据默认存入 %LOCALAPPDATA%\crimson\data。新安装不扫描其他引擎的进度。升级时，启动器仅在目标目录缺失且游戏库已明确登记旧版存档路径时复制存档。可使用 CRIMSON_DATA_DIR 指向其他数据根目录。

从上层仓库运行 tools/build_fusion.ps1 即可打包。内部执行器包名仍为 victory，启动器把它校验并释放为 Crimson.exe。执行器不带参数时自动选档，--recommend 打印实际参数，--prewarm 扫描着色器包并预热用过的管线，--prewarm-all 预热所有已记录的可构建管线。CRIMSON_GAME_DIR、CRIMSON_HOME、CRIMSON_CACHE_DIR 和 CRIMSON_DATA_DIR 可用于隔离试玩。正常启动使用游戏原文件读入的内存副本，缓存与旧引擎分开。

预热和游玩统一启用着色器库的精确 Wave64 转换。反射与间接光照探针共用库内的 20 项名单。普通精确路径失败后才尝试有序 LDS 折叠。离线校验按与运行时相同的程序哈希应用规则。GPU 延迟回读使用独立可写视图，写完一整块后再开放游戏的映射。内存释放时清理已回收页的写入记录。GPU 模块的单进程测试应使用 --test-threads=1。

打包脚本固定从本工作区的 diag 构建取执行文件。发行版构建校验源码指纹、引擎 SHA-256 和键位文件。清单中的历史散列仅用于识别可原位升级的文件。

1.0.2.1 由运行时按选定的 30、40 或 60 FPS 控制帧间隔，选择「不限」时帧事件立即完成。游戏和相机使用实际经过的时间推进，默认将单帧模拟步长限制在 100 毫秒。设 `CRIMSON_SIM_MAX_STEP_MS=0` 可使用游戏原有的约 66.7 毫秒上限。选择 60 FPS 或不限时，脚本计数器沿用 Leonida 的 59 FPS 返回值，避免游戏按设定帧率把脚本的每帧计数减半。实际渲染速度仍取决于场景和硬件。

载入时先校验游戏原文件的 BLAKE3，再核对所选方案涉及的指令和常量。全部匹配后才一次性修改内存，任一处校验失败就沿用游戏原有计时。

客户端统一管理选档、画面、状态栏、键位与预热。游戏只接受键鼠，通过虚拟输入兼容原有逻辑。F3 临时切换右上角状态栏。部分上游试验仍为关闭状态。没有合入另一套游戏启动器、自动下载、Lua 修改器或存档搬迁工具。
