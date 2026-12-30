# Bistro 混合光追的整帧工作量试验

2026-12-30。基线 `8db00d78a`。沿用[后段抽样回放](bistro-hybrid-secondary-reuse.md)的 Bistro Outside、固定相机、固定曝光、RTX 4090、Windows、驱动 621.47、硬件求交、7,386,522 个三角形和 191,446 个微图三角形。DX12 核对 Agility 620，普通混合 RayGen 使用自动选择的 DXC 1.8.2502。各快速实验预热 24 帧、逐派发计时 12 帧，图像和显存分列。原生目标仍以同机位 DLAA 加两路 REBLUR 的 8.33 ms 为准。

## 整体预算对照

- 原生对照沿用四级 32 方向、四层透射、六个光学事件，ReSTIR 四个新候选和四个邻居。
- 分辨率对照用现有 DLSS Performance。输出维持 1920 × 1080，实际着色尺寸以运行报告为准。分辨率改变也会改变有效的探针起点密度和透射覆盖采样。
- 组合诊断将新候选和邻居各设为二，级联三层、八方向、基准间距 0.125，反射最大粗糙度 0.5，光学事件上限三。分别在原生和 DLSS Performance 下执行。它用于测量可以少做多少工作，光路与原生对照有差别。
- 固定工作量下限保持原生着色和漫反射 REBLUR，使用两个新候选和两个邻居，关闭级联及摄像机光学。这个对照缺少反射、透射和间接光，不能计为可交付速度。

本轮复用 H70 的固定成本思路，原因是 H71 已经更改深层路径权重，需在新二进制中重新分辨分辨率、候选数量和几何材质成本。此前达到百帧的采样、光路与重建定义见[历史回放](bistro-hybrid-lanes.md)。

| 快筛配置 | DX12 帧时 / FPS | Vulkan 帧时 / FPS | DX12 / Vulkan 末帧 Cycles RGB MAE | DX12 / Vulkan 显存峰值 MiB |
| --- | ---: | ---: | ---: | ---: |
| 原生对照 | 68.290 ms / 14.64 | 64.035 ms / 15.62 | 22.308 / 22.430 | 5880 / 6741 |
| 只使用 DLSS Performance | 22.174 ms / 45.10 | 22.231 ms / 44.98 | 23.797 / 23.762 | 4900 / 5755 |
| 组合削减，原生 | 36.733 ms / 27.22 | 32.659 ms / 30.62 | 25.902 / 25.815 | 5813 / 6515 |
| 组合削减，DLSS Performance | 13.100 ms / 76.34 | 11.399 ms / 87.73 | 27.095 / 27.180 | 4841 / 5539 |
| 原生，关闭间接和光学 | 7.695 ms / 129.95 | 7.500 ms / 133.34 | 51.433 / 51.427 | 5027 / 5292 |

两端的 DLSS Performance 均实际以 960 × 540 着色，再重建到 1920 × 1080。单改着色分辨率大幅降低成本，仍有 22 ms。叠加削减后 P95 为 14.81 / 13.11 ms，镜牌和机器人区域的末帧 MAE 从 43.559 / 43.756 增至 47.957 / 48.426，铺地从 31.805 / 32.216 增至 41.919 / 43.123。效果只测固定机位的末帧。原生下限给 120 FPS 留 0.638 / 0.834 ms。下限中直接选灯和遮挡已经占 3.825 / 3.739 ms，G-buffer 和初始/时域重采样占 1.697 / 1.588 ms。这些数据支持同时改变次级工作和直接光固定成本。

## 保持原生设置的射线调度候选

- 同一 2×2 中为宽波瓣的不透明非金属保留一个旋转锚点。逐像素校验锚点的物体、几何高度、法线、粗糙度、金属度和可发射类型，与 H70 的 REBLUR 重建相容。跨边界时另发完整射线。以 GGX 中间角域覆盖至少一个基准级联角格作为进入条件。镜面、透明与背面透光使用原有采样。
- 将宽粗糙折射原来的四个等面积分层分成两对对角。相邻帧交替选择，保留每帧两个方向的独立采样和共同覆盖范围。归一化用实际分层数，双样本的距离分歧用实际最大与最小距离。保持现有 REBLUR、发光确认及光学层预算。透射颗粒和接收面边缘须独立验证。
- 密集探针保持 H70 每个基准角格的最小发射点总数门槛，将抽样步长四改为八，累加辐射和观测数按对应包含概率补偿。探针方向、分层区间合并与历史归属沿用原实现。这个改动把减量后的平均潜在发射数从每角格两个降为一个。

