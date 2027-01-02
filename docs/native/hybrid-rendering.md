# Tileink 混合光追架构与实施计划

这份文件记录 Restart 目前的实现。[混合光追重建计划](hybrid-restart-plan.md)另列新设计、性能预算、用户设置和 Falcor 验证基线。

[研究来源与致谢](research-credits.md)按作者标出镜面、分层、降噪和采样依据。编号 M、D、S、L 和 H 分别指向这些资料和既有混合管线，具体采用范围见各条说明。

**状态**　DX12 和 Vulkan 已有独立的 [混合渲染入口](../../src/native/scene3d/sampling/scene/hybrid/mod.rs)。全路径追踪与离线参考保留。此页先说明现有实现，末尾保留后续验收目标。小尺寸像素检查不能代替整场游戏验收。

**调用顺序**　每个相机各持有一个 `scene3d::hybrid::Renderer`。用 `Renderer::new(&context)` 创建，调用 `render(&scene, &target, view, settings, &lights)` 提交，保留返回的帧并按宿主的队列同步约定使用输出。通过 `linear()` 检查重建后、显示变换前的线性 HDR。切镜、维度变更、浮动原点重定位时调用 `reset()` 或递增 `Settings::generation`。

**确认实际路径**　`report()` 给出首交方式、硬件或软件求交、OMM 可用性和附着的三角形数量、内部尺寸、显示尺寸、三路实际降噪器、最终 AA、FSR 运行时返回的版本及历史有效性。版本查询失败时返回 `None`。用 [独立视图](../../src/native/scene3d/sampling/scene/hybrid/settings.rs) 分开看法线、运动、直接光、复用、间接光、接触阴影、反射、反射来源和透射。反射来源用绿、红、蓝标记屏幕命中、场景命中和天空。

## 通用 3D RenderGraph

[通用编译器](../../src/native/scene3d/render_graph.rs)接收任意可识别的资源和 pass。调用方声明导入、读取、写入、显式执行依赖和导出。从导出反向确定参与阶段，再生成拓扑顺序，记录每个逻辑资源的首用与末用。该设计参考 NVIDIA GameWorks 的 Falcor 9.0，Tileink 独立实现 Rust 编译器。 [Falcor 9.0 RenderGraphCompiler](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/RenderGraph/RenderGraphCompiler.cpp)

[混合光追接线](../../src/native/scene3d/passes/hybrid/graph.rs)按实际可用的效果组合缓存执行计划。保留单批 GPU 提交，由原生录制器维护资源转换和同步。阴影、漫射和镜面降噪继续按依赖消费共享暂存。禁用间接光和光学时，次级工作队列、反馈纹理和队列清零派发从帧中移除。不参与的最终重建释放其历史。图记录的是逻辑生存期，视口保管跨帧历史与物理资源。

[路径追踪接线](../../src/native/scene3d/passes/path/graph.rs)使用同一个编译器。可见性和路径积分生成 HDR 与引导，启用的重建与每个 HDR 插件按注册顺序消费这些资源。最后根据视图生成成片、原始光照预览或诊断图。深度和运动等数据视图由诊断阶段直接写目标。检查原始光照时，启用的时域插件仍接受当前帧，并为 `ray_output()` 保留过滤结果。 [Falcor 9.0 路径追踪](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/docs/usage/path-tracer.md)

[3D Pass 库](../../src/native/scene3d/passes/mod.rs)提供可独立录制的渲染阶段。原子着色器 Pass 录制一次派发，SDK Pass 录制一次 SDK 调用。资源绑定、跨帧历史和批次提交由调用方组织。在路径追踪中，可见性、积分和显示是执行阶段，分别组合实际的首交、属性构建、采样批次、曝光和显示派发。两条管线调用同一个显示和曝光实现。设计参考 Falcor 9.0 的 Pass 资源声明和执行接口，沿用 Tileink 现有的 Rust、资源与 SDK 接口。 [Falcor RenderPass](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/RenderGraph/RenderPass.h) · [Falcor RenderGraphExe](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/RenderGraph/RenderGraphExe.cpp)

[SHaRC](../../src/native/scene3d/passes/hybrid/sharc.rs)提供清理、种子、缓存求解和移动后发布，各自最多派发一次。[ORCA](../../src/native/scene3d/passes/hybrid/orca.rs)消费更新后的缓存和种子，单独重建漫射间接光。选择 ReSTIR GI 或 NRC 时，图会裁掉整条 SHaRC 和 ORCA 分支。ReSTIR GI 的候选与重采样分别接线，NRD 的信号打包与滤波、DLAA 和 FSR 的引导打包、SDK 调用与输出转换同样分别接线。玻璃光学分支显式声明窗后接收面、按需漫射续追、光学追踪、按需光学续追和镜面／透射解析之间的依赖。

```mermaid
flowchart LR
    S[场景与相机历史] --> V[可见性]
    V --> P[路径积分与重建引导]
    P --> F[可选 RR 或 HDR 插件]
    P --> D[显示变换]
    F --> D
    P --> I[可选诊断]
    F --> I
    I -->|光照视图| D
    I -->|深度或运动| O[输出]
    D --> O
```

