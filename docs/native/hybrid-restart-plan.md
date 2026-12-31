# Tileink 混合光追重建计划

2026-12-30 · 设计评审 · `codex/hybrid-restart`，以 `5f6dc3767` 为工作起点。保留已验证的求交、材质、资源管理和测试，用独立模块逐阶段替换光照管线。

## 交付标准

原生 1080p、RTX 4090、DX12 和 Vulkan 的 Bistro Outside 默认档，同时开启主光和局部灯阴影、间接光、反射、透射与一次最终重建。**静止机位和固定移动轨迹分别通过 120 GPU FPS，并且相同后端的平均 GPU 帧时和 P95 均低于当前全路径生产配置。** 后续目标为平均帧时至少低 20%，P95 至少低 15%。帧率用完整 GPU 帧时计算，另记应用实际呈现、CPU 提交、P99、场景更新尖峰和显存。比较锁定机器、相机、场景版本、光源状态、几何/OMM 配置、输出与内部尺寸，公开列出各模式真实启用的重建及选项。关闭帧生成、动态分辨率和自适应档位。120 FPS 是 DX12 和 Vulkan 各自的门槛，某一端更快无法抵偿另一端。

再验证一条 Bistro 室内外过渡和一条 Lumenfold 游戏轨迹。前者关注光源、镜面与玻璃的压力，后者覆盖光追半径、区块更新、实体和水面。默认混合档在这些轨迹上的平均和 P95 也应领先各自的全路径配置。软件 BVH 有独立验收与预算。原生、超分、GPU 帧率和呈现帧率分别报告。高级档允许用户主动增加预算，界面显示实际生效值。渲染正确性用可计算的小场景、各光照层和运动检查独立验收。全路径只作为计时对照。

## 为什么重做工作分配

