# Bistro 闭合介质续追和遮挡队列

2026-12-30，在重建分支 8e8597365 上继续 H63。RTX 4090 / 621.47 / Agility 620，Bistro Outside 固定机位和曝光，原生 1920 × 1080，REBLUR、DLAA、硬件求交、级联 4 层 32 方向、六光学事件、四透射层。快筛 24+10 帧。此前有采样变更的候选仍按先前试验独立审查。

| 候选 | DX12 ms | Vulkan ms | 解释 |
| --- | ---: | ---: | --- |
| 同二进制的普通着色器 | 38.933 | 35.283 | 选灯与遮挡的实际光路保留。空气和闭合光路分流，继续使用此前试验的稀疏采样 |
| 空气段先生成阴影记录，随后由每条光路遍历自己的记录 | 40.527 | 34.287 | DX12 退步。Vulkan 非分段 60+120 帧为 29.576 FPS、34.635 ms P95、6.955 GiB |
| 临时移除反射和探针中的普通二次可见性查询 | 26.247 | 25.938 | 只用于估量开销。DX12 反射重放 7.236 → 3.115 ms，探针重放 4.122 → 1.303 ms。该结果含缺失的真实阴影 |
| 只替换普通 DXIL 编译器为 1.9.2609.5 | 37.485 | 不适用 | 维持 lib_6_5，不启用 SER。相对单次 1.8 对照有小幅提升，尚未配对复测 |
| 仅小立体角网格灯快速证明，加全景天空特化 | 37.010 | 35.360 | DX12 用 1.9.2609.5，Vulkan 用原 SPIR-V 编译器。普通二次 NEE 形状和 MIS 仍用同一判定。修正一次脚本字节字符串语法。未见稳定整帧收益 |
| 改天光 CDF 分位数表 | CPU 核查 | CPU 核查 | 现有表已快查绝大部分候选。实际 HDRI 约 74% 的行与 78% 的列定位无需二分。旧 sky14b 翻倍列索引增加 32 MiB，两端都变慢，未重跑 |

第一种阴影队列的路径记录 96 B，存原遮挡线段、端点、自交数据和原权重。默认上限 64 MiB 记录及 7.91 MiB 索引。拆分后改变了 FP32 加法顺序，原有阴影求交不变。第二种队列把每条阴影射线单独调度，保持闭合续追以及导向值。队列满后就地计算剩余项。实测两端的阶段时间、错误与画质复测追加于下。

相同第一种队列的 DX12 40.527 ms 和 Vulkan 34.287 ms 中，最明显差别在反射重放 8.480 与 6.512 ms、透射续追 7.164 与 5.834 ms、探针重放 4.791 与 3.772 ms。开销指标来自 GPU 时戳。不能据此把差值归给指定的 GPU 硬件计数。

## 研究与署名

