# Tileink 混合光追架构与实施计划

**状态**　DX12 和 Vulkan 已有独立的 [混合渲染入口](../../src/native/scene3d/sampling/scene/hybrid/mod.rs)。全路径追踪与离线参考保留。此页先说明现有实现，末尾保留后续验收目标。小尺寸像素检查不能代替整场游戏验收。

**调用顺序**　每个相机各持有一个 `scene3d::hybrid::Renderer`。用 `Renderer::new(&context)` 创建，调用 `render(&scene, &target, view, settings, &lights)` 提交，保留返回的帧并按宿主的队列同步约定使用输出。通过 `linear()` 检查重建后、显示变换前的线性 HDR。切镜、维度变更、浮动原点重定位时调用 `reset()` 或递增 `Settings::generation`。

**确认实际路径**　`report()` 给出首交方式、硬件或软件求交、OMM 可用性和附着的三角形数量、内部尺寸、显示尺寸、三路实际降噪器、最终 AA、FSR 运行时返回的版本及历史有效性。版本查询失败时返回 `None`。用 [独立视图](../../src/native/scene3d/sampling/scene/hybrid/settings.rs) 分开看法线、运动、直接光、复用、间接光、接触阴影、反射、反射来源和透射。反射来源用绿、红、蓝标记屏幕命中、场景命中和天空。

## 一帧怎样走

```mermaid
flowchart TD
    S[场景增量与稳定 ID] --> V[光栅首交与 G-buffer]
    S --> B[硬件 AS 或 GPU 软件 BVH]
    S --> L[灯表与 NEE-AT 分布]
    V --> H[首交深度与运动矢量]
    V --> A[独立主光源]
    V --> D[其余直接光]
    L --> D
    D --> R[ReSTIR DI 选样与重新验证]
    V --> G[Split Radiance Cascades]
    H --> O[GTAO 与接触阴影]
    B --> Q[统一求交接口]
    Q --> A
    Q --> R
    Q --> G
    A --> N[SIGMA 单光源软阴影]
    R --> I[直接漫反射空间重建或 RELAX]
    N --> C[基础 HDR 光照与首交发光]
    I --> C
    G --> C
    O --> C
    H --> F[随机 SSR 与置信度]
    C --> F
    F --> T[未命中沿原方向查询场景]
    Q --> T
    T --> P[REBLUR Specular]
    P --> X[合成反射、透射与大气]
    C --> X
    X --> U[单次最终重建或关闭]
    U --> Y[显示变换与宿主 HUD]
```

图中箭头表示**数据依赖**。在同一设备上，光栅首交、光源分布更新、求交结构维护可以按资源依赖调度。先用一条队列验证，各阶段加时间戳。只有 GPU Trace 证实有空闲资源且跨队列同步后仍有净收益时再重叠执行。SSR 读取本帧的基础 HDR，禁止读本帧正在写入的反射结果。

## 1. 求交与首交

| 能力 | 自动选择规则 | 保证 |
| --- | --- | --- |
| DX12 | 优先 DXR 1.1 内联查询 | 不要求 RayGen 管线或 SER |
| Vulkan | 优先已启用的加速结构与 ray query | 宿主必须声明逻辑设备实际启用的特性 |
| GPU 软件求交 | 无可用硬件路径时用计算着色器遍历自建 BVH | 不依赖硬件 RT 扩展或 CPU 逐光线回读 |
| 不兼容输入 | 返回错误供宿主显示或保留原画面 | 不丢弃只有 GPU 姿态的物体冒充完整场景 |

