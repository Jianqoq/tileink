# Lumenfold 庭院的混合光追颗粒

用户在路径追踪与混合光追对照中发现，后者的砂岩、地砖及池沿有明显颗粒。本次以 `fd6d19011` 合并后的源码为基线，沿用[真实客户端的庭院配置](hybrid-garden-performance.md#minecraft-客户端复测)。RTX 4090／621.47、Vulkan、原生 1080p、6 区块、固定曝光与晴天。同一世界、机位和 239,408 个三角形。每档启用后等待至少 200 帧，再各记录两组 120 帧，取第二组后截图。GPU 时间为 Tileink 提交的最后 120 帧；客户端帧率由游戏帧起点计算。

## 分路定位

| 档位 | 实际配置或用途 | 客户端 FPS，两组 | GPU 均值 ms |
| --- | --- | ---: | ---: |
| 原版 | Split RC、三路内置空间滤波、原生 TSR | 182.14 / 183.88 | 5.195 |
| 关闭反射 | 隔离光学。直接光可能接管原来交给反射的高光 | 251.31 / 250.21 | 3.772 |
| 关闭间接 | 隔离 Split RC，保留反射 | 190.45 / 191.22 | 4.986 |
| 只请求漫射 NRD，旧桥 | 实际回退 Spatial，作为失败的对照 | — | — |
| 只开 RELAX | 基于官方 ABI 5，其他保持 Spatial | 112.32 / 112.67 | 8.518 |
| 只开 REBLUR | 基于官方 ABI 5，其他保持 Spatial | 164.35 / 164.03 | 5.822 |
| 三路 NRD | 实际启用 SIGMA、RELAX 和 REBLUR | 102.58 / 103.08 | 9.301 |

关闭级联后，砂岩颗粒和池壁亮点依然出现。只开 RELAX 时，砂岩和地砖的颗粒明显减弱，池壁仍有金色亮点。只开 REBLUR 时，池壁亮点减弱，砂岩残留颗粒。当前直接光在每像素着色一个经过重采样的灯点，随机可见性与灯面位置造成方差。内置路径对去材质后的直接漫射只做当帧邻域滤波，后续 TSR 接到的是已经合成纹理、阴影、间接光和反射的颜色。池壁的稀有高值主要出现在宽镜面反射信号。更重的 SDK 全开配置用于隔离原因和上限对照。

在只读诊断构建中，把 TSR 的实际重投影接收与权重写成颜色。渲染器历史在第 60、120、240、360 帧连续，砂岩、中央地砖和池壁三个裁切区中，诊断中的拒绝或部分覆盖像素均少于 1%。由此排除庭院静止时整帧重置或大面积深度误拒绝。该诊断只报告一帧局部情况，不代表快动或遮挡变化。

原始图、阶段日志和诊断构建位于本机 `artifact/hybrid-restart/artifact/minecraft-current`。关闭功能的两次测量用于定位，不能当作正常画质的性能结果。

## NRD 漫射迁移

曾试着给内置漫射增加短时重投影，但第一帧因历史浮点纹理未初始化而被宿主拒绝。该候选没有产出有效帧时或质量数据，现已移出候选。

旧 `codex/hybrid-rebuild` 的 `edd925938` 已比较过局部面灯与直接漫射的 RELAX 和 REBLUR。本轮复用当时的桥接案和当前项目的 YCoCg 转换，针对当前管线增加漫射直接路径和带间接光路径的打包。归一化用 NRD 实际收到的接收面视深，包括薄玻璃后的接收面。漫射和镜面各有独立的 REBLUR 会话，SIGMA 服务主方向光。ABI 6 识别新信号，旧 ABI 的漫射输出保留本帧样本。

移除自研的漫射和阴影滤波、反射邻域填补、探针的可选光照平滑以及 NRD 合成前的局部散点平滑。TSR、级联合并及 GTAO 的遮蔽积分保留。没有 REBLUR 或关闭命中距离重建时，所有符合条件的反射像素都发射光线。旧 `Spatial` 枚举值解释为请求 NRD，无法初始化的信号按关闭降噪合成。

| 庭院 Vulkan 1080p | 平均 FPS，两组 | P95 帧间隔，两组 | GPU 均值 | 设备显存读数 |
| --- | ---: | ---: | ---: | ---: |
| 原版内置空间滤波 + TSR | 182.14 / 183.88 | 6.35 / 6.18 ms | 5.195 ms | 2201 MiB |
| SIGMA、漫射及镜面 REBLUR + TSR | 105.23 / 105.81 | 10.69 / 10.73 ms | 9.022 ms | 2508 MiB |

涂色砂岩、中央地砖和暗色池沿三处统一裁切的四邻域高频残差中位数从 6.67、3.67、6.00 降到 1.67、2.00、1.67。测量使用 RGB8 三通道均值，保留原有材质纹理，因此它是局部颗粒指标，不能作为无偏光照误差。原始截图与 `courtyard-nrd-only-comparison.png` 在同一产物目录。初次两路 REBLUR 验证发现一个缺失的合并信号深度绑定，修正三种间接路径的参数表后可正常出图。保留自研辅助滤波的中间构建只用于图像诊断，该轮与 Cycles 烘焙重叠，帧时不进入结果表。

1080p 检查复用固定的 Cycles 8192 SPP 降噪参考，只为新增的 `local_light_diffuse_and_glossy_motion` 烘焙一次参考。DX12 和 Vulkan 的 `vitrine_clear` RGB8 MAE 均约 2.38，DX12 基线为 2.84。`textured_mesh_light` 两端约 1.28，DX12 基线为 1.00，暗线仍存在，误差小幅增加。新增用例两端约 15.74，宽反射与 Cycles 相比偏暗且范围偏窄。用例保留此差异供独立排查。`nrd-only-quality.png` 展示实际双后端结果。

## Minecraft 间接光选择

Lumenfold 在 F7 的「间接光」中保留 Split RC，新增 ReSTIR GI、NVIDIA NRC 和 ORCA + SHaRC。每次只运行选中的路径。三路降噪和 TSR 的配置与上表相同。仍用固定机位、晴天、6 区块和 239,408 个三角形，报告隔离客户端的第二组 120 帧。ReSTIR GI 使用默认的两段候选和一次空间重采样，轮盘保持关闭；其它方式也使用各自默认预算。分辨率保持 1920 × 1080。机器和机位相同的复测用于验证新客户端确实运行该路径。原始图和日志位于本机 `artifact/lumenfold-three-gi`。

首次启动隔离客户端时，游戏默认选择了 OpenGL。该轮无 Tileink GPU 结果，未计入测试。复制同一测试的 Vulkan 配置后，游戏日志确认启用了 `VK_KHR_get_physical_device_properties2` 和 `VK_EXT_memory_budget`。随后收到的 NRC 帧报告仍为 `false`。该轮实测约 106 FPS，实际运行 Split RC。

用 NRC 0.16 自带的 Vulkan 要求查询核对了四个设备扩展、一个实例扩展和两种布局功能。诊断构建确认导入能力及场景边界均有效，失败发生在 Windows 加载桥接库时。同一绝对路径混用斜杠时加载失败，改为 Win32 路径分隔符后返回桥接 ABI 1。Tileink 在 Windows 加载入口用 `std::path::absolute` 规范化调用方已经提供的绝对路径，继续使用 DLL 所在目录解析依赖。 [Microsoft LoadLibraryExW](https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-loadlibraryexw) · [Rust std::path::absolute](https://doc.rust-lang.org/std/path/fn.absolute.html)

另用不存在的 NRC 桥接库和 RTXDI Include 目录各启动一次。两次均完成正常渲染，报告使用 Split RC，分别约 106.04 和 106.12 FPS。两条回退的计时只用于确认客户端有效。

桥接库加载后，NRC 实际启用，初测前 33 帧的 CPU 渲染提交在最初启动之后仍约 0.5 秒。诊断确认每帧都替换 NRC 会话，配置部分约 18–22 ms，`EndFrame` 约 0.005 ms，训练计数不断回到 1。其余差额未单独归因到 SDK 内部阶段。修复使用现有几何继承关系与当前网络的边界检查，让混合模式继续训练同一网络。切换世界代数、尺寸、越出训练体积或切到无关场景时才重新配置。全路径仍按原来的精确场景身份选择网络。最终生产构建验证 `Report::nrc=true`，前两组为 139.02 和 138.12 FPS，首次 CPU 渲染提交仍约 2.09 秒。

| 实际间接光 | FPS | 客户端 P95 | GPU 均值 | 设备显存读数 |
| --- | ---: | ---: | ---: | ---: |
| Split RC | 104.96 | 10.64 ms | 9.091 ms | 2492 MiB |
| ReSTIR GI | 135.50 | 8.49 ms | 6.979 ms | 2673 MiB |
| ORCA + SHaRC | 134.70 | 8.44 ms | 7.056 ms | 2613 MiB |
| NVIDIA NRC | 138.12 | 8.40 ms | 6.838 ms | 2795 MiB |

同一取景下，四档的池沿和地砖裁切四邻域残差的中位数均为 0.58 RGB8 级。该指标包括材质纹理，用于描述局部颗粒，不能判定间接光的准确度。按相同曝光，池沿和地砖裁切的 RGB8 均值按表格顺序为 128.33、126.57、127.44、127.33。游戏离线启动时随机分配第一人称皮肤，裁切避开手部和 HUD。本轮固定机位的图像不足以判断移动相机后的时域稳定性。

## 漫射 REBLUR 的增量开销

沿用 `fd6d19011` 上的 NRD-only 诊断构建，在隔离的 Minecraft Vulkan 庭院用同一构建串行测两档。保留 RTX 4090／621.47、原生 1080p TSR、239,408 三角形、6 区块、同一机位和曝光、三层默认 Split RC、SIGMA 和镜面 REBLUR。只切换漫射 REBLUR，显式检查实际状态为 Off 和 Nrd，自适应屏幕探针两档均关闭。表中帧率和 P95 取第二次连续 120 帧窗口，GPU 项取最后 120 帧均值。有阶段标记的帧时与前文无标记结果分开记录。

| 阶段 | 关闭漫射 REBLUR | 开启漫射 REBLUR |
| --- | ---: | ---: |
| 探针追踪 | 0.901 ms | 3.599 ms |
| 合并级联区间 | 0.093 ms | 0.089 ms |
| 漫射信号打包 | — | 0.263 ms |
| 漫射 REBLUR 滤波 | — | 0.401 ms |
| 环境遮蔽与工作队列 | 0.559 ms | 0.305 ms |
| GPU 整帧 | 6.153 ms | 9.188 ms |
| 客户端 FPS / P95 | 153.27 / 7.53 ms | 103.41 / 10.87 ms |
| 设备显存读数 | 2380 MiB | 2508 MiB |

整帧增加 3.035 ms，其中探针阶段增加 2.698 ms，信号打包与漫射 REBLUR 合计 0.664 ms，其他阶段净省约 0.33 ms。层数、探针间距、方向数和表容量与漫射开关独立。Tileink 的 `hy_support` 允许关闭漫射 NRD 的相容接收像素借用 2×2 邻域内同一粗细层格子的样本。启用后，降噪范围内的接收面禁止这种借用，为逐像素信号提供独立样本和相应的击中距离。特别是玻璃后接收面和局部灯光也有随开关生效的处理，分阶段记录不能区分探针阶段内各项耗时。没有额外读回光线数或命中后着色次数。原始日志为本机 `artifact/hybrid-restart/artifact/minecraft-current/diffuse-compare-{off,reblur}-hybrid.log`。

NVIDIA NRD 4.18.0 把发射密度和降噪的处理分辨率列作独立控制。它支持棋盘格发射并在全分辨率降噪，也支持低分辨率降噪结合全分辨率的引导重建。NVIDIA 的 Vulkan 示例为便于阅读同时追踪漫射与镜面完整输入，生产建议用分层概率在预算内选择一个光瓣。逐像素独立探针是 Tileink 对此输入路径的选择。Freeman、Sannikov 和 Pitt-Francis 的 Split RC v2 通过可见表面发射、稀疏世界空间探针和区间合并计算间接光，并展示单帧及时间累积两种模式。Jack Tollenaar 说明减少发射可提速，代价包括更慢的累积及拖影。Tileink 以前在 Bistro 移动中尝试过稀疏发射，实测省时但窗边亮斑回归，默认继续采用当前策略。 [NRD 4.18.0](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#iq-vs-performance-tracing-and-denoising-resolution) · [Martin-Karl Lefrançois、Mathias Heyer，NVIDIA Vulkan 示例](https://github.com/nvpro-samples/vk_denoise_nrd/blob/main/README.md#splitting-diffuse-and-specular-signals) · [Split RC v2](https://arxiv.org/abs/2607.20384v2) · [Tollenaar](https://www.jacktollenaar.top/articles/split-rc.html#lowering-ray-count) · [Bistro 对照](bistro-render-graph-timing.md#自适应屏幕采样与级联区间重建)

## 研究资料

- Benedikt Bitterli 等（2020）的 ReSTIR 论文及作者项目页用于核对最终样本与时空复用的区别。Tileink 使用既有储样估计。 [原论文](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/) · [作者项目页](https://www.benedikt-bitterli.me/restir/)
- Christoph Schied 等（2017）的 SVGF 用于核对去材质信号的重投影、逐像素历史与引导滤波。NVIDIA 的 NRD 与 NRD Sample 用于核对漫射、镜面和专用阴影的输入职责。RTXDI 的 ReSTIR PT 指南用于核对降噪与引导的职责边界。 [SVGF](https://research.nvidia.com/labs/rtr/publication/schied2017spatiotemporal/) · [NRD](https://github.com/NVIDIA-RTX/NRD) · [NRD Sample](https://github.com/NVIDIA-RTX/NRD-Sample) · [RTXDI 指南](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirPT.md)
- NVIDIA RTX 团队，NRD 4.18.0。核对 REBLUR 漫射的资源类型、YCoCg、距离归一化和预滤默认值。通过 Tileink 桥接调用本机 SDK，复用 Tileink 早期的信号路由，仓库只包含桥接与信号转换。 [集成说明](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md) · [资源描述](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDDescs.h) · [信号协议](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Shaders/NRD.hlsli) · [参数定义](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDSettings.h)
- Rouli Freeman、Alexander Sannikov、Joe Pitt-Francis（2026）和 Jack Tollenaar 的 Split RC 说明用于核对分段间接光及其空域合并。两组资料用于排查，测量结果不等同于对各自实现的评价。 [Split RC v2](https://arxiv.org/abs/2607.20384v2) · [Tollenaar](https://www.jacktollenaar.top/articles/split-rc.html)
- Yaobin Ouyang、Shiqiu Liu、Markus Kettunen、Matt Pharr、Jacopo Pantaleoni（2021）及 NVIDIA RTX Team 的 RTXDI 3.2 用于区分追踪新候选、时空选样和最终可见性。游戏复用 Tileink 已有的 RTXDI shader 适配。 [ReSTIR GI 论文](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) · [RTXDI GI 指南](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirGI.md)
- Jon Greenberg（2026）的 ORCA 报告和 NVIDIA RTX 团队的 SHaRC 集成指南用于区分当帧辐射缓存与跨帧空间缓存。菜单沿用 Tileink 已有的联合种子追踪和缓存实现。 [ORCA，SIGGRAPH 2026](https://advances.realtimerendering.com/s2026/index.html) · [SHaRC](https://github.com/NVIDIA-RTX/SHARC/blob/main/docs/Integration.md)
- Thomas Müller、Fabrice Rousselle、Jan Novák、Alexander Keller（2021）用于区分 NRC 的训练成本和查询收益。NVIDIA RTX Team 的 RTXGI 2.9 NRC 0.16 接入指南及 Khronos 的 Vulkan 初始化规范用于核对逻辑设备功能和 KHR 实例入口。Lumenfold 独立接入 RenderPearl 的能力协商，训练仍调用 NVIDIA SDK。 [NRC 论文](https://research.nvidia.com/labs/rtr/publication/muller2021nrc/) · [RTXGI](https://github.com/NVIDIA-RTX/RTXGI/blob/04372d7f91bb3a0444f9fd95d3f34381ea4e3b39/Docs/NrcGuide.md#step-22-vulkan-only---features-and-extensions) · [Khronos](https://docs.vulkan.org/spec/latest/chapters/initialization.html#initialization-functionpointers)
- NVIDIA RTX Team 的《Real-Time Path Tracing in Games》（2026 年 6 月）和 Evgeny Makarov 的《Practical Tips for Optimizing Ray Tracing》（2023）用于考虑整帧阶段预算、射线和材质读取。此轮比较保持采样档，未采用减少几何或光路预算的方法。 [NVIDIA 性能白皮书](https://github.com/NVIDIA-RTX/Whitepapers/blob/main/pt_performance_whitepaper/README.md) · [Makarov](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing/)