| 原生快速对照，开关在同一二进制 | DX12 帧时 / 探针 / 反射 / 透射 ms | Vulkan 帧时 / 探针 / 反射 / 透射 ms | DX12 / Vulkan 末帧整图 MAE |
| --- | ---: | ---: | ---: |
| 全部关 | 71.008 / 24.121 / 26.041 / 8.570 | 63.413 / 21.504 / 22.196 / 7.793 | 22.377 / 22.306 |
| 三项全开 | 66.592 / 21.430 / 25.993 / 6.958 | 56.009 / 17.291 / 21.163 / 5.880 | 22.559 / 22.411 |

反射在 DX12 同二进制只少 0.048 ms，Vulkan 少约 1.03 ms。预算原型关闭开关时的 DX12 帧时本身也比无原型的对照多 2.72 ms。要采用其中一项，须拆开并去掉未使用的开关和着色器状态后再测。当前探针和透射的减量比反射相容性读回更有价值。

| 单项快筛 | DX12 帧时 / 目标阶段 ms | Vulkan 帧时 / 目标阶段 ms | DX12 / Vulkan 末帧 MAE |
| --- | ---: | ---: | ---: |
| 仅密集探针步长八 | 60.848 / 17.960 | 58.466 / 17.803 | 22.525 / 22.565 |
| 仅宽粗糙透射对角分层 | 60.962 / 5.623 | 58.130 / 5.727 | 22.432 / 22.442 |

原型关闭时探针分别为 24.121 / 21.504 ms，透射分别为 8.570 / 7.793 ms。各轮其他阶段也有波动。隔离单项的目标阶段在两端均变快，结果适合选择最终构建的组成。两端的 960 × 540 组合减量再叠加三项达到 12.019 / 10.975 ms，即 83.20 / 91.12 GPU FPS，整图 MAE 27.284 / 27.370。与原生对照相比分辨率、光路和画质都有变化，组合只用于诊断。Bistro 整图显示削减预算后铺地变暗，发光附近还出现更明显的色彩差。

### 16 帧路缘波动淘汰了双项组合

用独立构建只叠加密集探针步长八和粗糙透射两点轮换，去掉反射锚点和运行时实验开关。预热 60 帧，关闭派发标记记录 120 帧 GPU 时间，另外抓取 16 帧核对路缘。DX12 从 15.510 到 16.663 GPU FPS，P95 从 67.866 到 62.421 ms，显存 5885.2 → 5874.3 MiB。整图中位图相对 Cycles 的 MAE 20.786 → 20.822，路缘 MAE 13.197 → 13.056；这两种静态指标都没有反映亮斑。路缘亮度比其时间中位数的偏差 P99.9 从 5.102 增至 82.633，第 16 个抓取帧有 2055 个像素跳亮超过 24 色阶，控制为零。该组合被淘汰。快照验证前恢复生产步长四，验证范围成为独立的透射轮换。

Vulkan 从 16.806 到 17.790 GPU FPS，P95 从 66.459 降到 63.835 ms，显存 6731.3 → 6736.0 MiB。整图及路缘 MAE 分别为 20.824 → 20.793 和 13.142 → 12.053，但路缘亮度偏差尾部仍从 1.860 增至 40.703 色阶，抓取期间平均每帧有 85.06 个像素超过 24 色阶。两个后端都需要以连续帧核对这种低频闪斑。