- Matt Pharr、Wenzel Jakob、Greg Humphreys，2023，[PBRT 4e · Shadow Rays](https://pbr-book.org/4ed/Wavefront_Rendering_on_GPUs/Path_Tracer_Implementation#ShadowRays)。用于分发和汇总阴影队列的拆分边界，独立实现并沿用 Tileink 的光线和遮挡。
- 同作者，[Spheres](https://pbr-book.org/4ed/Shapes/Spheres)、[Triangle Meshes](https://pbr-book.org/4ed/Shapes/Triangle_Meshes)。用于对网格灯以包围球证明其立体角已落入原来的均匀面积采样分支。CPU Float32 跨尺度试验共 250,000 组，其中约 184,474 组早排，无已知错误分类。
- 同作者，[Sampling Multidimensional Functions](https://pbr-book.org/4ed/Sampling_Algorithms/Sampling_Multidimensional_Functions) 和 [Infinite Area Lights](https://pbr-book.org/4ed/Light_Sources/Infinite_Area_Lights)。用于核查条件及边际的分位数，不采用扩表。
- Microsoft DXC 团队，2026，[DX Compiler Release 1.9.2609](https://github.com/microsoft/DirectXShaderCompiler/releases/tag/v1.9.2609)。仅用于使用本机已有的可验证编译器进行同目标代码对照。

## 压紧派发与画质验证

初版 Gen2 在 DX12 把只执行加法的汇总入口也交给 RayGen。DXC 消除了未使用的加速结构，接口校验拒绝该入口。改为 Compute 汇总，实际求交入口继续用 RayGen。以下为修正后的时间，均在同二进制分别开关。

| 候选 | DX12 ms | Vulkan ms |
| --- | ---: | ---: |
| 原就地阴影查询 | 37.155 | 35.663 |
| 仅闭合介质单独压紧派发 | 35.467 | 34.567 |
| 空气段与闭合介质都压紧派发 | 33.538 | 33.092 |

归一化 FPS 使用 60 帧预热后的 120 帧，无内部调度标记。该整个候选在 DX12、Vulkan 分别达到 30.30 和 30.84 GPU FPS，P95 分别为 33.76 和 33.05 ms，本地显存峰值分别为 5.767 和 6.963 GiB。相比这一批次的 8e8597365，基线分别为 13.09 和 14.13 FPS，P95 77.84 和 71.73 ms，显存峰值 5.708 和 6.628 GiB。较早的 8e8597365 批次有不同的时序波动，保持原测量。

同机位、同曝光的 16 帧平均颜色与 Cycles 比较（RGB 0–255），DX12 全画面 MAE 20.72 → 22.12，Vulkan 20.87 → 22.07。候选整图均值分别比基线低 1.71 和 1.41 色阶。相邻帧差 DX12 3.57 → 5.09，Vulkan 3.43 → 5.21。这个组合达到性能目标，画质仍在验证。只切换查询调度，DX12 的整图均值差为 −0.026 色阶，Vulkan 为 +0.194 色阶。降密度与轮盘是其余需要隔离的采样变化，查询调度未显示同量级整体变暗。

## DXR 内联微图

混合光追的普通 RayGen 使用 SM 6.5。它通过 RayQuery 内联遍历，需在实际绑定带微图加速结构时添加 pre-6.9 的状态对象 opt-in。现有的 DXR 管线标志对 TraceRay 生效。新增状态对象配置与原有管线标志分开，未绑定微图时使用已有状态对象列表。[Microsoft DXR 功能规范](https://microsoft.github.io/DirectX-Specs/d3d/Raytracing.html#rayquery-flags-on-pre-shader-model-69-shaders) · [DirectX-Headers 1.620.1](https://raw.githubusercontent.com/microsoft/DirectX-Headers/v1.620.1/include/directx/d3d12.h#L14936-L14951)

实测安装的 D3D12Core 为 1.620.1，加载 SDK 620。相同 DX12 二进制关闭、打开、再关闭该配置为 33.669、33.556 和 33.421 ms。时差在重复运行的波动范围内。开前和开后的帧像素差与两次关闭的运行波动量级相近。该修复用来对齐 DXR 的接口要求。

Vulkan 的 VK_EXT_opacity_micromap 遍历规则不同。两端当前都走硬件 RayGen，构建的微图三角形均为 191,446 个。两端临时消除相同的二次可见性后，3.650 ms 原帧时差缩到约 0.309 ms。这个消融无法区分实际遍历耗时与原着色器被消除的查询相关代码。 [Khronos Vulkan 规范](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html#ray-opacity-micromap)

## 未进入 GPU 测试的备选

Hertel、Hormann、Westermann，2009，[A Hybrid GPU Rendering Pipeline for Alias-Free Hard Shadows](https://www.cs.cit.tum.de/en/cg/research/publications/2009/a-hybrid-gpu-rendering-pipeline-for-alias-free-hard-shadows/) 的保守候选来自灯空间。当前镜头的 G-buffer 不覆盖很多闭合光路的遮挡体，同时有直接光不可见实例、裁切和端点排除。Woop、Benthin、Wald，2013，[Watertight Ray/Triangle Intersection](https://jcgt.org/published/0002/01/05/) 和 Pharr 等，2023，[Managing Rounding Error](https://pbr-book.org/4ed/Shapes/Managing_Rounding_Error) 用于审查几何数值误差。缺少可验证的覆盖率和掩码证明，未实现屏幕空间遮挡早退。