启用 `NativeContext::set_pass_profiling(true)` 后，通过 `NativeSubmission::wait_with_gpu_profile()` 读取各命令的 GPU 时间戳。混合光追命令的 `group` 字段标记 RenderGraph 阶段。漫射间接光、漫射降噪信号打包和光学续追各有独立标签。汇总时按组加总 `elapsed` 与 `synchronization`，整次提交仍可以单独计时。关闭详细采集时，帧图跳过标签记录。 [双后端阶段实测](experiments/bistro-render-graph-timing.md)

## 一帧怎样走

硬件与派发尺寸支持时，光学阶段和部分 GI 阶段优先用 RayGen。关闭漫射间接光时，帧图跳过对应阶段。反射和折射仍按其独立设置运行。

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
    V --> G[ReSTIR GI / ORCA + SHaRC / NRC]
    H --> O[接触阴影与光学队列]
    B --> Q[统一求交接口]
    Q --> A
    Q --> R
    Q --> G
    A --> N[SIGMA 单光源软阴影]
    R --> I[直接漫反射 REBLUR]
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

DX12 混合光追在构建标准三角形加速结构时，按世界包围盒合并显著重叠、实例遮罩相同的刚性网格，并把松散网格中可独立包围的连续索引区间拆开。实例共享、姿态、可独立切换的 LOD 和 OMM 保留自己的构建寿命。已观察到独立移动的网格退出合并，后续运动复用静态组。物理几何段映回原对象和三角形编号，因此光栅、灯表和运动重投影仍用同一份逻辑场景。 [NVIDIA 的网格组织建议](https://developer.nvidia.com/blog/creating-optimal-meshes-for-ray-tracing/) · [灯桥镇验证](experiments/rough-glass-path-profile.md#tileink-dx12-场景级-blas-组织)

- 当前首交有两条路径。硬件场景的三角形数达到内部像素数时，直接查询加速结构，避免光栅化大量被挡住的三角形。其余场景在格式和相机允许时优先光栅化。两者写入同一首交记录。
- 当实例槽数不超过 16384、材质行数为 1 至 1024 时，G-buffer 可无损合并这两个标识，并复用首交记录中的几何法线。可从常量表还原材质时用三平面，按命中求值时用五平面。标识超限回到六平面。布局变化会使不兼容的历史失效。
- 间接光和反射透射阶段在设备支持且派发尺寸可用时用 RayGen，仍以内联查询求交。其余入口保留 Compute。能力不足时使用 Compute 加硬件查询，缺少硬件查询时使用软件 BVH。混合管线不要求 SER。按任务压缩的软件队列与硬件重排可以分别评估，详见 [Bistro 的负载与对照](experiments/bistro-hybrid-lanes.md)。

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
5. 在当前接收点为最终样本重查可见性，只计一次直接光。给采样得到的直接漫反射生成 NRD 信号。直接镜面光和主光分别合成，避免滤波后重复叠加。

**容易犯的错误**　同时叠加完整 NEE-AT 直接光和 ReSTIR DI 结果会重复计光。用某一盏灯的遮挡比例乘所有灯的和，会让不同颜色和方向的灯共享错误阴影。NRD 不负责生成候选或选择光源。

**当前的全局候选复用**　有非恒定全景光、长宽均不超过 16384、至少三个活跃灯、内部画面至少 65536 像素且用硬件查询时，每帧建立新的 256 × 256 候选表。首交使用全局抽样，二次命中按法线八分区从 32 个候选中选择。二次选择保留四分之一均匀概率，按实际混合概率校正。表中只共享光源样本、方向、辐射度与抽样概率。各接收点仍分别求值材质、位置相关的光照和遮挡。其余场景直接抽样。该表不保存上一帧的光照。

次级命中和镜面虚拟接收点在网格灯三角形上按面积取样，按实际距离和发光面的余弦转换为立体角 PDF。这个采样分布与 Falcor RTXDI 的网格灯一致。Tileink 沿用自身的平方根重心映射、发光贴图、双面发光和端点可见性。 [Falcor 网格灯采样](https://github.com/NVIDIAGameWorks/Falcor/blob/759aad033ff610fb0d82c74f7e0a508d0096d5f2/Source/Falcor/Rendering/RTXDI/PolymorphicLight.slang) · [DX12 对照](experiments/rough-glass-path-profile.md#falcor-混合管线的窗后续追和三角形灯采样)

## 3. 间接光、镜面与接触阴影

含封闭体且开启穿透时，首交阶段从相机做一次有界查询，记录眼点所在的至多八个介质实例。光学续追和后方接收面着色读取这份当帧记录。眼点在水下时，即使首个可见表面是普通漫反射物体，也能在反弹后穿过水面，并按在水中的路程计算吸收。层级需要一致的绕序。超过容量或查询上限时退回到按命中面推断介质。见[来源 D92](research-credits.md)和[首段复现](snapshot-review.md#the-first-indirect-segment-from-inside-a-solid)。

| 信号 | 第一版做法 | 防止重复计算与伪影 |
| --- | --- | --- |
| 漫反射间接光 | ReSTIR GI、ORCA + SHaRC 或 NRC | 各算法生成漫射间接信号，直接照明和发光单独合成 |
| 清晰倒影 | 低粗糙度保留逐像素方向。高置信的反射命中可用 SSR，屏幕边缘、遮挡、离屏和背面用世界空间射线补齐 | 同一方向只产生一份贡献。反射光源的颜色与镜面上的发光涂层分开，后者跟随首交表面 |
| 粗糙倒影 | 采样 GGX 可见法线，按粗糙度连续调节密度。在 2×2 区域保留代表样本，材质、深度或法线断层处补采 | 未采样位置单独标记，避免滤成黑边。透射独立跟踪并保留界面 Fresnel 与体吸收 |
| Contact Shadows | 沿独立方向光做短距屏幕查询 | 与世界遮挡取更小的可见性，避免重复乘暗。离屏时停止 |

**当前间接光实现**　混合帧图按设置选择 ReSTIR GI、ORCA + SHaRC 或 NVIDIA NRC。三者使用各自的当帧漫射信号。Split Radiance Cascades 已移除。历史做法和测量见[实验报告](experiments/bistro-render-graph-timing.md)。


**相机光学深度**　可选的 `Reflections::max_optical_bounces` 按连续光学事件计数，包括第一次反射或透射、配对出射和全反射。最后一次仍可看到终点的发光面。未设置时保留原来的有限步数，设置时最多可缩短到一步。透射层数独立约束进入的材料数，各漫射 GI 算法有自己的续追预算。见[资料 D95](research-credits.md)及[光路核对](snapshot-review.md#matched-optical-depth-at-grazing-angles)。

**玻璃后漫射预算**　`Settings::glass_diffuse_reduction` 可由宿主连续更新。默认 `None` 使用常规派发，`Some(0.)` 保留完整续追。逐像素 GI 的成片模式已启用透射接收面 REBLUR 时，按当前后接收面队列在画面中的比例缩短薄片和开放界面后的漫射路径。保持折射、首个接收面的直接光、前表面镜面反射及其独立引导。更新预算可沿用时域历史。上限可裁去窗后漫射间接光，接收面会少一些间接亮度。Lumenfold 用已完成帧的 GPU 时间控制这一参数。 [灯桥镇自适应玻璃对照](experiments/lumenfold-hybrid-noise.md#灯桥镇玻璃自适应画质)

**自适应画质**　宿主为每个视口创建 `hybrid::AdaptiveQuality`，指定 30–169 FPS 及三个保留画质的百分比范围。`apply` 为当帧生成设置及计时标记，`observe` 接收该帧完成的 GPU 时间和 `Report::adaptive_work`。发生场景或分辨率切换时可以 `reset`。相同上下限固定该项。Rust 控制器每次调整一项，根据每单位画质损失节省的帧时排序，并用之后的 GPU 帧修正估计。稳定有余量时逐级恢复。普通设置和成片重建尺寸保持原值。

窗后漫射沿用上述 28%–38% 覆盖门槛。逐像素 GI 下有镜面 REBLUR 命中重建时，粗糙不透明反射可在 25%–100% 范围调整采样率，清晰反射和光学界面的采样保留原有策略。ReSTIR GI 第一段始终保留，以 50%–100% 的概率上限选择是否继续，并对保留的续段补偿权重，允许使用相同的储样与降噪历史。控制器使用已退休提交的总 GPU 时间，线上不必开启逐派发诊断。 [自适应画质实验与资料](experiments/adaptive-render-quality.md)

面光源的可见性查询同时返回遮挡物的距离。漫反射 NRD 合并时保留这个近距离，即使该样本没有能量。见 [D113](research-credits.md) 和[接触阴影对照](snapshot-review.md#d113--occluded-samples-at-diffuse-contact)。


`with_stream` 的前一帧参数可用于轮换的姿态缓冲。兼容布局下保留运动重投影，转动超过局部法线变化范围时拒绝该像素的旧选灯和降噪数据。见 [D111](research-credits.md) 和[运动测试](snapshot-review.md)。

间接光最后一次命中理想镜面时，允许沿精确反射方向再检查一次发光面或天空。不会继续计算散射。见 [D110](research-credits.md) 和[三次镜面反射测试](snapshot-review.md#d110--end-a-delta-chain-with-an-emission-query)。

[D109](research-credits.md) 在有二值裁切材质的场景中沿用通用的出发面与端点检查，保留真实遮挡面。软件求交用重心坐标重建主命中位置。详见[暗点诊断](snapshot-review.md#d109--binary-visibility-and-shared-edges)。

通过镜面替换到达漫反射物体后，把物体位置对最后一块理想镜面展开，按已有功率分布采样网格灯。检查两段可见性，只对同平面且已注册的发光命中排除重复项。每个符合条件的接收点至多增加一次求交和一次阴影查询。见 [D108](research-credits.md)。

连续纯镜面链沿用光学反弹上限。将接收面的当前与前帧位置按各自的镜面逆序展开，避免第二面镜子挡住真实运动引导。见 [D107](research-credits.md)。

粗糙封闭介质内按接收材质的漫反射比例分配引导宽度，使用已有透射记录的空闲通道。仅对这类折射路径在首次内部漫反射按方位角和半径平方分四层，增加三次间接光延续。没有额外历史或相机采样。见 [D106](research-credits.md)。

粗糙封闭玻璃保留两路光线。合用 REBLUR 的部分按折射角的立体角变化匹配混合峰值，使用最短正命中距离。仅变更引导和距离归一化，光线仍按原材质粗糙度采样。外侧折射率按空气估算，多层介质存在近似，见 [D105](research-credits.md)。

**全反射后的引导**　从第二个光学事件开始，平滑全反射不再丢弃后方的漫射引导。前后两帧分别组合镜面变换。照明仍使用世界空间的实际受光点。非平滑全反射沿用光学路径。见 [D104](research-credits.md) 和[双次全反射检查](snapshot-review.md#guiding-the-receiver-after-total-internal-reflection)。

**介质内部的部分反射**　闭合界面在反射和透射都可用时，前三个次级分叉分别计算两侧贡献。每条首交光路最多重走八条路径，仍受原光学深度限制。之后根据两侧的能量选择一侧并除以选择概率。全反射和无折射率差的界面不占用分叉次数。玻璃后的漫射引导只接管穿透光路。见 [D103](research-credits.md) 与[部分反射验证](snapshot-review.md#keeping-the-other-lobe-inside-glass)。

**折射色散**　`Material::dispersion` 表示红、蓝折射率相对中心值的偏移量。另一种输入 `Material::abbe_number` 使用[按 D65 计算的柯西折射率](spectral-calibration.md)。遇到有色散的闭合介质时，在相同相机样本和随机数下分别追踪 RGB，离开介质和内部全反射保留通道。三个端点无法共用单一透射任务或接收面，因此含色散的变体在当前着色器内完成透射。光学路径内的漫反射续追沿用已有通道。参见 [D97、D99](research-credits.md)。

**闭合介质的体散射**　表面之间的均匀介质保留未散射透射项和单次散射。开启间接光时还会在介质内按相函数采样方向，沿新的方向计算下一个可见散射点的直接光。每段的散射阶数受当前光学事件后的剩余深度约束，最少保留一次。相函数光线遇到表面停止，不跨表面继续随机游走。见 [D82 和 D101](research-credits.md) 与[解析测试](snapshot-review.md#recovering-light-between-multiple-scatter-points)。

**光学任务**　硬件查询、含玻璃且允许透射、无逐点颜色或自定义逐点程序时，单次反射任务从队首进入，主透射面从队尾进入。一次反射后才发现的透射任务按原像素和种子续追。如果队尾接近尚在消费的队首，追加任务转入已用完的接收面队列区域。其他场景用统一入口。

**玻璃和镜面**　薄片按前后两个界面的总反射率 `2F / (1 + F)` 分配能量。厚玻璃逐界面计算折射、全反射和吸收。`transmission_layers` 按进入的封闭层、穿过的薄片或独立界面计数。退出已进入的同一层时不再扣一次。全反射不消耗穿透层数，光路仍有总步数上限。设为零关闭透射。详见[双次全反射对照 D90](snapshot-review.md#closed-layers-and-internal-reflection)。开启间接光后，透过封闭介质看到的漫反射面会沿原光路的介质栈继续采样，包括光源位于外部的情况。透过光滑界面看到的漫反射主体可使用后方表面的法线和近轴视深作降噪引导，真实路径长度仍用于吸收与纹理过滤。混合光追在这里最多延伸两个漫反射事件，未求解穿过曲折界面到点光源的精确连接。详见[对照与来源 D89](snapshot-review.md#receivers-seen-through-closed-dielectrics)。金属与玻璃混合时，玻璃仅替换非金属部分。反射率估计和光照权重使用同一比例。优先保留第一处命中的自发光和直接光。抽样继续透射时，概率补偿只作用于穿过该界面以后的贡献。光滑镜中若看到高光占优、同时有漫反射底色的不透明面，开启本帧照度复用时按两部分反射能量选择一个方向，最多再延伸三段。每段仍要考虑可见性，不能把这些求交当作零成本。方向采样已覆盖的可见光源不在同一波瓣上重复选灯，虚拟光仍要求显式采样。

**本帧照度复用**　合成视图使用镜面 NRD 且启用间接光时，光学路径可给同一漫反射接收面提供直射和间接照度。两项独立计数，包含有效黑样本。按实例、材质、几何法线、空间格及局部平面校验，格距为两个场景单位。光滑表面按本地颜色和路径权重恢复一次，保留本地高光和发光。高光占优的混合命中每次记入一个漫射估计。选到高光时该估计为零，选到漫射时除一次选择概率，高光始终留在原像素。见[次级照明依据 G1–G3、S5](research-credits.md#次级命中的光泽与漫反射)。每帧清空，最多 131072 个 80 字节记录，约 10 MiB。缓冲区不足或键冲突会退回独立估计。同一格内的光照变化可能被平均，仍需检查近处的遮挡、细小光源和曲面。

在全景候选表启用时，世界空间求交先确定最近命中，再按投影距离、实例和图元验证能否复用屏幕颜色。其余模式先在屏幕行进，失败时再查世界。反射步数为零时均关闭屏幕复用。开启镜面 NRD 并使用稀疏采样时，合成视图可按概率选择粗糙玻璃的反射或透射，并将加权结果交给同一次滤波。光滑玻璃和全密度模式追踪两路后再合并。分层诊断分别输出反射和透射，不使用上述照度复用，不能把降噪后的独立视图简单相加当作合成视图。

**理想镜像中的发光面**　沿确定方向到达的发光面不需要镜面降噪。现有光学记录空闲时，分开保存这部分反射或透射，在降噪之后、最终抗锯齿之前合回。经过粗糙采样或概率裁剪的路径仍进入降噪。详见[测量和适用条件](snapshot-review.md#sharp-light-leaking-into-a-dark-specular-gap)及[资料 D93](research-credits.md)。

**清玻璃后的物体**　合成视图同时启用间接光和两路 NRD 时，符合条件的清玻璃可把闲置的漫射信号留给后方以漫反射为主的接收面。漫射 REBLUR 使用该接收面的法线、表观深度、运动和路径命中距离。无效重投影会写入无效的运动引导。玻璃前的反射使用自己的镜面 REBLUR 和前表面引导。三种逐像素 GI 都支持这条路径，覆盖清晰薄片和单折射界面，并保留宿主的点材质程序。发光命中和无法替换的接收面仍可走光学续追。分层及验证见[灯桥镇 Split RC 玻璃的重影](experiments/lumenfold-hybrid-noise.md#灯桥镇-split-rc-玻璃的重影)。

清玻璃和后方漫射接收面的引导资格独立于 `Reflections::max_roughness`。接收面根据实际命中的漫射响应与高光波瓣分类。暗色粗糙电介质仍可进入漫射通道，窄高光占主导的表面、金属主导的表面及自发光命中继续由独立光学路径计算。依据见 [D119](research-credits.md)。

支持硬件 RayGen 的 DX12 和 Vulkan 在使用 ReSTIR GI 且关闭漫射和镜面降噪时，可单独处理透过开放界面到达的终点漫射接收面。DX12 使用独立 RayGen，Vulkan 使用 Compute 消费队列。入队的光路沿用同一采样和反弹上限。宿主可用 `Settings::rear_matte_queue_mib` 将队列显存上限设为 0–128 MiB，默认 128 MiB。设为 0 或超过容量时，接收面在原派发内完成。 [灯桥镇分派实测](experiments/falcor-hybrid-dx12-audit.md#窗后接收面终点单独派发)

DX12 RayGen 在 ReSTIR GI 启用窗后 NRD 引导时也可使用同一个队列。开放界面的轨迹、接收面直射和 NRD 引导先完成，固定预算的漫射续追由独立派发完成。接收面在原派发内处理闭合介质、色散或自适应窗后预算。 [开启 NRD 的灯桥镇复测](experiments/falcor-hybrid-dx12-audit.md#开启-nrd-时单独派发窗后漫射续追)

薄片后方的直接光连接若再次碰到同一片透明介电玻璃，按阴影命中点的实际色调、覆盖率和两界面菲涅耳透射率传递。其他物体仍按原有遮挡规则处理。后方接收点可从固定发光网格中空间紧凑的三角形范围取样，保留原图元编号、精确着色和全局分布的其余能量。镜面后的局部候选按真实命中面未遮挡的 BSDF 响应重采样。每次估计只对选中的连接查阴影。依据见[研究署名 D29、D57、D59、L5–L6](research-credits.md)。

当没有全景候选池且场景存在网格灯时，部分光泽命中通过 GGX 可见法线方向寻找发光面或天空。直接光仍采样解析灯，并保留漫反射所需的显式选灯。该分工不保证单样本就能击中很小的高亮区域。见[Heitz 的可见法线采样 S3](research-credits.md#着色采样与能量核算)与[实测](experiments/bistro-hybrid-transport.md)。

**接触阴影**　用 `ViewMode::Contact` 检查沿主方向灯的短距屏幕查询。用 `occlusion.contact` 设置搜索长度，为零时关闭。GTAO 已从当前混合管线移除。旧实现的遮蔽与图像对照见[分块、斜边与波纹复现记录](experiments/hybrid-indirect-surface.md)。

**倒影的关键风险**　SSR 命中位置随视角变化，尤其在离屏、新露出和视差很大的物体上。保留命中来源、世界距离与可靠度。缺失样本沿用原采样方向，粗糙度分档连续过渡。用真实命中距离辅助时域重建，必要时另外导出命中点运动供诊断。 [AMD 混合随机反射](https://gpuopen.com/fidelityfx-hybrid-reflections/)


带 NRD 漫射和镜面联合过滤的 Beauty 在满足条件时，会为近处高亮小型网格光源保留一项独立的直接光估计。每组至多八条额外阴影查询，限制接收点同时处理的光源组数。由接收点到光源的实际遮挡决定可见性。局部项在同一表面内合并分层点，细遮挡仍能形成连续半影。无方向光时复用其存储平面。GPU 驱动的实例变换和自定义点着色场景使用常规采样。[实验记录和测量](experiments/bistro-hybrid-shadows.md)。


**间接光方案**　`restir_gi`、`orca_sharc` 和 `nrc` 同一时间只可选一个。Rust 默认关闭漫射间接光。切换方案会重新累积历史。镜面和玻璃由独立光学通道处理。

- **ReSTIR GI 预览**使用 `settings.restir_gi = Some(hybrid::RestirGi::default())`。将 `TILEINK_RTXDI_INCLUDE` 指向本机官方 RTXDI 3.2.0 的 `Libraries/Rtxdi/Include` 绝对路径，由 DXC 读取。每像素追踪新候选，调用 NVIDIA 的时空重采样并验证选中的连线。可以设置 `bounces`、`history`、`neighbors` 和 `spatial_radius`，默认两段漫反射、八帧历史、一个邻域候选、半径 12 像素。`history = 0` 只用新候选。`continuation_roulette` 默认关闭。开启后从第一段接收面按当前吞吐量概率续追，保留的后缀按概率补偿。此选项仅在多段候选生效，会改变间接光的采样方差。 [NVIDIA RTXDI 接口](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirGI.md) · [Bistro 实测](experiments/bistro-render-graph-timing.md#restir-gi-按吞吐量概率续追第二段)
- **ORCA + SHaRC 预览**使用 `settings.orca_sharc = Some(hybrid::OrcaSharc::default())`。Tileink 的两种缓存共用一次种子追踪，ORCA 重建当帧漫反射后缀，SHaRC 保存世界空间的漫反射估计。种子像素直接复用自己的追踪结果。缓存查不到时继续追踪。默认种子比例 6.25%，最细 ORCA 单元边长 0.0625 个场景单位，漫反射深度为两段。 [Jon Greenberg，ORCA](https://advances.realtimerendering.com/s2026/index.html) · [NVIDIA SHaRC 集成指南](https://github.com/NVIDIA-RTX/SHARC/blob/main/docs/Integration.md)
- **NVIDIA NRC 预览**使用 `settings.nrc = Some(hybrid::NrcGi::default())`。复用可选的 RTXGI NRC 桥，优先用完整光路填充训练数据，默认累积 16 帧后才缩短查询路径。网络训练和预测由 NVIDIA SDK 执行。无法建立 SDK 会话时该帧关闭漫射间接光，`Report::nrc` 显示实际使用状态。 [本机安装与 SDK 版本](nrc.md)

ReSTIR GI 在缺少 RTXDI 头文件或未启用硬件求交时关闭漫射间接光。用 `Report::restir_gi` 读取实际模式。支持对应 RayGen 派发的 Vulkan 硬件路径会用 RayGen 生成 ReSTIR GI 候选、重建 ORCA、追踪 NRC。没有 RayGen 则用 Compute 派发。SHaRC 种子、NRC 训练与预测及各模式的解析仍使用各自的阶段。 [Bistro 实测](experiments/bistro-render-graph-timing.md#orca-重建和-nrc-追踪的-raygen-派发)

## 4. 分离降噪与最终重建

**可选 NRD 4.18.0**　[桥接代码](../../build/nrd/bridge.cpp) 分别创建并运行 SIGMA_SHADOW、REBLUR_DIFFUSE 和 REBLUR_SPECULAR。每个视图的每路历史独立，按顺序消费输出后复用暂存纹理。设置 `Settings.shadows`、`diffuse`、`specular` 分别支持 `Denoiser::Off` 和 `Nrd`（默认）。旧的 `Spatial` 设置按 `Nrd` 解释。主光没有半影时跳过阴影降噪。没有需要采样的直接漫反射时跳过该路。[NRD 信号指南](https://github.com/NVIDIA-RTX/NRD) · [4.18.0 参数定义](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/Include/NRDSettings.h)

**NRC 漫射 GI 采样密度**　默认逐像素追踪。设置 `NrcGi::checkerboard` 后，Beauty 视图在支持棋盘格的 ABI 7 NRD 桥上按行交替发射漫射 GI 射线，保留训练种子及降噪距离外的完整采样。局部直接漫射和间接光一起打包，REBLUR 使用完整分辨率的深度、法线和运动重建；直接光储样、SIGMA、镜面 REBLUR 与 DLAA 的尺寸不变。其他视图、缺少新版桥或漫射 REBLUR 无法启用时沿用全率。用 `Report::nrc_checkerboard` 检查实际档位。已有 CMake 构建缓存如果禁用了 `NRD_SUPPORTS_CHECKERBOARD`，重新配置时设为 `ON`。 [NVIDIA RTX 团队，NRD 4.18.0 棋盘格集成说明](https://github.com/NVIDIA-RTX/NRD/blob/v4.18.0/README.md#iq-vs-performance-tracing-and-denoising-resolution)

| 通道 | 输入契约 | 使用位置 |
| --- | --- | --- |
| 共享几何 | `IN_VIEWZ` 线性视深、`IN_NORMAL_ROUGHNESS` 按所选编码打包、`IN_MV` 与约定比例和方向一致。前后帧投影、抖动、帧间隔和重置状态一致 | 默认使用不含宿主 HUD 的首交表面。透明薄片的后方漫射可临时使用接收面的引导，镜面降噪前恢复前表面 |
| SIGMA | 只对主方向光编码二值遮挡与最近不透明遮挡距离。仅部分透光的样本在二值遮挡中视为开放 | 解包后乘回透光系数，避免把半透明表面作为黑色遮挡扩散到邻居 |
| REBLUR Specular | 从镜面信号中移除材质调制，传入线性 HDR 镜面辐射与按视深、粗糙度及 SDK 参数归一化的反射命中距离，写 `IN_SPEC_RADIANCE_HITDIST` | 解包并还原一次镜面调制。保留首段反射命中的距离，区分未采样与天空。不能用影子射线长度、主深度、总路径长度替代 |
| REBLUR Diffuse | 用 `IN_DIFF_RADIANCE_HITDIST` 输入移除反照率后的 YCoCg 漫射照明和以接收面视深归一化的距离。启用 GI 时可合并间接光，薄片后可使用后方接收面的照明 | 在追踪反射前取回结果，恢复一次材质颜色。信号已包含间接光时避免重复叠加。主光、镜面光与自发光单独合成 |
| 透明与大气 | 透射厚度、发光和快速变化覆盖率分别处理 | 使用各自的有效性和反应掩码。透明粒子、体积雾和文字不混入镜面过滤缓冲 |

**独立参数**　`Settings.filters` 包含当前滤波参数和兼容字段。调用 [`FilterSettings::validate()`](../../src/native/scene3d/sampling/scene/hybrid/filters.rs) 检查范围、历史帧顺序和半径上下限。渲染前会检查全部组，包括暂未启用的组。参数改变后历史重新开始。

| 分组 | 数量 | 适用范围 |
| --- | ---: | --- |
| [`nrd.common`](../../src/native/runtime/nrd_settings.rs) | 9 | 所有启用 NRD 的信号。设 `split_screen = 0.5` 可比较左侧原始输入和右侧降噪输出 |
| `nrd.sigma` | 2 | 主光软阴影 |
| `nrd.relax` | 21 | 旧桥接布局兼容字段 |
| `nrd.reblur` | 29 | 漫射与镜面。距离归一化同时作用于输入打包和 SDK。仅稀疏采样时需要补齐未命中采样位置 |
| `ao`、`direct`、`reflection` | — | 环境遮蔽和光路重建的接收面约束 |

材质类别相关选项只在命中对应表面时生效。相机矩阵、运动矢量、历史重置和资源布局由渲染器管理。未提供输入的置信度、遮挡变化混合图和棋盘采样等 SDK 选项没有用户开关。见[庭院直接光与三路降噪验证](experiments/hybrid-direct-light.md)。

**显存预算**　任一路 NRD 启用时，Tileink 共享的引导与输入输出暂存纹理合计每个着色像素 36 字节。各信号的 NRD 持久池和临时池另计。此数值不含间接光资源、光源池、BVH、最终抗锯齿或宿主资源。[NRD 显存表](https://github.com/NVIDIA-RTX/NRD#memory-usage)

**最终重建每帧最多一次**，在场景线性色合成后、显示变换与 HUD 前运行。`AntiAliasing::SuperResolution` 复用 [SuperResolution](../../src/native/scene3d/resolution.rs) 枚举。切换重建方案、尺寸或显式重置时不复用旧历史。

| 选择 | 实施方式 |
| --- | --- |
| DLSS | `Dlaa` 使用原生分辨率。`Quality`、`Balanced`、`Performance` 采用运行库推荐的输入尺寸。不会再运行 RR |
| FSR | `FsrNative`、`FsrQuality`、`FsrBalanced`、`FsrPerformance` 使用 1、2/3、10/17、1/2 的宽高比例。固定集成的 [FidelityFX SDK 1.1.4](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/releases/tag/v1.1.4) 对应 [FSR 3.1.4](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/blob/c6efa6bf7f2027b3ec94f28578bb5965eabb9e55/sdk/include/FidelityFX/host/ffx_fsr3upscaler.h)。在成功创建的上下文上查询提供方版本 |
| Tileink TSR | `AntiAliasing::Tsr` 的 `tsr_scale` 为 0.5–1。独立实现运动重投影、新露出检测和邻域约束。若抖动在深度边缘采到不同表面，仅在实际运动小于抖动位移且小于半像素时允许有限的历史复用，并以当前邻域约束颜色。沿视轴运动也参与判断。原生比例时用于抗锯齿 |
| 调试或运行库不可用 | `AntiAliasing::Off` 或独立诊断视图跳过重建。找不到所请求的运行库时在原生分辨率使用 TSR。若选定缩放尺寸后创建上下文失败，TSR 从该尺寸重建 |

TSR 对静止的同一表面比较当前 3×3 邻域和重投影颜色。亮度与两个色度分量均受邻域支持时，稳定表面按历史重置后经过的帧数 n 将旧颜色权重从 0 逐步提高到 n / (n + 1)，上限为 31/32。超出范围时按相对色差降低信任度。只允许亮度按局部标准差扩展裁剪范围，色度保持在当前邻域内。运动、表面切换和自发光会限制历史权重。此调整复用原有的 TSR 缓冲区，切换到其他抗锯齿方案时不生效。

### 本地可选运行库

- 由应用显式提供受信任的绝对路径。FSR 可通过 [安装脚本](../../scripts/ps1/install_fsr.ps1) 构建，将 `TILEINK_FSR_DIR` 指向 DLL 所在目录。Windows Vulkan 使用 `tileink_fsr_vk.dll`，DX12 使用 `amd_fidelityfx_dx12.dll`。
- 用 `TILEINK_DLSS_SR` 指向 [DLSS 桥](../../build/dlss/sr.cpp)，或由宿主在首次探测前调用 `NativeContext::preload_dlss_super_resolution`。混合管线只请求一次 DLAA 或超分。宿主可通过 `NativeContext::set_rtxdi_include_dir` 指定本机受信任的 RTXDI Include 目录，环境变量 `TILEINK_RTXDI_INCLUDE` 优先。
- 需要 NRD 时，在本机准备许可允许使用的 v4.18.0 源码及其依赖，按 [CMake 配置](../../build/nrd/CMakeLists.txt) 编译。示例为 `cmake -S build/nrd -B target/nrd-bridge -DNRD_SDK=<本机路径> -DNRD_SUPPORTS_CHECKERBOARD=ON`，再运行 `cmake --build target/nrd-bridge --config Release --target tileink_nrd`，用 `TILEINK_NRD` 指向 ABI 7 的 `tileink_nrd.dll` 绝对路径。ABI 6 桥支持全率漫射 REBLUR，更早版本支持对应的阴影与镜面设置。宿主也可在首次探测前用 `NativeContext::preload_nrd_bridge` 提供受信任的本地桥接库，再用 `NativeContext::nrd_bridge_version` 核对是否可加载。缺少兼容库时，对应信号直接以当前样本合成。可从 `report()` 核对实际选择。SDK、库和生成的着色器均不随仓库分发。
- 借用 Vulkan 设备时通过 `NativeContext::from_vulkan_with_rendering` 单独声明实际启用的光追和图形功能。计算设备可在不启用光追扩展时使用软件求交。光栅图元 ID 需要 graphics 队列与 geometryShader。降噪需要扩展格式与相应存储写入，FSR 还需要启用 16 位运算、两项 KHR 内存扩展及其入口。旧导入方式不会自动推断这些能力。

## 5. 落地顺序和验收

下表保留各阶段的验收目标。当前的[离屏测试](../../tests/sampling_query/hybrid.rs)覆盖核心光照、透射、OMM、反射来源、双后端重建与状态切换。完整场景运动、持续运行、预算与大规模几何验收另行记录。

| 次序 | 交付 | 最小验收 |
| --- | --- | --- |
| P0.1 | 在 `scene3d` 下增加独立的 `hybrid` 入口与资源生命周期。重用 [场景](../../src/native/scene3d/scene.rs)、[运动匹配](../../src/native/scene3d/aa/motion.rs) 和材质解码 | 首交深度、运动、法线、材质、掩码各有诊断图。静止、平移、蒙皮、浮动原点与传送测试。全路径模式不创建混合资源 |
| P0.2 | 将 [现有硬件查询](../../src/native/scene3d/sampling/scene.rs) 包成统一求交接口，做小网格 GPU 软件 BVH，随后接入增量 BLAS/TLAS | 同一组固定与随机光线对照 CPU 穷举，逐条核对命中、距离、材质与可见性。覆盖负缩放、裁切叶片、重叠实例、平行方向、空场景和无 RT 扩展设备。共享边允许等距命中，不能让光线漏过 |
| P0.3 | 先单主光硬阴影，再接 NEE-AT 候选、当前帧 RIS、时间复用、空间复用和 SIGMA | 双异色灯、快速开关灯、遮挡移动、纹理发光与单色天空。每一阶段对照已知光照积分和高采样结果，检查均值与闪烁，特别检查主光不重复 |
| P1.1 | 接入可选漫射间接光和独立遮挡诊断 | 薄墙、拐角、开门、空洞和离屏发光。检查漏光及切换时的历史失效 |
| P1.2 | 随机 SSR、补射压缩、屏外反射命中着色、REBLUR Specular、透明层与介质 | 对比全世界射线基准。检查镜面出屏、粗糙窗帘、反射里自发光图案、信标、玻璃和水面。单独输出屏幕命中率、补射数、命中距离和滤波前后图 |
| P1.3 | 接入最终重建、可选 SDK 回退、Demo 与 Lumenfold 设置和诊断 | 在有无可选依赖时启动，强制软硬切换，验证首帧、历史重置、分辨率变化和 HUD。宿主已有 Vulkan 设备时不重复创建设备，不代替用户修改驱动 |

**宿主边界**　Lumenfold 通过渲染模式选择 Path 或 Hybrid。Path 仍要求硬件查询。Hybrid 将静态网格和刚体实例交给同一个渲染接口，宿主单独声明设备特性与材质、相机和特效流。

**建议暴露的设置**　按渲染模式、求交、直接光、间接光、反射、局部阴影、降噪和最终重建分组。高级设置包含候选数、复用轮数与历史上限、间接光采样预算、镜面补射预算、局部阴影半径、三路降噪算法及各自的参数。显示实际生效的降噪算法和回退状态。单独保留无历史、仅当前帧和世界射线对照视图，方便区分求交错误与滤波拖影。

**回归与性能记录**　光照正确性先用线性 HDR 与同材质的高采样参考对比，分离材质、曝光和采样差异。静态看平均能量、绝对误差和边缘，运动看按运动重投影后的残差、遮挡新露出、停止后恢复时间。对比同一输入和相机，分别记录 DX12、Vulkan 的实际后端、3D GPU、呈现、平均 FPS、P95、Pmax、峰值显存、冷启动与稳定阶段，另报阴影、反射补射和 GI 射线数。没有实测前不承诺帧数。性能实验按[实验记录要求](experiments/README.md)单独开展。

**复查方法**　分别用 `cargo test --release --no-default-features --features vulkan --test sampling_query hybrid_tests:: -- --test-threads=1` 和对应的 `dx12` 命令。可将 `TILEINK_HYBRID_CAPTURE` 指向本机输出目录保留测试截图。设置 `TILEINK_REQUIRE_NATIVE_AA=1`、`TILEINK_REQUIRE_NRD=1` 可要求实走外部运行库，`TILEINK_REQUIRE_REBLUR_DIFFUSE=1` 要求运行漫射 REBLUR，`TILEINK_REQUIRE_NRD_CONTROLS=1` 要求应用非默认降噪参数。`TILEINK_REQUIRE_FSR_VERSION=3.1.4` 可限定版本。测试缺少运行库的回退时，将前三个运行库要求设为 `0`，移除参数与版本要求，并隔离本机 DLL 搜索目录。