| 已有证据 | 对新管线的约束 |
| --- | --- |
| 旧版 Bistro 曾在两端实测约 130 GPU FPS，但记录也明确提到下窗偏暗、镜面噪声和局部亮点。 [历史实测](experiments/bistro-hybrid-lanes.md) | 130 FPS 说明旧工作量有参考价值。复用已验证的 G-buffer 布局和候选共享思路，重新验证光路语义。 |
| 重建版的 H72，在同样为原生 1080p 的资源配置里关闭间接光和光学后，整帧仍为 DX12 7.695 / Vulkan 7.500 ms，其中直接选灯与遮挡约 3.8 / 3.7 ms。 [H72](https://github.com/Jianqoq/tileink/blob/codex/hybrid-rebuild/docs/native/experiments/bistro-hybrid-work-budget.md) | 从第一版就给直接光设预算。去掉低灯数场景的全屏 reservoir 固定成本。 |
| H79 的同机位 DX12 消融中，完整反射约 13.97 ms，保留首个命中着色时约 7.74 ms，仅首段求交约 2.11 ms。H74 的独立计数亦显示探针、反射、透射各自执行大量光段和连灯。 [本机 H79](../../../hybrid-next/docs/native/experiments/hybrid-reflection-cost-breakdown.md) · [本机 H74](../../../hybrid-next/docs/native/experiments/hybrid-secondary-visibility.md) | 优先减少次级材质求值、重选灯和重复可见性。SER、队列重排和哈希微优化排在工作量重构之后。消融用来定位大头，计时差不能等同于单条 GPU 指令代价。 |
| Restart 的最新提交给 RELAX 输入补了真实遮挡距离。早期薄玻璃、遮罩和镜面案例也出现过缺光、重影和无效引导。 [Restart 快照复盘](snapshot-review.md) | 从首个阶段规定法线、距离、运动、可见性、概率和历史的契约。迁移时保留这些回归覆盖。 |

各历史数据属于各自的构建与画质配置。H74 和 H79 来自本机 `hybrid-next` 工作目录。

## Falcor 9.0 做实验基线

**适合做第一套可运行的模块实验基线。** 用独立的 Mogwai / Python Render Graph 固定相机、光源、曝光和输出，在 DX12 先跑 G-buffer/V-buffer → RTXDI → NRD → 合成，逐阶段查看原始导向、遮挡、降噪输出、时间和资源。Falcor 9.0 的构建清单包含 GBuffer、RTXDIPass、NRDPass、DLSSPass 等。实验用合成场景校准接口，在准备好相同几何和灯表时再测代表性负载。ReSTIR PT Enhanced 是它的 PathTracer 功能。本计划直接光用 ReSTIR DI。 [Falcor 9.0 说明](https://raw.githubusercontent.com/NVIDIAGameWorks/Falcor/9.0/README.md) · [Pass 清单](https://raw.githubusercontent.com/NVIDIAGameWorks/Falcor/9.0/Source/RenderPasses/CMakeLists.txt) · [9.0 发布记录](https://github.com/NVIDIAGameWorks/Falcor/releases/tag/9.0)

**Tileink 继续作为生产基线。** Falcor 框架支持 DX12 和 Vulkan，但 9.0 的 `NRDPass` 构造函数显式要求 D3D12。Tileink 在自己的 DX12、Vulkan 和 Minecraft 导入设备上实测完整管线。世界增量、软件 BVH、材质、资源生命周期继续使用 Tileink 的实现。间接光、玻璃/水面、体积、自适应预算要在 Tileink 里独立实现和验收。Falcor 的代码许可与它链接的各 SDK 分开核对。 [Falcor 9.0 NRDPass 源码](https://raw.githubusercontent.com/NVIDIAGameWorks/Falcor/9.0/Source/RenderPasses/NRDPass/NRDPass.cpp) · [Falcor 9.0 许可](https://github.com/NVIDIAGameWorks/Falcor/blob/9.0/LICENSE.md)

## 帧图与预算

```mermaid
flowchart TD
    scene[场景增量 · 灯表与稳定 ID] --> geometry[光栅首交 · 紧凑 G-buffer · Hi-Z]
    scene --> queries[BLAS / TLAS 或软件 BVH]
    geometry --> lights[主方向光 · 其余直接光]
    queries --> lights
    lights --> local[SIGMA 主光遮罩 · REBLUR 随机直接光]
    geometry --> diffuse[可见接收面探针 · Split RC]
    queries --> diffuse
    diffuse --> hdr[基础 HDR · 直接光 · 间接漫射 · 发光]
    local --> hdr
    geometry --> optical[镜面 · 粗糙反射 · 透射分类]
    hdr --> optical
    queries --> optical
    optical --> filter[按信号重建反射与透射]
    hdr --> composite[合成光学 · 大气与体积]
    filter --> composite
    composite --> aa[一次 AA 或超分 · 色调映射 · HUD]
```

下面是 Bistro 默认档的**设计分配**，按平均 GPU 关键路径预算，总计 **6.90 ms**，对应约 145 GPU FPS 的研发目标，给 8.33 ms 发布门槛留余量。阶段时长须由实测校准，包括正式启用的 resolve、barrier、清理、格式转换和重建。分项允许重新分配预算，完整帧的门槛保持固定。

| 阶段 | 分配 ms | 从第一版防止开销失控 |
| --- | ---: | --- |
| 场景增量与 AS | 0.65 | 静态 BLAS 复用；动态更新按实例脏集；计入移动时 GPU 构建和 CPU 上传。 |
| 首交、材质和 Hi-Z | 0.85 | 通用材质一次求值。普通平面与光学专用字段分开存。Hi-Z 仅按消费者分配。 |
| 主光和其余直接光 | 1.20 | 小灯表走分块精确路径；大量灯走有界 ReSTIR DI；统计最终遮挡和额外校验射线。 |
| 间接漫射 | 0.95 | 可见接收面的探针覆盖与方向预算；分别计时探针分配、追踪和区间重建。 |
| 镜面和粗糙反射 | 0.90 | SSR 先判有效性；每条方向只选一种确认的来源；昂贵着色只用于需要的紧凑像素组。 |
| 光学透射 | 0.50 | 首交分类后只派发有透射的像素；清玻璃、水与多层介质有独立上限。 |
| 信号降噪和重建 | 0.85 | 空通道跳过；默认只处理有采样噪声的信号；先正确再证实合并有净收益。 |
| 大气、体积和合成 | 0.35 | 天空 LUT 按参数重用；体积按视锥网格和可用灯预算更新。 |
| 最终重建和显示 | 0.65 | 所选 AA 的成本计入整帧；原生和各超分方案分别量出代价。 |

## 算法选型与正确性

### 1. 首交、求交和更新

- 默认光栅首交。延迟光照读取线性视深、几何和着色法线、材质参数、发光、稳定对象/材质版本和当前到上一帧的运动，其他光学字段由材质表按需索引。以实际映射、寄存器和带宽收益决定压缩布局。高几何复杂度要求切到首交 RayQuery 时，用同一记录核对 alpha、变形顶点、深度和运动一致，再测两端实际收益。
- 共用 `any_visible`、`closest_hit`、`segment_transmittance` 三类语义。普通硬件射线优先内联查询且特化不透明材质。支持且允许的 OMM 加速 alpha 二值命中，未知透明度继续走原 alpha 测试。透明透射有序处理边界与吸收。软件 BVH 使用相同的测量区间、正反面、透明度和自交规则。可见性质量由资产与明确的用户设置控制。
- 静态、刚体、变形分别选择 BLAS 复用、TLAS 更新、动态 BLAS refit/rebuild。重建依据实际拓扑或 refit 退化信号，按内存上限和预算执行。相机裁剪只作用于首交，离屏可见的投影物与反射物保留在正确的射线集合。Minecraft 区块经增量上传，切维度、传送和改变浮动原点用代次失效。 [Microsoft DXR 1.52](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html) · [Khronos Ray Query](https://docs.vulkan.org/refpages/latest/refpages/source/VK_KHR_ray_query.html)

### 2. 直接光与软阴影

- **主方向灯**可独立采样一次完整的软阴影可见性。在同一次合格求交里取实际遮挡距离，按固定 NRD 版本的接口打包半影、深度和运动，SIGMA 输出还原后只乘主灯。无半影主灯用硬阴影。GTAO 只补插值间接漫射的局部遮挡。可选 Contact Shadows 短程查 Hi-Z，仅用于明确的近场覆盖缺口。同一遮挡语义按更强遮挡合并，并监控透光和软边是否被错误压暗。
- **其余灯**含解析、面积、网格自发光和按定义参与直接积分的环境。没有有效候选就跳过。小灯表或完整分块列表直接枚举，点光可做确定性遮挡，面积光仍按灯面采样。溢出时用完整分布进入随机支路。高密度灯区使用 ReSTIR DI。先做 RIS 验证目标、概率与能量，再加入时空复用。初始分布使用稳定灯表、alias/pre-sampling 及必要的局部提议。若用 NEE-AT，复用的是独立候选与真实 PDF。ReSTIR 管选择，最终胜者在当前接收点重查遮挡。灯移动、消失或切换分区刷新相应历史。
- 从 2–4 个初始候选、0–4 个空间邻居开始量预算。优先省三处全屏成本。把稳定灯提议移到分块预计算；对同一像素复用已经解码的表面；只在候选目标与几何、运动边界允许的瓦片试做 2×2 稀疏着色。稀疏估计用接收面引导重建，遮挡变化、强阴影和细几何主动增加覆盖。逐像素有效性以及实际发出的影线可查。密度和校验率属于画质设置，默认值由两端复测选定。
- REBLUR 处理带颜色的低采样直接光，入参按实际波瓣打包，可选 RELAX 比较运动表现。SIGMA 不在局部灯池复跑。物理归属固定：太阳、局部灯、天空、可见自发光、经散射抵达的发光分别定义清楚。图层合成前可查 raw、命中距离、预算回退、出滤波和最终 HDR。 [Bitterli 等，ReSTIR DI，2020](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/) · [RTXDI 集成说明](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/Integration.md) · [NRD 4.18.0 接口](https://github.com/NVIDIA-RTX/NRD/tree/v4.18.0)

### 3. 按几何分配可见接收面探针

- **以现有 Split RC 为生产基线。** 固定世界网格和基于它的表面稀疏变体已因 Bistro 的近场、亮度和颜色变化淘汰。依据现有首次命中接收面分配屏幕探针。平坦表面有独立方向支持时降低密度。细几何、深度不连续和新揭露使用实际接收面补采。 [实验记录](experiments/bistro-render-graph-timing.md#可见表面分配与世界探针休眠) · [Wright、Narkowicz、Kelly，Lumen，2022](https://www.realtimerendering.com/advances/s2022/SIGGRAPH2022-Advances-Lumen-Wright%20et%20al.pdf#page=146)
- 区分实测局部样本、级联积分值和缺失支持。几何接受条件包括实际可见性、实例与材质、法线以及投影足迹内的接收面一致性。独立样本进入原级联的距离和方向区间。回归重点覆盖首个极端光样本经空间重建及 RELAX 扩散后的伪影。反射、透明和后侧接收面仍有独立任务。 [Boissé 等，GI-1.0 第 2.1、2.4 节](https://gpuopen.com/download/GPUOpen2022_GI1_0.pdf) · [Tollenaar 的 Split RC 说明](https://www.jacktollenaar.top/articles/split-rc.html)
- 分别统计实际探针任务、方向覆盖、近远段材质求值、直接照明、可见性和回退，以同一光照与几何对比阶段预算。保留有效零、未观测和遮挡三种状态。验收覆盖薄墙、接触阴影、运动揭露、动态灯、画质与两个后端的计时。 [Split RC 论文](https://arxiv.org/abs/2607.20384) · [Chandra](https://github.com/entropylost/chandra)

ReSTIR GI 可以作为独立的漫反射间接光实现。Ouyang、Liu、Kettunen、Pharr、Pantaleoni（2021）从相机可见表面生成并着色间接路径样本，在屏幕空间重采样这些样本。采用这条路径时，初始候选、储样池更新和可见性重查替代 Split RC 的前侧漫反射探针、区间沉积和合并。候选的真实次级求交、照明和最终滤波仍计入帧时。NVIDIA RTXDI 集成文档指出低粗糙度表面可从保留原始样本的 MIS 获益。Tileink 的前侧联合任务还追踪部分粗糙反射，并可把透明命中送入续追。切换间接光方案时，这些输出要有单独的光学生产者。性能要按同等间接光覆盖比较，包括视线揭露时的历史拒绝以及两端的结构与显存开销。此处是候选分析。 [ReSTIR GI，2021](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) · [RTXDI 集成指南](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/RestirGI.md)

- **NRC 独立档**复用现有 RTXGI SDK 桥，按光线足迹与材质选择查询点。每帧稀疏训练生成辐射度，查询、预测与合成分别计时。缓存只补被终止的续追贡献。现有全路径测量提供桥接开销的背景。 [Müller、Rousselle、Novák、Keller，2021](https://research.nvidia.com/labs/rtr/publication/muller2021nrc/) · [NVIDIA RTXGI NRC 指南](https://github.com/NVIDIA-RTX/RTXGI/blob/main/Docs/NrcGuide.md) · [Tileink 全路径记录](experiments/bistro-nrc.md)
- **ORCA + SHaRC 组合档**由稀疏完整种子填充当帧 ORCA 数据，SHaRC 负责世界空间多跳辐射度缓存。种子成本、查询回退、跨帧更新与合并都计入同一整帧结果。先检查已存在的全路径联合更新机制可以复用哪些组件。早期全路径的组合结果相对同构建的关闭档更慢。混合光追另测。 [Greenberg，ORCA（SIGGRAPH 2026）](https://www.advances.realtimerendering.com/s2026/) · [NVIDIA SHaRC 集成](https://github.com/NVIDIA-RTX/SHARC/blob/main/docs/Integration.md) · [Tileink 缓存组合实验 #448](experiments/bistro-rtxpt.md)

### 4. 镜面、粗糙反射与透射

- **镜面**保留准确的反射方向和正常的像素覆盖。Hi-Z SSR 只接受经命中区间、表面和朝向验证的命中。屏外、遮挡、新揭露和没有可靠来源时，按同一方向发有限的硬件或软件射线。折返后使用实际命中或明确的环境来源。首表面上的发光图案随其自身运动，镜中像使用虚拟命中或替代接收面运动。SSR 读当前可确认的基础光照。后方表面有强方向相关材质时，重新评价或走实际命中着色，避免把摄像机看到的高光直接用作镜面传来的光。
- **粗糙反射**用 GGX 可见法线采样，按粗糙度和投影足迹将任务分组。宽波瓣默认稀疏采样；剪切边缘、深度/材质不连续、运动揭露与镜面分到单独预算。二次命中优先使用可复用的材质、出射漫反射和间接场查询，覆盖以外只做一次受约束的灯光连接。默认反射后缀有明确长度，命中灯面、环境和显示的尽头规则一致。多镜反弹或高质量命中着色属于用户明确选择。先减少重算，再考虑把共享缓存扩展到局部灯。
- **透射**独立跟踪能量、覆盖和后方接收面，清玻璃、水和多层固体分队列。保留 Snell/Fresnel、全反射和按路程吸收。清玻璃后表面可用替代引导，界面反射与折射不互相借用 hit distance 或历史。只对实际混合覆盖的像素进行本帧边缘补采。毛玻璃和液态玻璃保留真实微表面散射，按独立置信度选择重建。用于色散的焦散光束、复杂多层和高预算重采样独立开启，光能按发射与接收路径记账。
- 反射历史只接受相符的命中与引导。REBLUR 的 normalized hit distance、半径和运动依所锁版本打包；透射按自身接收面或足迹重建，并独立显示异常图层，避免把混合光学当成同一个不透明高光信号。 [AMD Hybrid Stochastic Reflections](https://gpuopen.com/fidelityfx-hybrid-reflections/) · [AMD SSSR 1.5](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/stochastic-screen-space-reflections/) · [Epic Lumen 技术说明](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-technical-details-in-unreal-engine?application_version=5.9) · [PBRT 4e Dielectric BSDF](https://pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF)

### 5. 大气、体积与最终重建

- 天空、太阳盘、透射、多次散射 LUT 共享，按参数变化更新。太阳盘的绘制、独立主灯和环境采样有明确归属。雾和光束走带深度切片的 froxel 体积，累积入散射和透射率；灯按体积范围分配，束内阴影保留遮挡，稀疏更新按体积自身的运动和内容失效。用恒定介质的解析透射、薄片遮挡与独立体积层看漏光、横带、切片和时域拖影。体积禁用时跳过整路。 [Frostbite 体积渲染，2015](https://advances.realtimerendering.com/s2015/) · [Hillaire 大气 LUT，2020](https://github.com/sebh/UnrealEngineSkyAtmosphere)
- 默认使用一个最终重建方案。原生时可选 DLAA、原生时域 AA 或受支持的 FSR Native AA；超分时可选 DLSS SR 或实际加载的 FSR 运行时支持档位。每项显示内部分辨率、输出尺寸、实际算法/版本和回退原因。SDK 可选。缺少时提供已有可运行的时域 AA；缺 NRD 时只启用相应信号的已验证回退。禁止叠加第二次全屏时域 AA。体积、玻璃和 UI 按各自的数据约定合成。 [NVIDIA Streamline DLSS](https://github.com/NVIDIA-RTX/Streamline/blob/main/docs/ProgrammingGuideDLSS.md) · [AMD FSR 3.1](https://gpuopen.com/fidelityfx-super-resolution-3/)

## 用户设置与接口

由引擎给出有类型和版本的画质配置，F12 Demo、Lumenfold F7、CLI 与性能回放使用同一套语义、单位和有效范围。设「性能 / 平衡 / 高画质 / 自定义」，预设只设置可见字段。允许逐项覆盖，显示配置值、实际值、启用条件和预期画质取舍。可选自动帧时预算单独开启；限幅、迟滞、切换频率和实际质量可见。固定设置的测量关闭自动预算。

| 分组 | 提供的画质与性能控制 |
| --- | --- |
| 几何与距离 | 光追范围、二级实例 LOD / 距离、动态更新预算及可选的高精度材质引导。硬件/软件求交可查询及诊断强制，OMM、SER 默认按实际能力和收益自动。 |
| 主光和局部灯 | 主光阴影开关与软阴影采样，ReSTIR 初始候选数、空间邻居/半径、历史限制、复用与校验质量，接触阴影长度、步数、厚度，解析灯透过薄玻璃。 |
| 间接光和遮蔽 | 级数或探针覆盖、间距、每帧探针和方向预算、最大距离、更新/历史、近场 GTAO 半径和样本数。只显示所启用的 GI 算法相关选项。 |
| 反射、玻璃和水 | SSR 开关、步数、距离、命中厚度、置信度分档。各粗糙度的采样率、反射和折射距离、反弹/光学事件/介质层上限、命中光照质量、折射边缘覆盖、焦散/色散质量。 |
| 大气和体积 | 体积开关、网格分辨率、深度层、更新频率、散射档、体积阴影和光束强度。 |
| 降噪和输出 | 每路算法和采样输入档、SDK 公开且支持的可调项、历史与空间预算，AA / 超分方式及档位、分辨率比例/动态下限、锐化。 |
| 诊断 | 原始与重建后各层、历史拒绝原因、实际预算、SSR 命中与回落、探针有效率和渲染计时。诊断计数、拾取、逐帧回读均按需开启。 |

每个质量取舍有独立的开启条件、资源和退出点。物理计算所需的 Fresnel、PDF、坐标方向、深度测度、能量分配和修复后的自交检查是算法契约。发现实际错误时修复契约并加场景，配置只控制正常的取舍。改变历史不兼容的设置，只失效相关层。关闭的功能跳过派发，退出后按 GPU fence 回收其专用资源。

## 优化与实施顺序

1. **M0 固定基线和测量**。保存当前全路径、旧混合和 Restart 的可复现配置，收集 GPU/实际呈现、P95、显存峰值、AS 更新、编译器和重建版本。搭建 Falcor 的小图与 Tileink 原生 1080p 回放。用时间戳及 Nsight 记录实际 GPU 关键路径，稳态、运动、冷启动三组分开。性能测量关闭逐样本计数和图像回读。
2. **M1 先压首交与直接光**。完成紧凑 G-buffer、AS 和三类求交，主灯 SIGMA 与低灯数快路径先通过，再加 ReSTIR DI 和局部光降噪。验证强运动、双异色灯、动态灯和狭窄遮挡。首交到基础光照加相关降噪的成本先与分配对齐，再接间接光。此阶段先验收通路和数据，任何缺分支版的整帧速度只记为预算下限。
3. **M2 验证可见表面上的 Split RC 预算与一跳反射**。比较逐像素与几何引导的稀疏安排，使用固定光照和相同的小场景验收薄墙、移动、角域和间接光近场。然后接 SSR + 相同方向的场景回落、镜面和稀疏粗反射。计数次级求交、重新选灯、遮挡和材质求值，确认复用确实删掉工作。成功重建的射线、缺失样本和黑样本在数据上独立。
4. **M3 加透射、体积和最终重建**。用清玻璃、毛玻璃和液态玻璃展柜、水上下视点、反光移动和雾束验证已修光路。为透射和体积设预算上限，显示已降级的原因和实际档位。F12 / F7 使用同一渲染能力报告。主流程通过 Bistro 两端、Minecraft 真实宿主的性能门槛后再推广高预算档。
5. **M4 从最大热点迭代**。按数据流顺序选择「少做光路 → 少绑或少传数据 → 减少派发与等待 → 调整线程布局」。每轮先 profile 并记录候选原因，同条件 A/B 与反向顺序复测，重新 profile 对照变化。默认用简单队列。只有任务足够大并实际降低 P95 时才压缩特殊材质或长续段的队列。SER 用在测出执行分歧的 RayGen 长队列；同 DXC/SM 对照有无重排。软件任务分桶、融合、资源别名和异步重叠都计入队列同步和显存开销。 [Laine、Karras、Aila，Wavefront Path Tracing，2013](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) · [Microsoft SM 6.9](https://github.com/microsoft/DirectX-Specs/blob/master/d3d/HLSL_ShaderModel6_9.md)

保留全部前侧探针作为默认性能优化基线。屏幕自适应采样单独保留为默认关闭的实验设置。现有阶段预算表明停用级联后整帧仍约 9.3 ms，因此需要同时降低每个探针的命中着色和光学阶段的重复工作。 [Bistro 同配置阶段隔离](experiments/bistro-render-graph-timing.md#保留全部探针的阶段预算检查)

### 验证与停止条件

- 性能候选先在 DX12 与同配置基线对照。明确出现阶段或整帧性能回退且不符合实验目标时结束该候选，跳过 Vulkan。DX12 有收益或差异落在正常波动内时继续同配置 Vulkan 对照。结论有歧义时先交换运行顺序复测 DX12。默认档的最终性能与画质仍按本计划验证两个后端。
- 同一场景记录相机、固定曝光、几何与材质版本、采样和真实运行时配置。GPU 按完整帧统计 P50/P95/P99 和平均 FPS；记录 DX12 实际 Agility、DXC 与 SER，Vulkan 实际启用扩展。局部计时只用于定位，不把诊断构建作为正式帧数。单独记录显存峰值、编译/资源首载和运动时的 AS 更新。
- 分开记场景资产、AS、渲染暂存和时域历史显存。动态队列、缓存和历史按显式容量分配，统计峰值与溢出。溢出用已验证的退路接管并报告，不允许渲染结果由线程竞争的前后顺序决定。
- 画质验收按语义。双异色面灯与细遮挡测试局部阴影、半影和平滑过渡；薄墙和灯开关测试漏光与陈旧探针；镜面离屏与再揭露测试反射来源和历史；玻璃/水测试运动、真实反光、折射和吸收；雾束测试体积积分。用原始信号、重建信号、锁曝光的整图和连续帧复核。出现错误时保留最小 3D 测试、按相关类别重跑两个后端的测试和邻近场景，更新实际 PNG。现有固定参考和回归保留。验收不做与 Path 或 Cycles 的画质排名。
- 默认配置在任一目标后端未满足性能硬门槛，保留为实验并先改最大热点。存在能量重复、轮廓错位、漏光、阴影脱落或跨帧内容串扰时按渲染错误处理。默认配置通过画质检查与性能门槛后才替换旧入口，高预算档另报成本。每个算法的阶段、资源、配置和诊断集中管理，允许替换或移除某阶段。

## 研究依据与复用范围

| 来源与署名 | 在本计划中的用法 |
| --- | --- |
| NVIDIA GameWorks，[Falcor 9.0](https://github.com/NVIDIAGameWorks/Falcor/releases/tag/9.0)、[许可](https://github.com/NVIDIAGameWorks/Falcor/blob/9.0/LICENSE.md) | 独立运行实验图，核对 G-buffer、DI 与 NRD 衔接。Falcor 本身和它链接的 SDK 分别检查具体版本和许可。 |
| Benedikt Bitterli、Chris Wyman、Matt Pharr、Peter Shirley、Aaron Lefohn、Wojciech Jarosz，2020，[Spatiotemporal Reservoir Resampling](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/)。NVIDIA RTXDI 团队，[集成说明](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/Integration.md)、[运行库许可](https://github.com/NVIDIA-RTX/RTXDI-Library/blob/main/LICENSE.txt) | 在独立工具用官方实现做接口对照；Tileink 继续从论文原理独立实现。RTXDI SDK 的发布条件需单独评估。 |
| Zander Majercik、Jean-Philippe Guertin、Derek Nowrouzezahrai、Morgan McGuire，2019，[DDGI](https://jcgt.org/published/0008/02/01/)；Majercik 等，2021，[Scaling Probe-Based Real-Time Dynamic GI](https://research.nvidia.com/publication/2021-05_scaling-probe-based-real-time-dynamic-global-illumination-production) | 研究距离矩查找、可见性插值与探针调度，原型可用官方样例验证。 |
| Rouli Freeman、Alexander Sannikov、Joe Pitt-Francis，2026，[Split Radiance Cascades](https://arxiv.org/abs/2607.20384)；entropylost，[Chandra](https://github.com/entropylost/chandra)；Jack Tollenaar，[Split RC](https://www.jacktollenaar.top/articles/split-rc.html) | 独立 RC 原型按文章和参考工程对照角域、距离区间和更新。引用示例不预设 3D 的性能。 |
| AMD GPUOpen，[Hybrid Stochastic Reflections](https://gpuopen.com/fidelityfx-hybrid-reflections/)、[SSSR 1.5](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/stochastic-screen-space-reflections/)、[FSR 3.1](https://gpuopen.com/fidelityfx-super-resolution-3/)；Epic Games，[Lumen 5.9 技术说明](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-technical-details-in-unreal-engine?application_version=5.9)、[性能指南](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-performance-guide-for-unreal-engine)、[Contact Shadows](https://dev.epicgames.com/documentation/en-us/unreal-engine/contact-shadows-in-unreal-engine) | 对照屏幕命中、场景回落、照明缓存、动态 AS 与局部阴影。独立实现 Tileink 的任务分类与反射接口。 |
| Jorge Jimenez、Xian-Chun Wu、Angelo Pesce、Adrian Jarabo，Activision，2016，[Accurate Indirect Occlusion](https://research.activision.com/publications/archives/practical-real-time-strategies-for-accurate-indirect-occlusion)；Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，[PBRT 4e](https://pbr-book.org/4ed/Reflection_Models/Dielectric_BSDF) | 对照近场间接遮蔽与粗糙介电材质。按实际几何、测度和分支概率校正。 |
| NVIDIA NRD 团队，[NRD 4.18.0](https://github.com/NVIDIA-RTX/NRD/tree/v4.18.0)、[NRD Sample](https://github.com/NVIDIA-RTX/NRD-Sample) 和 [Streamline DLSS](https://github.com/NVIDIA-RTX/Streamline/blob/main/docs/ProgrammingGuideDLSS.md) | 使用可选 SDK 桥接核对导向和真实输入格式；SDK 示例的透明路径与 Tileink 的分层接口独立验收。 |
| Sébastien Hillaire，Frostbite，2015，[Physically Based and Unified Volumetric Rendering](https://advances.realtimerendering.com/s2015/)；Hillaire，2020，[Production Ready Sky and Atmosphere](https://github.com/sebh/UnrealEngineSkyAtmosphere) | 视锥体积网格、透射与入散射积分、天光查表。 |
| Samuli Laine、Tero Karras、Timo Aila，2013，[Megakernels Considered Harmful](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus)；Microsoft，[DXR 1.52](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html) 和 [SM 6.9](https://github.com/microsoft/DirectX-Specs/blob/master/d3d/HLSL_ShaderModel6_9.md)；Khronos，[VK_KHR_ray_query](https://docs.vulkan.org/refpages/latest/refpages/source/VK_KHR_ray_query.html) | 小队列与分歧的收益和边界、真实硬件能力、比较入口和排序时的工具链统一。 |