用同样的预热、计时和抓取长度隔离探针步长八，恢复四样本透射。DX12 / Vulkan 得到 15.929 / 17.571 GPU FPS，P95 为 69.340 / 60.519 ms。亮度偏差 P99.9 为 1.852 / 2.102，两端这 16 帧均未复现超 24 色阶像素。此结果排除了每次开启步长八都会立即出现亮斑的判断。组合与两项单独试验的观察窗口仍不足以把该闪斑归到单一采样步骤，生产步长维持四。

### 独立的两点透射损失毛玻璃边缘

在生产探针步长四下，另用 12 个原生 1080p 源场景核对两点透射，Cycles 8192 SPP 降噪参考沿用原图。DX12 毛玻璃原展柜灯上沿的 10%–90% 宽度由 12.939 增至 17.809 px，白球上缘由 20.970 增至 21.517 px。最小场景 `frosted_receiver_edges` 的灯上沿由 13.538 增至 18.002 px。液态玻璃下部左右局部的四邻域颗粒指标分别由 0.09671 / 0.11910 增至 0.13350 / 0.14612。两个毛玻璃场景的整图 MAE 也有小幅增加。对照图能看到灯上缘更软，灯内亮度较不连续。保留四点覆盖和原有中间两样本的深度引导。

Vulkan `vitrine_frosted` 的灯沿亦由 12.954 增至 17.787 px。两端各自的 12 个场景生图完成，但受影响的两点透射、生成的候选 PNG 均撤回，原图及对照另存。Split RC 跨目标编译检查通过。

## 整批求交入口对照

对原生基线保留同一硬件 RayQuery、几何和采样。把探针及光学的 RayGen 入口换为 Compute，DX12 68.290 → 75.645 ms，Vulkan 64.035 → 70.531 ms。两端均退步，保留硬件 RayGen 入口。这里的 Compute 仍用硬件求交。该试验没有改变材质分组、候选数量或光线路径，也没有启用软件求交。

## 降低直接光固定成本的窄范围试验

当前每个空间邻居在本接收点重新计算灯形状和贡献。若该候选最后胜出，着色阶段会在同一点用同一提议再次计算。临时版本保留胜出邻居在同一着色器调用中的 `Incident`，仍走原最终遮挡。只有本像素的原有候选胜出时才需第一次求值。另将与候选无关的接收点漫反射响应提到循环外。保留候选、新旧权重、随机数、光源、可见性和输出格式。没有增加完整路径、阴影或可见性查询。保留完整的 `Incident` 可能增加循环的活跃寄存器，需要与整段收益一并测量。

完整管线中直接光阶段 DX12 从 4.397 降到 4.264 ms，Vulkan 从 4.295 降到 3.891 ms。其他阶段也有变化，不能归因给重用。关闭间接和光学后的同设置对照中，整帧 7.695 / 7.500 → 7.847 / 7.646 ms，直接阶段 3.825 / 3.739 → 4.032 / 3.747 ms。两端各自的末帧 PNG 字节一致。固定成本的收益无法复现，未保留临时着色器。

## 只调整探针续追的时机

H71 已验证同一概率法提前到第一个次级事件后可以加速，但同时提前反射和探针会使镜牌与机器人区域偏离 Cycles。本轮保持探针发射、分层合并、角格和世界历史原样，仅在探针首次着色完成并发生下一次续追时提前抽样。该抽样仍只发生一次，概率补偿、最小存活率和 MIS 提议沿用已验收版。相机侧反射保持两个次级事件，玻璃继续使用四点覆盖。通过同机位正式回放检查探针的第一段保真与低能量长尾方差。

第一次无标记正式回放，DX12 / Vulkan 分别由 15.510 / 16.806 变为 15.256 / 16.920 GPU FPS，P95 从 67.866 / 66.459 变为 75.065 / 66.901 ms。整图中位图 MAE 20.786 / 20.824 → 20.864 / 20.786，路缘向上偏差 P99.9 为 1.822 / 1.964，两端未观察到超过 24 色阶的异常像素。视觉波动保持较低，但第一次回放间隔较大，速度变化需相邻复测。