Compute 也能发起硬件求交。按着色器入口名区分软硬件会误判。[Vulkan Ray Query](https://docs.vulkan.org/refpages/latest/refpages/source/VK_KHR_ray_query.html) · [DXR 支持级别](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_raytracing_tier)

- 当前首交有两条路径。硬件场景的三角形数达到内部像素数时，直接查询加速结构，避免光栅化大量被挡住的三角形。其余场景在格式和相机允许时优先光栅化。两者写入同一首交记录。
- 当实例槽数不超过 16384、材质行数为 1 至 1024 时，G-buffer 可无损合并这两个标识，并复用首交记录中的几何法线。可从常量表还原材质时用三平面，按命中求值时用五平面。标识超限回到六平面。布局变化会使不兼容的历史失效。
- 探针和反射透射队列在设备支持且派发尺寸可用时用 RayGen，仍以内联查询求交。其余入口保留 Compute。能力不足时使用 Compute 加硬件查询，缺少硬件查询时使用软件 BVH。混合管线不要求 SER。按任务压缩的软件队列与硬件重排可以分别评估，详见 [Bistro 的负载与对照](experiments/bistro-hybrid-lanes.md)。

- 上层只调用三种语义。最近命中返回距离、实例和图元 ID、重心坐标、正反面。可见性只返回遮挡，允许提前退出。透射查询在限定距离内有序累积覆盖率和介质消光。SIGMA 需要最近遮挡距离。三者共享射线起止区间、几何偏移、遮罩、透明裁切和自交规则。
- 硬件路径复用场景已有加速结构与透明微图。硬件查询可用但没有 OMM 时，着色器继续检查候选的 alpha。软件路径在 CPU 上构建 Morton 分层结构，在 GPU 上无栈遍历，支持刚体变换与共享原型。没有硬件查询时，普通网格自动保留软件所需数据。在硬件设备上强制软件对照时，用 `Mesh::with_software_queries` 创建网格。只有 GPU 上变形顶点的网格暂需调用方提供求值后的三角形。
- 让光栅首交输出线性深度、几何与着色法线、粗糙度、基色、金属度或 F0、发光、覆盖率、稳定对象与材质版本、去抖动运动矢量、历史有效性。区分光栅深度、线性视深与世界距离。统一反向 Z、纹理原点、前后帧矩阵、抖动符号与运动方向，由各 SDK 适配器转换。对无效历史显式标记，不能当成静止。
- 反射、投影和间接光仍可能访问视锥外几何。仅视锥剔除首交，二次可见集合按光线预算与实例用途管理。切世界和浮动原点时，同步重定位或清空世界空间数据。

## 2. NEE-AT 和 ReSTIR DI 怎么一起选灯

**复用 NEE-AT 作为候选分布。** 当前 Tileink 已有 [LightSelection::NeeAt](../../src/native/scene3d/sampling/scene/light_selection.rs) 及独立的 ReGIR 选项。[LightDraw 的返回约定](../../src/native/scene3d/sampling/scene/light_draw.rs) 区分独立提议的逆概率与已重采样权重。首版只复用独立候选生成、稳定灯表和概率查询。ReSTIR DI 接管入库、时间与空间重采样。这个组合是 Tileink 的接入设计。ReSTIR 本身允许采用不同提议分布。[原论文](https://research.nvidia.com/publication/2020-07_spatiotemporal-reservoir-resampling-real-time-ray-tracing-dynamic-direct) · [RTXDI 集成说明](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/Integration.md)

1. 将主方向光等可稳定追踪的灯划入独立软阴影分支，首版最多一盏。其余点光、面光、发光网格和环境按统一灯表处理。灯从某个分支移出后，另一个分支才能接管，同步更新概率与历史。若按灯类拆分，必须保留类选择概率或对分层采样单独归一化。
2. 在接收点 x 提议灯和灯上位置 y。对同一灯，取真实混合概率 `p(light|x) = a·p_global + (1−a)·p_local`，每个有效灯保持非零支持，局部分布无效时完整回到全局。面积光按同一测度乘条件密度，面积转立体角只做一次。点光和方向光走离散质量。对自发光贴图，采样和评价使用同一纹素覆盖与发光值。
3. 初始权重为 `p̂_x(y) / q_x(y)`。目标函数可取未遮挡的 BSDF、入射辐射与余弦乘积的亮度。保留灯 ID、版本、灯上坐标、代表样本数 M、累计权重与可复算目标值。零贡献候选也计入候选预算，拒绝非法 PDF。禁止将 ReGIR 已重采样的 W 直接解释成独立候选的逆 PDF。
4. 第一阶段只做当前帧 RIS，非零样本的归一化权重为 `Σw / (M·p̂_x(y_selected))`。验证后再打开时域与空域复用。复用时在新接收点重算目标，按有效来源重新归一化并作偏差校正，处理灯的删除、移动和面积变化。历史池与当前输出分开。镜头切换、遮挡变化、材质突变、变形和超龄样本分别拒绝。没有通过验证的样本回到本帧候选。
5. 在当前接收点为最终样本重查可见性，只计一次直接光。将采样得到的直接漫反射交给几何引导的空间滤波或 RELAX。直接镜面光和主光分别合成，避免滤波后重复叠加。

**容易犯的错误**　同时叠加完整 NEE-AT 直接光和 ReSTIR DI 结果会重复计光。用某一盏灯的遮挡比例乘所有灯的和，会让不同颜色和方向的灯共享错误阴影。NRD 不负责生成候选或选择光源。

**当前的全局候选复用**　有非恒定全景光、长宽均不超过 16384、至少三个活跃灯、内部画面至少 65536 像素且用硬件查询时，每帧建立新的 256 × 256 候选表。首交使用全局抽样，二次命中按法线八分区从 32 个候选中选择。二次选择保留四分之一均匀概率，按实际混合概率校正。表中只共享光源样本、方向、辐射度与抽样概率。各接收点仍分别求值材质、位置相关的光照和遮挡。其余场景直接抽样。该表不保存上一帧的光照。

## 3. 间接光、镜面与接触阴影

| 信号 | 第一版做法 | 防止重复计算与伪影 |
| --- | --- | --- |
| 漫反射间接光 | Split Radiance Cascades。可见表面发射射线，按命中距离分解区间，在世界空间稀疏哈希表存探针。先做当前帧，再验证有条件的跨帧更新 | 首交直接光、天空直达和灯面直达已有归属。只记经过二次表面散射的能量，逐区间合成入射辐射与剩余透射率 |
| 清晰倒影 | 低粗糙度保留逐像素方向。高置信的反射命中可用 SSR，屏幕边缘、遮挡、离屏和背面用世界空间射线补齐 | 同一方向只产生一份贡献。反射光源的颜色与镜面上的发光涂层分开，后者跟随首交表面 |
| 粗糙倒影 | 采样 GGX 可见法线，按粗糙度连续调节密度。在 2×2 区域保留代表样本，材质、深度或法线断层处补采 | 未采样位置单独标记，避免滤成黑边。透射独立跟踪并保留界面 Fresnel 与体吸收 |
| GTAO | 用首交深度与法线估计局部地平线遮蔽 | 只调制间接漫反射，保留直接光和发光的能量 |
| Contact Shadows | 沿独立方向光做短距屏幕查询 | 与世界遮挡取更小的可见性，避免重复乘暗。离屏时停止 |

**当前间接光实现**　每帧从可见漫反射表面发出间接光探针。需要额外一次漫反射反弹的任务以 1/8 概率选出，追加贡献乘以 8。长任务从队首写，短任务从队尾写，减少同一组线程等待长路径的时间。启用漫反射重建时，同一实例、材质、接收面和相近法线的相邻像素可共用代表样本。符合条件的粗糙不透明表面可用同一方向同时估计间接漫反射和镜面光，镜面按余弦抽样的实际密度加权。把辐射度和样本支持度按距离、方向与接收面写入稀疏表。合并相邻层、回填最细层时，使用探针中心周围八个位置的三线性权重。先检查量化法线和所在平面，再一起插值辐射度和支持度。短签名只用于排除不匹配的项，命中必须核对完整键。有效的黑色样本参与归一化，缺失的探针不参与。无可用数据时回到当前帧的本地样本。薄墙、视野外遮挡及量化后的曲面仍需单独检查。这是对 [Split Radiance Cascades](https://arxiv.org/abs/2607.20384) 的独立实现，未覆盖 [Chandra](https://github.com/entropylost/chandra) 的全部路径。

**光学任务**　硬件查询、含玻璃且允许透射、无逐点颜色或自定义逐点程序时，先处理一次反射就能完成的像素。穿过其他界面的任务复用已消费的探针队列空间，按原像素和随机种子在续段重新求交。额外的求交和阴影查询要单独计数。其余场景使用统一入口。

在全景候选表启用时，世界空间求交先确定最近命中，再按投影距离、实例和图元验证能否复用屏幕颜色。其余模式先在屏幕行进，失败时再查世界。反射步数为零时均关闭屏幕复用。开启镜面 NRD 并使用稀疏采样时，合成视图可按概率选择粗糙玻璃的反射或透射，并将加权结果交给同一次滤波。镜面玻璃、全密度及分层诊断视图保留独立信号。

**接触区的波纹**　用 `ViewMode::AmbientOcclusion` 隔离 GTAO。每个像素最多沿 3 个切面、每面两个方向、每侧 8 个位置查询已存的表面数据。在漫反射 NRD 有效范围内，合成视图使用足够宽的空间滤波核时，每侧查 4 个交错的位置。线性与二次间距各占一半，默认在 5×5 邻域交错分配角度和径向偏移。仅在法线和接收平面相符时重建标量遮蔽，不使用前一帧的 AO。直接光、发光和倒影不经过这个滤波器。将 `filters.ao.radius` 设为 0 可以单看未滤波的遮蔽。关闭遮蔽用 `occlusion.radius = 0.`。详见[分块、斜边与波纹复现记录](experiments/hybrid-indirect-surface.md)。

**倒影的关键风险**　SSR 命中位置随视角变化，尤其在离屏、新露出和视差很大的物体上。保留命中来源、世界距离与可靠度。缺失样本沿用原采样方向，粗糙度分档连续过渡。用真实命中距离辅助时域重建，必要时另外导出命中点运动供诊断。参考 [AMD 混合随机反射](https://gpuopen.com/fidelityfx-hybrid-reflections/)、[GTAO 原文](https://research.activision.com/publications/archives/practical-real-time-strategies-for-accurate-indirect-occlusion) 和 [接触阴影说明](https://dev.epicgames.com/documentation/en-us/unreal-engine/contact-shadows-in-unreal-engine)。

## 4. 分离降噪与最终重建

**可选 NRD 4.18.0**　[桥接代码](../../build/nrd/bridge.cpp) 分别创建并运行 SIGMA_SHADOW、RELAX_DIFFUSE 和 REBLUR_SPECULAR。每个视图的每路历史独立，按顺序消费输出后复用暂存纹理。设置 `Settings.shadows`、`diffuse`、`specular` 可分别选择 `Denoiser::Off`、`Spatial`（默认）或 `Nrd`。主光没有半影时跳过阴影降噪。没有需要采样的直接漫反射时跳过该路。[NRD 信号指南](https://github.com/NVIDIA-RTX/NRD) · [4.18.0 参数定义](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDSettings.h)

| 通道 | 输入契约 | 使用位置 |
| --- | --- | --- |
| 共享几何 | `IN_VIEWZ` 线性视深、`IN_NORMAL_ROUGHNESS` 按所选编码打包、`IN_MV` 与约定比例和方向一致。前后帧投影、抖动、帧间隔和重置状态一致 | 以同一份不含宿主 HUD 的首交表面为准，确保法线空间与粗糙度约定正确 |
| SIGMA | 只对主方向光编码二值遮挡与最近不透明遮挡距离。仅部分透光的样本在二值遮挡中视为开放 | 解包后乘回透光系数，避免把半透明表面作为黑色遮挡扩散到邻居 |
| REBLUR Specular | 从镜面信号中移除材质调制，传入线性 HDR 镜面辐射与按视深、粗糙度及 SDK 参数归一化的反射命中距离，写 `IN_SPEC_RADIANCE_HITDIST` | 解包并还原一次镜面调制。保留首段反射命中的距离，区分未采样与天空。不能用影子射线长度、主深度、总路径长度替代 |
| RELAX Diffuse | 用 `IN_DIFF_RADIANCE_HITDIST` 输入去除反照率的 ReSTIR DI 直接漫反射和所选光源的距离 | 在追踪反射前取回结果，乘回一次漫反射系数。主光、镜面光、自发光、透射与级联间接光独立合成 |
| SRC、透明与大气 | 探针有效性、透射厚度、发光和快速变化覆盖率分别处理 | 使用各自的有效性和反应掩码。透明粒子、体积雾和文字不混入镜面过滤缓冲 |

**独立参数**　`Settings.filters` 包含 82 项用户参数。调用 [`FilterSettings::validate()`](../../src/native/scene3d/sampling/scene/hybrid/filters.rs) 检查范围、历史帧顺序和半径上下限。渲染前会检查全部组，包括暂未启用的组。参数改变后历史重新开始。

| 分组 | 数量 | 适用范围 |
| --- | ---: | --- |
| [`nrd.common`](../../src/native/runtime/nrd_settings.rs) | 9 | 所有启用 NRD 的信号。设 `split_screen = 0.5` 可比较左侧原始输入和右侧降噪输出 |
| `nrd.sigma` | 2 | 主光软阴影 |
| `nrd.relax` | 21 | 稠密的直接漫反射 |
| `nrd.reblur` | 29 | 镜面反射。距离归一化同时作用于输入打包和 SDK。仅稀疏采样时需要补齐未命中采样位置 |
| `shadow`、`direct`、`ao`、`reflection` | 5、4、4、8 | 内置空间滤波。相应通道回退时仍使用这些值，环境遮蔽只用空间滤波 |

材质类别相关选项只在命中对应表面时生效。相机矩阵、运动矢量、历史重置和资源布局由渲染器管理。未提供输入的置信度、遮挡变化混合图和棋盘采样等 SDK 选项没有用户开关。见[庭院直接光与三路降噪验证](experiments/hybrid-direct-light.md)。

**显存预算**　任一路 NRD 启用时，Tileink 共享的引导与输入输出暂存纹理合计每个着色像素 36 字节。各信号的 NRD 持久池和临时池另计。此数值不含探针、光源池、BVH、最终抗锯齿或宿主资源。[NRD 显存表](https://github.com/NVIDIA-RTX/NRD#memory-usage)

**最终重建每帧最多一次**，在场景线性色合成后、显示变换与 HUD 前运行。`AntiAliasing::SuperResolution` 复用 [SuperResolution](../../src/native/scene3d/resolution.rs) 枚举。切换重建方案、尺寸或显式重置时不复用旧历史。

| 选择 | 实施方式 |
| --- | --- |
| DLSS | `Dlaa` 使用原生分辨率。`Quality`、`Balanced`、`Performance` 采用运行库推荐的输入尺寸。不会再运行 RR |
| FSR | `FsrNative`、`FsrQuality`、`FsrBalanced`、`FsrPerformance` 使用 1、2/3、10/17、1/2 的宽高比例。固定集成的 [FidelityFX SDK 1.1.4](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/releases/tag/v1.1.4) 对应 [FSR 3.1.4](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/blob/c6efa6bf7f2027b3ec94f28578bb5965eabb9e55/sdk/include/FidelityFX/host/ffx_fsr3upscaler.h)。在成功创建的上下文上查询提供方版本 |
| Tileink TSR | `AntiAliasing::Tsr` 的 `tsr_scale` 为 0.5–1。独立实现运动重投影、新露出检测和邻域约束。原生比例时用于抗锯齿 |
| 调试或运行库不可用 | `AntiAliasing::Off` 或独立诊断视图跳过重建。找不到所请求的运行库时在原生分辨率使用 TSR。若选定缩放尺寸后创建上下文失败，TSR 从该尺寸重建 |

### 本地可选运行库

- 由应用显式提供受信任的绝对路径。FSR 可通过 [安装脚本](../../scripts/ps1/install_fsr.ps1) 构建，将 `TILEINK_FSR_DIR` 指向 DLL 所在目录。Windows Vulkan 使用 `tileink_fsr_vk.dll`，DX12 使用 `amd_fidelityfx_dx12.dll`。
- 用 `TILEINK_DLSS_SR` 指向 [DLSS 桥](../../build/dlss/sr.cpp)。混合管线只请求一次 DLAA 或超分。帧生成不在此设置内。
- 需要 NRD 时，在本机准备许可允许使用的 v4.18.0 源码及其依赖，按 [CMake 配置](../../build/nrd/CMakeLists.txt) 编译。示例为 `cmake -S build/nrd -B target/nrd-bridge -DNRD_SDK=<本机路径>`，再运行 `cmake --build target/nrd-bridge --config Release --target tileink_nrd`，用 `TILEINK_NRD` 指向 ABI 5 的 `tileink_nrd.dll` 绝对路径。旧版 ABI 3 可用默认阴影与反射，ABI 4 增加默认漫反射。缺少兼容库或旧库不支持所选非默认参数时，受影响的通道回退到内置空间滤波，已关闭的通道保持关闭。可从 `report()` 核对实际选择。SDK、库和生成的着色器均不随仓库分发。
- 借用 Vulkan 设备时通过 `NativeContext::from_vulkan_with_rendering` 单独声明实际启用的光追和图形功能。计算设备可在不启用光追扩展时使用软件求交。光栅图元 ID 需要 graphics 队列与 geometryShader。降噪需要扩展格式与相应存储写入，FSR 还需要启用 16 位运算、两项 KHR 内存扩展及其入口。旧导入方式不会自动推断这些能力。

## 5. 落地顺序和验收

下表保留各阶段的验收目标。当前的[离屏测试](../../tests/sampling_query/hybrid.rs)覆盖核心光照、透射、OMM、反射来源、双后端重建与状态切换。完整场景运动、持续运行、预算与大规模几何验收另行记录。

| 次序 | 交付 | 最小验收 |
| --- | --- | --- |
| P0.1 | 在 `scene3d` 下增加独立的 `hybrid` 入口与资源生命周期。重用 [场景](../../src/native/scene3d/scene.rs)、[运动匹配](../../src/native/scene3d/aa/motion.rs) 和材质解码 | 首交深度、运动、法线、材质、掩码各有诊断图。静止、平移、蒙皮、浮动原点与传送测试。全路径模式不创建混合资源 |
| P0.2 | 将 [现有硬件查询](../../src/native/scene3d/sampling/scene.rs) 包成统一求交接口，做小网格 GPU 软件 BVH，随后接入增量 BLAS/TLAS | 同一组固定与随机光线对照 CPU 穷举，逐条核对命中、距离、材质与可见性。覆盖负缩放、裁切叶片、重叠实例、平行方向、空场景和无 RT 扩展设备。共享边允许等距命中，不能让光线漏过 |
| P0.3 | 先单主光硬阴影，再接 NEE-AT 候选、当前帧 RIS、时间复用、空间复用和 SIGMA | 双异色灯、快速开关灯、遮挡移动、纹理发光与单色天空。每一阶段对照已知光照积分和高采样结果，检查均值与闪烁，特别检查主光不重复 |
| P1.1 | 建立 SRC 稀疏探针、区间划分、合成与失效，增加 GTAO 和接触阴影的独立开关 | 薄墙、拐角、开门、空洞和离屏发光。关闭补偿时仍有正确基础遮挡。检查探针占用、冲突、无效样本与漏光 |
| P1.2 | 随机 SSR、补射压缩、屏外反射命中着色、REBLUR Specular、透明层与介质 | 对比全世界射线基准。检查镜面出屏、粗糙窗帘、反射里自发光图案、信标、玻璃和水面。单独输出屏幕命中率、补射数、命中距离和滤波前后图 |
| P1.3 | 接入最终重建、可选 SDK 回退、Demo 与 Lumenfold 设置和诊断 | 在有无可选依赖时启动，强制软硬切换，验证首帧、历史重置、分辨率变化和 HUD。宿主已有 Vulkan 设备时不重复创建设备，不代替用户修改驱动 |

**宿主边界**　Lumenfold 通过渲染模式选择 Path 或 Hybrid。Path 仍要求硬件查询。Hybrid 将静态网格和刚体实例交给同一个渲染接口，宿主单独声明设备特性与材质、相机和特效流。

**建议暴露的设置**　按渲染模式、求交、直接光、间接光、反射、局部阴影、降噪和最终重建分组。高级设置包含候选数、复用轮数与历史上限、探针预算、镜面补射预算、局部阴影半径、三路降噪算法及各自的参数。显示实际生效的降噪算法和回退状态。单独保留无历史、仅当前帧和世界射线对照视图，方便区分求交错误与滤波拖影。

**回归与性能记录**　光照正确性先用线性 HDR 与同材质的高采样参考对比，分离材质、曝光和采样差异。静态看平均能量、绝对误差和边缘，运动看按运动重投影后的残差、遮挡新露出、停止后恢复时间。对比同一输入和相机，分别记录 DX12、Vulkan 的实际后端、3D GPU、呈现、平均 FPS、P95、Pmax、峰值显存、冷启动与稳定阶段，另报阴影、反射补射和 GI 射线数。没有实测前不承诺帧数。性能实验按[实验记录要求](experiments/README.md)单独开展。

**复查方法**　分别用 `cargo test --release --no-default-features --features vulkan --test sampling_query hybrid_tests:: -- --test-threads=1` 和对应的 `dx12` 命令。可将 `TILEINK_HYBRID_CAPTURE` 指向本机输出目录保留测试截图。设置 `TILEINK_REQUIRE_NATIVE_AA=1`、`TILEINK_REQUIRE_NRD=1` 可要求实走外部运行库，`TILEINK_REQUIRE_RELAX=1` 要求运行 RELAX，`TILEINK_REQUIRE_NRD_CONTROLS=1` 要求应用非默认降噪参数。`TILEINK_REQUIRE_FSR_VERSION=3.1.4` 可限定版本。测试缺少运行库的回退时，将前三个运行库要求设为 `0`，移除参数与版本要求，并隔离本机 DLL 搜索目录。