同一组 16 帧的序列均值中，Vulkan 墙上菜单相对 Cycles 的 MAE 从 26.068 增至 27.058，选区平均暗 1.569 色阶。DX12 同区 26.758 → 26.583。镜牌和机器人区两端的 MAE 由 41.596 / 41.646 降至 41.168 / 41.042。以上是固定机位的局部变化，不能替代移动观察。

关闭逐派发标记，每组连续运行 60 帧预热及 120 帧计时。第一次回放隔了较长时间，追加相邻正序和逆序对照。两种顺序对各后端使用同一对构建和同样设置。表中箭头都从基线指向候选。

| 后端 | 运行顺序 | GPU FPS | 平均 GPU ms | P95 ms | 显存峰值 MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| DX12 | 基线、候选 | 14.903 → 15.444 | 67.099 → 64.751 | 75.691 → 70.960 | 5880.0 → 5885.1 |
| DX12 | 候选、基线 | 15.022 → 15.559 | 66.570 → 64.270 | 73.255 → 70.391 | 5880.7 → 5878.7 |
| Vulkan | 基线、候选 | 15.766 → 16.520 | 63.426 → 60.533 | 69.985 → 67.027 | 6739.2 → 6741.1 |
| Vulkan | 候选、基线 | 16.143 → 16.504 | 61.946 → 60.593 | 69.554 → 67.091 | 6730.5 → 6740.5 |

在两组相邻对照中，DX12 各省约 2.3 ms，Vulkan 省约 1.4–2.9 ms。这支持保留探针续追时机的改动做快照验收。Bistro 的完整原生配置仍需约 61–65 ms。对照中能清楚删去大段工作的配置以分辨率、光路或画质为代价。120 FPS 的总预算要求同时降低首交与重采样、探针与两路光学工作量。

早期混合 130 FPS 回放的末帧整图 MAE 约 27，光学和探针合计约 2.8 ms。当前 H71 分段回放的对应三段合计约 50.6–56.6 ms，级联合并本身约 0.22 ms。两代管线的估计器和画质范围有差别。当前可直接量到的主要成本是各分支的次级求交、命中着色和阴影连接；只优化合并阶段即使省掉全部时间，也只能从整帧收回约 0.22 ms。旧结果参见 [Bistro 线程负载与光学队列](bistro-hybrid-lanes.md#分段计时)。

### 受影响快照

两端各通过一次 release `render_snapshots`，单线程遍历 `hdr_spot`、两个路缘反光复现、间接光远场和墙角、屏外天空反弹、`pan` 和清玻璃移动展柜，共 16 张 1080p 图。旧版与候选逐张对照同一份 Cycles 8192 SPP 降噪参考。每端 7 张有像素变化，`pan` 像素一致。`hdr_spot` 与两个路缘场景的整图 MAE 变化均小于 0.010 色阶，目视没有新增亮斑。最大的整图 MAE 增幅出现在 Vulkan 移动展柜，2.7651 → 2.7955 色阶。展柜接缝和球边目视无明显变化，但原尺寸裁切可见 DX12 展柜右端地板上一小块变亮。在像素矩形 x [1565, 1635)、y [873, 904) 中，相对 Cycles 的 MAE 由 3.098 增至 9.592，Vulkan 同区从 3.488 到 4.404。单张快照不足以判断这块亮度变化随时间是否持续。`sky_bounce_behind_screen` 的局部差分最大，DX12 / Vulkan 像素差 P99 为 7 / 4 色阶，其整图 MAE 为 2.8189 → 2.8300 和 2.8692 → 2.8433。保留提前抽样的候选供评审，Bistro 仍未达到 120 FPS。

`hybrid_split_stages_compile_for_both_targets` 在 release 下通过，覆盖 DXIL 和 SPIR-V。16 张快照、整图和原像素局部对照均留在本机试验目录。

## 资料与署名

- Rouli Freeman、Alexander Sannikov、Joe Pitt-Francis，2026 v2，[Split Radiance Cascades](https://arxiv.org/abs/2607.20384)；Jack Tollenaar，[Split Radiance Cascades 实现说明](https://www.jacktollenaar.top/articles/split-rc.html)。用于核对区间合并、可见表面发射、角格和位置的采样密度。Tileink 候选基于现有级联独立实现。
- Epic Games，UE 5.9，[Lumen Performance Guide](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-performance-guide-for-unreal-engine)、[Global Illumination and Reflections](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-global-illumination-and-reflections-in-unreal-engine)、[Technical Details](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-technical-details-in-unreal-engine)。用于核对原生光照与内部放缩、探针密度、方向覆盖和逐命中着色与缓存的成本边界。Tileink 不使用 Lumen 的固定粗糙度作为自适应候选阈值。
- AMD GPUOpen 团队，[FidelityFX SSSR 1.5](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/stochastic-screen-space-reflections/)、[FidelityFX Denoiser](https://github.com/GPUOpen-Effects/FidelityFX-Denoiser)。NVIDIA RTX 团队，[NRD 的追踪与降噪分辨率](https://github.com/NVIDIA-RTX/NRD#tracing-and-denoising-resolutions)。用于核对 2×2 稀疏反射的显式缺样、相容性和方向合并风险，复用 Tileink 已有 REBLUR 输入，不复制源码。
- Bruce Walter、Stephen R. Marschner、Hongsong Li、Kenneth E. Torrance，2007，[Microfacet Models for Refraction through Rough Surfaces](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.pdf)。Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，[PBRT 4e · Stratified Sampler](https://pbr-book.org/4ed/Sampling_and_Reconstruction/Stratified_Sampler)。用于检查玻璃方向分层和按包含概率归一化，折射律与检测基于已有 H37/H58。
- NVIDIA，[DLSS 4 与 Streamline 接入](https://developer.nvidia.com/blog/how-to-integrate-nvidia-dlss-4-into-your-game-with-nvidia-streamline)、[DLSS 输入分辨率说明](https://developer.nvidia.com/blog/?p=24048)及[缩放档位](https://gcp-cdnx.nvidia.com/en-gb/geforce/news/nvidia-app-update-g-assist-new-dlss-override-and-more/)。用于验证输出和内部着色分辨率的区别。使用项目已有 DLSS 路径。
- Samuli Laine、Tero Karras、Timo Aila，2013，[Megakernels Considered Harmful](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus)。用于核对光路压紧调度和专用着色器的替代方向，与 [H64](bistro-hybrid-secondary-shadows.md) 的本地结果对照。此轮先比较减少射线工作量，未新增完整工作队列。
- Microsoft DirectX 团队，[DXR Functional Spec · Inline Raytracing](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#inline-raytracing)。Khronos Vulkan 工作组，[Ray Traversal](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html)。NVIDIA，Juha Sjoholm 等，[Best Practices for Using NVIDIA RTX Ray Tracing](https://developer.nvidia.com/blog/?p=19410)及[更新版](https://developer.nvidia.com/blog/?p=50632)。用于核对 RayQuery 没有绑定到单一着色器入口，入口切换会改变 GPU 调度及编译结果。实验实际耗时属于本机数据。
- Benedikt Bitterli、Chris Wyman、Matt Pharr、Peter Shirley、Aaron Lefohn、Wojciech Jarosz，2020，[ReSTIR DI](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/)。NVIDIA RTXDI 团队，[Integration](https://github.com/NVIDIA-RTX/RTXDI/blob/main/Doc/Integration.md)。Orion Junkins、Markus Kettunen、Daqi Lin、Ravi Ramamoorthi、Chris Wyman，2026，[Compatibility-Guided Neighbor Selection for ReSTIR](https://research.nvidia.com/labs/rtr/publication/junkins2026compatibility/)。用于核对空间重采样的同接收点求值，确定应保留本像素初始候选和当前接收点遮挡。试验未移植邻居选择算法。
- Eric Veach，1997，[Robust Monte Carlo Methods for Light Transport Simulation](https://graphics.stanford.edu/papers/veach_thesis/)；Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，[PBRT 4e · A Better Path Tracer](https://pbr-book.org/4ed/Light_Transport_I_Surface_Reflection/A_Better_Path_Tracer)。复核概率抽样的通量补偿及其结果方差，把 H71 的前移测试独立到探针续追。未改变镜面或透射的起始采样。
